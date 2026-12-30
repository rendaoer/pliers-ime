# 更新日志 (Changelog)

本文件遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 规范，版本号遵循 [语义化版本 (SemVer)](https://semver.org/lang/zh-CN/)。

## [Unreleased]

## [0.11.0] - 2026-12-30

### 新增

- `pliers lookup --explain` 可查看候选的规范码、词段、语料分、搭配分与个人调频，支持与 `--json` 同用。

- **双拼体验全面增强**：
  - 双拼接入模糊音（`scheme.fuzzy`）与相邻键颠倒纠错（`scheme.typo_correct`）。
  - 候选框顶部编码栏自动将双拼编码按两键音节分组展示并精确映射编辑光标，新增可选解码全拼提示（`popup.preedit_pinyin`）。
  - 新增主行快选第 2 / 第 3 候选开关（`engine.quick_pick`）：组词中按 `;` 直出第 2 候选、`'` 直出第 3 候选（非组词态仍正常输出中文标点，全拼隔音与微软双拼自动让步）。
  - 新增反引号 `` ` `` 引导的轻量辅助码过滤（`engine.aux_code` / `engine.aux_table`）：内置常用高频重码单字小鹤形码表，并支持热加载外部纯文本形码表（`~/.config/pliers/aux.txt`）。
- **交互与同步增强**：
  - **一站式多标签 TUI 管理面板**：`pliers config` / `dict` / `skin` / `scheme` / `user` 合并入统一顶栏标签会话，支持 `Tab` / `Shift+Tab` / `1–5` 零闪烁跨页切换并保留各页光标位置。
  - **地址栏/终端自动临时英文**（`engine.auto_english_purpose`，默认开启）：识别标准 `zwp_text_input_v3.content_purpose`（URL / Email / Number / Digits / Terminal），自动临时切换英文并在离开焦点时恢复。
  - **轻按 Shift 超时防误触与左右键区分**：新增 `engine.shift_tap_ms`（默认 300ms）与 `lshift` / `rshift` 切换键选项。
  - **`pliers user export` / `import [--replace]`**：支持个人学习数据（`user.db`）的 JSON 导出备份与跨设备智能累加合并导入。
- **渲染与视觉增强**：
  - 接入 Wayland `wp_fractional_scale_v1` + `wp_viewporter` 与 `wl_surface` v6 `preferred_buffer_scale`，实现 1.25x / 1.5x / 1.75x 分数缩放物理像素 1:1 清晰渲染。
  - 支持 `popup.theme = "auto"` 自定义浅/深主题映射（`popup.theme_light` / `popup.theme_dark`）、可选柔和底部投影（`popup.shadow`）及超长候选省略号截断（`…`）。

### 变更

- `pliers config` 首页只显示 8 项常用设置。按 `←` / `→` 切换分类，按 `/` 搜索全部设置。返回分类时保留上次选中的位置。
- 配置面板仅在选择或轮换字体时扫描系统字体，减少打开面板和修改其他设置时的等待。
- 词库 SHA-256 校验复用 HTTPS 已使用的 `ring`，精简 `toml` 和 `tiny-skia` 的功能开关。仅在构建预览示例等开发目标时编译 PNG 编解码库。
- 开发版精简第三方依赖的调试信息，保留回溯行号和项目自身的完整调试信息。
- 优化带上文的连续输入，按文字索引个人编码，每个候选只计算一次排序分。分类词包缓存支持默认候选池深度，按最近访问顺序逐项淘汰。
- 候选框复用不同尺寸的共享内存，最多保留 6 个缓冲区。合成器归还较慢时只补画最新一帧。

- 新建拼音词库预生成简拼表，旧包按首音节和第二音节首字母查询，避免首次简拼时扫描整库。全拼切分跳过不可达后缀，整句搜索减少字符串复制。

- **事件驱动极简系统托盘**：
  - 移除托盘后台 500ms 定时轮询，改由主循环事件驱动推送状态，实现空闲 0 唤醒、切模式 0ms 瞬时刷新。
  - 托盘右键菜单精简为 7 行平铺结构（零二级子菜单、无滚动条），完整与连续配置通过「打开管理面板…」自动唤起终端进入一站式多标签 TUI（支持 `xdg-terminal-exec` / `$PLIERS_TERMINAL` 与 `app-id="pliers-tui"` 浮动弹窗规则）。
- **性能优化**：为字体字形覆盖检测新增单字符缓存与光栅缓存上限，SQLite 只读词包按文件体积自适应页缓存大小。

### 修复

- 修复候选框缓冲区淘汰后协议对象未销毁，以及只收到回收回执时可能退出的问题。
- 选词词频和相邻词写入失败时一并回滚，恢复个人学习缓存。

- 修复地址栏和终端未切英文、姓名和日期时间框误切英文，以及手动切回中文后被重复 `done` 事件覆盖的问题。
- 敏感输入框屏蔽按键和输入内容调试日志，并暂停删词。试打快照包含已提交但尚未写回主文件的 WAL 数据。
- 改善“我想再重试一下”“开心地笑了”和末尾半音节“好好用”的首选，稳定多词包同分候选顺序。

- 修复双拼奇数键（如 `wom`、`key`、`veg`）误触发英文补全闪跳抢占首位的问题。
- 修复启动 pliers 前或非焦点期间已开启 Caps Lock / 切换 XKB 键盘布局时，本地 `xkb::State` 的锁定修饰键与布局组不同步的问题。

## [0.10.0] - 2026-12-30

### 新增

- **增强 `/` 符号与斜杠命令面板**：
  - 支持**分类下钻浏览**：输入 `/` 保留 `/` 在首位，紧跟高频符号与可下钻分类入口（如 `表情 /bq`、`箭头 /jt`、`时间 /time`），选中后直接展开对应列表；输入 `//` 展示完整目录。
  - 支持**模糊匹配、单字符纠错与同义词**（如 `/emjoi`、`/tj`、`/arw`、`/grk`、`/face`、`/money`）以及**单符号直达**（`/pi`→`π`、`/alpha`→`α`、`/check`→`✓`、`/rmb`→`¥` 等）。
  - 支持 `/` 下**动态实用命令**：`/time`（`/sj`）、`/date`（`/rq`）、`/week`（`/xq`）、`/ts`、`/iso`、`/uuid`。
  - 支持 **`/单词` 斜杠命令补全**：内置高频 AI Agent / CLI 命令表（`/compact`、`/plan`、`/swarm`、`/grill-me` 等）融合英文词库前缀补全，并自动学习常用 `/命令` 频次（不污染中文上下文）。
- **全拼拼写纠错 (`scheme.typo_correct`)**：默认开启常见习惯误拼（`gn→ng`、`mg→ng`、`iou→iu`、`uei→ui`、`uen→un`、`nue/lue↔nve/lve`）与单次相邻按键颠倒纠错（如 `nihoa→nihao`、`woemn→women`），仅在原串无正常拼音切分时触发，零干扰正常拼音与英文单词。
- **数据驱动的统计 Bigram 语言模型 (`cn-lm`)**：
  - `pliers-engine` 支持挂载只读 SQLite `bigram` 表（独立 `lm_dbs` 快路径 + 内存查询缓存），自动与内置 `data/bigram.toml` 与个人 `user_bigram` 融合，同时增强整句 Viterbi 消歧、上文重排与冷启动上屏联想。
  - `pliers-dict` 新增 `--arpa`（支持导入 fcitx5/libime 的 `lm_sc.arpa`）与 `--bigram`（自定义 TSV）导入模式。
  - 新增官方扩展词包 `cn-lm`（默认勾选，万象/雾凇/白霜所有主词库共用），`.github/workflows/dict.yml` 自动拉取并构建发布 `pinyin-lm.db.zst`。
- **持续集成与发布流程**：
  - 新增 `.github/workflows/ci.yml`：在 push / PR 上自动运行 `cargo fmt`、`cargo clippy -D warnings`、全量单元测试、文档测试、Mock Wayland 协议集成测试以及 Nix Flake 语法求值校验。
  - 新增 `.github/workflows/release.yml`：推送 `v*` 标签自动校验 `Cargo.toml` 版本一致性、跑测试、构建 Linux `x86_64` 与 `aarch64` 预编译压缩包（含 `pliers`、`pliers-dict` 与 4 种 Shell 补全脚本）、发布 GitHub Release 并自动按依赖顺序发布全部 crate 至 crates.io。
  - 将词库下载基址固定至独立标签 `dict-latest`，与 `v*` 软件版本 Release 彻底解耦，互不抢占 GitHub `Latest` 标记。

### 重构

- 拆分全仓超长源文件为职责清晰的目录子模块：
  - `pliers-engine`：`lib.rs`（`types` + `engine/{mod,candidates,input,commit,tests/}`）、`dict/`、`config/`、`scheme/`、`packs/`、`skin/`、`sentence/`，并将静态二元搭配数据移出源码至 `data/bigram.toml`。
  - `pliers-wayland`：`lib.rs` + `state.rs` + `command.rs`、`tray/{mod,menu,icon,tests}`。
  - `pliers-cli`：`dict_cmd/{mod,manage,install,ops}`、`tui/{mod,session,render,tests}`。
  - `pliers-popup`：`font/{mod,discover,tests}`。
- 统一运行 `cargo fmt --all`（保留静态语言模型表手工对齐格式）。

### 修复

- 修复重复按键状态下未跟踪的幽灵长按连击问题，并更新 Mock Wayland 端到端测试使其全量通过（30/30）。
- 更新 CI 工作流（补充 `xkbcli` 依赖、升级 GitHub Actions 至 Node 24 兼容版本）并更新 `flake.lock`。

## [0.9.1] - 2026-12-29

### 变更

- 升级核心依赖：`cosmic-text 0.19`、`tiny-skia 0.12`、`rusqlite 0.44`、`ksni 0.4`、`zbus 6`、`notify 9`、`ratatui 0.30`、`crossterm 0.29`、`xkbcommon 0.9`、`sha2 0.11`、`ruzstd 0.9`、`zhconv 0.4`。
- 精简无用依赖特性：关闭 `ratatui` / `zbus` / `ksni` / `zhconv` 默认冗余特性，避免引入 `tokio`、`termwiz`、`zstd` 等额外依赖树。
- 清理 `flake.nix` 中不再需要的 `wayland`、`wayland-scanner`、`bindgenHook` 构建依赖；二进制动态链接精简为仅 `libxkbcommon` 与 `libsqlite3`。

## [0.9.0] - 2026-12-28

### 新增

- **全新独立 CLI 与全屏双栏 TUI (`pliers-cli`)**：基于 `clap` + `ratatui` + `crossterm` 重构命令行与全屏交互管理界面（`pliers dict` / `config` / `scheme` / `skin` / `user` / `init` / `guide`）。
- **高级输入特性**：
  - 支持内置中英文 Emoji 表情词包 `cn-emoji` 与全彩 Emoji 渲染。
  - 支持以词定字（`[`/`]`）、自定义短语与动态模板（`snippets.toml`）、动态时间/日期输出、`=` 内联计算器、`/` 快捷符号面板、离线简繁一键切换、盘古之白（中英文自动加空格）、`←`/`→` 编码光标编辑与可配置翻页/选词键。
  - 新增 `-r` / `--replace` 开发调试接管开关：自动暂停运行中的 `pliers.service`，退出后自动恢复。
- **候选框渲染引擎升级**：迁移至 `cosmic-text` + `tiny-skia`（HarfBuzz 整形、多字体回退、自动过滤无字形生僻字、系统字体发现与交互/托盘一键切换）。
- **纯 Rust 零 C 压缩依赖**：下载与解压迁移至 `ureq` + `ruzstd` + `sha2`，简繁转换迁移至 `zhconv`，文件热监听迁移至 `notify`（`inotify`）。
- **文档与预览图**：全面重构用户与开发文档，在 `README.md` 增加候选框、终端管理面板与 7 套内置主题的实景渲染预览图。

### 修复

- 按输入码隔离个人词频（`user_code_word`）与上文消歧保护，修复多音字跨读音污染及未调频表情抢占首位问题。
- 修复可变中文字体（`NotoSansCJK-VF`）字重异常与误落日文等宽字体问题。
- 支持只读配置（Nix / Hjem）下交互修改内存生效与词包状态同步。
- `Del` 键改为仅恢复词库词权重或删除用户自造词，不再拉黑基础词库词条。

## [0.8.1] - 2026-12-25

### 新增

- 支持分类词包系统（万象 / 雾凇 / 白霜 / 维基百科与英文分类词包）与 `pliers dict` 管理命令。
- 托盘菜单与候选框支持跟随系统浅/深色主题（`popup.theme = "auto"`），重做 7 套内置配色。
- 扩充静态中文二元语言模型并加强 `user.db` `0600` 权限与密码/敏感输入框隐私防护。

## [0.8.0] - 2026-12-24

### 新增

- 支持自定义输入法方案（`scheme`）与自定义皮肤（`skin`），以及 Nix 模块类型定义。
- 命令行新增 `scheme`、`skin`、`lookup` 等子命令。

## [0.7.1] - 2026-12-20

### 新增

- 优化多词整句联想，新增多套候选框内置主题。

## [0.7.0] - 2026-12-17

### 变更

- 词库后端从 `turso` 切换为 `rusqlite`（系统 SQLite）。

## [0.6.0] - 2026-12-17

### 新增

- 支持只读 / symlink 配置（Nix / Home Manager / Hjem 环境下在线改内存状态），新增 Hjem 模块。
