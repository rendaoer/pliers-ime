# 开发与架构说明

[← 返回首页](../README.md) · 相关：[配置参考](config.md) · [词库管理](dictionary.md) · [NixOS 部署](nix.md)

面向贡献者与折腾党：简明介绍代码组织、核心算法与渲染实现、本地调试技巧以及 Wayland 输入法协议踩坑要点。

---

## 1. Workspace 架构

项目为 6 个 crate 组成的 Cargo workspace，职责严格分层，引擎、候选框与 CLI 均可在无合成器环境下独立运行单元测试：

| Crate | 职责 | 核心依赖 |
| --- | --- | --- |
| `crates/pliers-engine` | 按键状态机、输入方案（全拼/双拼/码表/自定义）、整句 Viterbi、SQLite 词库与用户数据、简繁转换、词库下载与校验 | `rusqlite`, `toml`, `toml_edit`, `serde`, `zhconv`, `ureq`, `rustls`, `ruzstd`, `ring` |
| `crates/pliers-popup` | 候选框排版与光栅化：字体发现、HarfBuzz 整形、可变字体 `wght` 插值、彩色 Emoji 与抗锯齿软件渲染 | `cosmic-text`, `swash`, `tiny-skia` |
| `crates/pliers-wayland` | Wayland 输入法协议、XKB 键位、客户端长按重复、候选框 `wl_shm` 双缓冲、SNI 托盘、`inotify` 文件热监听与控制 socket | `wayland-client`, `wayland-protocols-*`, `xkbcommon`, `ksni`, `zbus`, `notify` |
| `crates/pliers-cli` | 命令行解析、Shell 补全与全屏双栏终端交互管理界面（`dict` / `config` / `scheme` / `skin` / `user` / `init`） | `clap`, `clap_complete`, `ratatui`, `crossterm`, `serde_json` |
| `crates/pliers-ime` | 薄入口 `main()`：挂接 `pliers-cli` 与 `pliers-wayland`，处理 `-r/--replace` 实例接管（二进制名 `pliers`） | `pliers-cli`, `pliers-engine`, `pliers-wayland` |
| `crates/pliers-dict` | 词库构建工具：将 Rime `.dict.yaml`、码表或英文词表导入为 SQLite 数据库 | `clap`, `rusqlite` |

```text
pliers-engine  ←──┬──  pliers-popup  ──┐
                  ├────────────────────┼──  pliers-wayland  ←──┐
                  └──  pliers-cli  ────┴───────────────────────┴──  pliers (bin)
     ▲
     └──  pliers-dict (bin)
```

---

## 2. 核心设计要点

### 拼音查询与分类词包（`pliers-engine/src/{pinyin.rs,dict/,packs.rs}`）

* **内存切词 + SQLite 精确查词**：宽前缀 `LIKE 'ni%'` 在百万词库上会触发慢扫描；因此由 `pinyin.rs` 在内存中基于 412 个合法音节切分并展开补全码，`dict/query.rs` 仅执行命中 `(scheme, code, weight DESC)` 索引的精确查询。分类词包路径的 `exact_cache` 按方案、编码和每库查询深度缓存基础权重。浅查询使用至少 64 条的窗口，默认 90 个候选对应每库 192 条。缓存按最近访问顺序淘汰，最多保留 8,192 个键和 65,536 条结果，个人调频在命中后重新计算。
* **简拼查询**：`pliers-dict --rime` 在导入时生成 `abbreviation` 表，按 2 到 6 个音节的首字母索引高频词。旧词包会按首音节和第二个首字母查一组短范围。两种路径都只缓存基础权重，按当前个人词频重排。
* **只读多词包 + 独立用户库**：分类词包以只读模式并挂并动态限权（防止无权重百科词包压垮主词库）；用户数据独立存放在 `user.db`（WAL + `0600` 权限，由 `dict/user_db.rs` 管理），通过 SQLite `ATTACH` 联合查询并做内存缓存。个人调频按文字再按编码索引，判断其他读音时只查当前文字。选词词频和相邻词在同一事务中写入。写入或提交失败时先回滚，再从数据库重建学习缓存。

### 选词排序、整句 Viterbi 与多音字隔离（`dict/` / `sentence/` / `lm.rs`）

1. **按输入码隔离个人词频（`user_code_word`）**：记录 `(code, text, count, last_used)`，确保在 `ne` 下选「呢」、`de` 下选「的」、`he` 下选「和」绝不污染冷门读音 `ni` / `di` / `hu` / `huo`；首次打开旧版 `user.db` 时自动将历史无码多音字一次性迁移至主读音。未调频纯表情绝不抢占同码首位正常词。
2. **单词调频公式**：`score = base_weight + min(count, 50) × 1_000_000 + recency_bonus(10m: 1.2M / 1h: 600k / 24h: 250k)`。
3. **整句 Viterbi**：边权 `ln(weight) + CHAR_BONUS(22) × (字数 - 1) + bigram_bonus(prev, word)`，融合个人 `user_bigram`（对数增长封顶 `4.5`）与 `data/bigram.toml` 静态中文二元搭配；整句与词库整词通过纯语料基线换算到同一权重尺度公平竞争。
4. **上文消歧保护**：`prev_word` bigram 提权时会检查单字多音字是否仅在其他读音下使用过或属于极冷门读音，防止「的 + ni → 呢」这类跨读音误提权。

### 候选框渲染与可变字体（`pliers-popup/src/{font/,paint.rs,lib.rs}`）

* 使用 `cosmic-text` 负责系统/fontconfig 字体发现（`font/discover.rs`）、HarfBuzz 整形与多字体回退，`tiny-skia` 负责圆角矩形、描边与高亮胶囊抗锯齿绘制，输出预乘 BGRA 写入 `wl_shm` 双缓冲。
* **CFF2 可变字体修复**：NixOS 等发行版自带的 `NotoSansCJK-VF.otf.ttc` 在 `OS/2` 表中登记字重为 `100 (Thin)`。`font/mod.rs` 匹配主字体时自动对齐其登记字重以绕过 `cosmic-text` 的严格字重匹配限制，并在 `swash` 光栅化时对含 `wght` 轴的字体显式插值到 `400.0 (Regular)`。
* 注入 `Painter::glyph_checker()` 到引擎，自动跳过当前字体集无法渲染的极生僻字（过滤私用区与 `.notdef`），避免候选框出现豆腐块。

### 事件驱动热重载与无阻塞主循环（`pliers-wayland`）

* 主循环使用单 `poll(2)` 同时监听 Wayland socket、控制 Unix socket（`$XDG_RUNTIME_DIR/pliers.sock`）、`notify`（`inotify`）文件变更唤醒管道、系统浅/深色主题监听器与 SIGINT/SIGTERM 信号自管道，零忙等轮询。
* Wayland `zwp_input_method_keyboard_grab_v2` 不自动重复按键，由 `repeat.rs` 依据合成器下发的 `repeat_info` 在主循环中自实现长按重复，并对修饰键与切换键禁用重复。

---

## 3. 本地开发、调试与测试

### 进入开发环境

```bash
nix develop
```

根目录 `Cargo.toml` 为开发构建开启了 `opt-level = 2`，`cargo run` 的按键响应与 release 基本一致。工作区内的 crate 保留完整调试信息，第三方依赖只保留定位回溯所需的行号。要在调试器中查看依赖的局部变量，可运行 `cargo build --config 'profile.dev.package."*".debug=2'`。

### 不中断日常使用地调试本地版本

已开启 `pliers.service` 时，无需手动停服务，直接带 `-r` / `--replace` 启动本地版本：

```bash
cargo run -- -r              # 自动暂停 pliers.service 并接管 seat，Ctrl+C 退出后自动恢复服务
cargo run -- -r --debug      # 同时输出每个按键的判定过程到 stderr
```

### 常用测试与调试命令

```nu
# 全量 Lint 与单元测试（无需 Wayland 合成器与本地词库）
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 不启输入法直接模拟敲击，查看候选与耗时（使用 user.db 临时副本）
cargo run -- lookup uihz -l flypy
cargo run -- lookup kaixindixiaole --explain

# 对比旧词包与预建简拼表。基准程序只会修改临时副本
cargo run --release -p pliers-engine --example typing_bench -- ~/.local/share/pliers/packs/pinyin/cn-wanxiang.db

# 离线渲染候选框与全部 7 套内置主题预览 PNG
cargo run -p pliers-popup --example dump_popup
cargo run -p pliers-popup --example dump_popup -- --themes target/themes.png

# 选词排序回归测试（基于真实词库副本，验证核心高频句与噪声过滤）
with-env { PLIERS_RANKING_DICT: ("~/.local/share/pliers/packs/pinyin/cn-wanxiang.db" | path expand) } {
    cargo test -p pliers-engine --test ranking --release
}

# Mock Wayland 合成器端到端协议测试（无需真合成器）
./tools/run_mock_tests.sh
```

`lookup --explain` 显示按空格前当前页的评分。整句对数分由词段、搭配与词段调频三项相加得到。词库权重和整词调频使用另一套尺度，不能直接与对数分相加。英文、动态短语等没有拼音评分的候选会省略相关项。

`typing_bench` 单独统计新引擎首次触发简拼的耗时，并对预热后的简拼、全拼、长句和小鹤双拼给出逐键 P50、P95、P99。还会用 0、500、2,500 和 5,000 个合成学习编码测试上屏「我」后的下一词。每组三个数依次对应输入 `s`、`sh` 和 `shi` 的单键耗时。新引擎测 7 次，预热后测 50 次，均不含候选框渲染。CI 默认校验并使用 `dict-latest` 的万象资产，可通过仓库变量 `PLIERS_RANKING_TAG` 固定到已发布的词库快照。

---

## 4. Wayland 输入法协议关键踩坑备忘

修改 `crates/pliers-wayland` 时务必注意以下协议实测约束：

1. **必须独立维护 `xkb::State`**：部分合成器（如 smithay 系）仅在修饰键变化时发 `Modifiers` 事件；应由 `keyboard.rs` 对每个按键喂 `update_key` 自行维护修饰键与 Caps Lock 状态，并将变化同步发给 `zwp_virtual_keyboard_v1.modifiers`。
2. **`key_get_one_sym` 不做 Control 变换**：按住 `Ctrl+A` 时 keysym 仍是 `'a'`，必须结合修饰键状态优先转发快捷键，避免吃掉应用快捷键。
3. **预编辑期间不可直接转发字符键**：处于预编辑状态时直接通过虚拟键盘转发字符键会导致应用内顺序错乱或丢字；结束组词并发送符号必须走 `Action::CommitAndForward`（先 `commit_string` 再转发按键）。
4. **按下与抬起账本必须按“最后一次判定”同步**：长按退格删空预编辑后转为转发时，若抬起事件仍按首次按下时被吃掉而吞掉，GTK/XWayland 会误以为退格一直未松手而无限连删。
5. **焦点离开即会话终止**：合成器发 `deactivate` 的同时即关闭 `text_input` 会话，此时无法再向旧输入框提交半截预编辑（协议固有限制）；因此切中英文与敲符号前会主动先上屏。
6. **`input_popup` 角色不可复用通用 GUI 窗口**：Wayland 规定 surface 角色终身唯一，不能套用自带 `xdg_toplevel` 的 GUI 框架，必须直接向 `wl_shm` 绘制像素。最多保留 6 个缓冲区，收到 `wl_buffer.release` 后才复用或淘汰。全部占用时只保留最新待显示帧，隐藏时丢弃。只收到 `delete_id` 回执后读取返回 `WouldBlock` 时继续轮询。

---

## 5. CI 与发布流程

仓库通过 3 个 GitHub Actions 工作流管理质量门禁与双轨发布：

| 工作流 | 触发方式 | 职责 |
| --- | --- | --- |
| `.github/workflows/ci.yml` | push / PR (`main`) | 自动检查 `cargo fmt`、`clippy -D warnings`、全量单测与文档测试、Mock Wayland 协议集成测试以及 Nix Flake 语法求值 |
| `.github/workflows/release.yml` | 推送 `v*` tag / 手动演练 | 校验 `Cargo.toml` 版本一致性、跑测试、构建 Linux `x86_64` 与 `aarch64` 压缩包（含二进制、4 种 Shell 补全与 SHA-256），自动从 `CHANGELOG.md` 提取说明并发布为 Latest Release |
| `.github/workflows/dict.yml` | 推送 `dict-*` tag / 手动触发 | 从上游 Rime 语料与词表构建全部 `.db.zst` 词包并发布至固定 `dict-latest` 标签（`make_latest: false`，与软件版本 Release 互不干扰） |

### 发版步骤

1. 更新 `Cargo.toml` 中的 `[workspace.package].version` 与 `[workspace.dependencies]` 内部 crate 版本号，运行 `cargo check` 同步 `Cargo.lock`。
2. 在 `CHANGELOG.md` 中将 `[Unreleased]` 整理为对应版本小节（如 `## [0.9.2] - YYYY-MM-DD`）。
3. 提交并打标签推送（例如 `git tag v0.9.2 && git push origin main v0.9.2`），`release.yml` 即自动完成构建与发布。
