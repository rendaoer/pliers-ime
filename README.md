# pliers（钳子）

一个从零手写的 Wayland 中文输入法：全拼 / 双拼 / 五笔，整句候选，中文模式下还能补全英文单词。
敲 `nihao` + 空格 → 「你好」；`hel` + 空格 → `help`。

![候选框：你好、拟好、你、尼、逆……](docs/assets/popup.png)

*候选框（mock 合成器截图，`nihao` → 你好）*

## 五分钟上手

```bash
nix run github:rendaoer/pliers-ime -- init   # 或：cargo install pliers-ime && pliers init
pliers doctor                                # 自检，缺什么会告诉你（词库缺了还会问你装不装）
pliers                                       # 启动输入法，打 nihao + 空格试试
```

`pliers init` 是向导：选方案（全拼/双拼）、双拼键位、候选数，写配置，再问你要不要下载词库。
之后想改设置：`pliers config set`（交互）；想要命令补全：`pliers completions fish`。
遇到问题先看 [docs/pitfalls.md](docs/pitfalls.md)。

## 特性

* **输入方案**：全拼、双拼（自然码 / 小鹤 / 微软）、五笔 / 郑码 / 仓颉（码表方案）。
  全拼和双拼有音节切分、整句候选、词频排序和用户调频 → [排序原理](docs/ranking.md)
* **候选框不会空着**：查不到就把原文贴出来（`wm` → `[wm]`）；单个字母覆盖该字母开头的全部音节
* **英文补全**：两万五千词的词表，打一半就补全（`hel` → help/hello）；
  还挂在拼音上的串（`shou`）永远只出中文
* **托盘图标**：`StatusNotifierItem`，Noctalia / waybar / KDE 自动发现；左键切中英文，
  右键是配置菜单 → [托盘](docs/usage.md#托盘图标自动)
* **词库在 SQLite 里**：[turso](https://github.com/tursodatabase/turso) 读写，加词、调权重直接用 SQL
  → [词库](docs/dictionary.md)
* **命令行**：`init` 向导、`doctor` 自检、缺参数就交互选择、给了参数就直接执行；
  词库下载支持镜像、断点续传、sha256 校验；有 bash/zsh/fish 补全
* **Nix**：自带 flake 和 Home Manager 模块 → [Nix](docs/nix.md)
* **测试**：272 个单测 + 30 个 mock 合成器场景，不需要真合成器、不需要词库

**怎么画的**：没有 GUI 框架，候选框是自己往 `wl_shm` 画像素，直接用 `wayland-client` 跟合成器说协议。
候选框用的 `zwp_input_popup_surface_v2` 必须在**创建它的那条连接**上画，所以没套 imekit 之类的封装。

## 安装

```bash
nix run github:rendaoer/pliers-ime -- init      # Nix：直接跑（或 nix profile install）
cargo install pliers-ime && pliers init         # crates.io（需要 libxkbcommon 开发包）
```

Nix / NixOS / Home Manager、源码构建、词库下载（镜像、离线、自己构建）、
装好了打不出字怎么排查，见 **[docs/install.md](docs/install.md)**。

## 常用命令

命令都是**动词在前、种类在后**（种类就三个：`pinyin` / `wubi` / `english` —— 字典是个总概念）：

```bash
pliers status [种类]         # 看现状：不给种类 = 正在跑的实例 + 所有库
pliers doctor                # 自检：字体、词库、Wayland、下载工具（打不出字先看它）
pliers path   [名字]         # 文件都在哪（config / pinyin / wubi / user / english / corpus / socket）
pliers build  <种类> [文件]  # 自己构建（pinyin 下语料；wubi 用自己的码表；english 可给自己的词表）
pliers fetch  <种类|all>     # 从 Release 下载预构建的（--mirror 换镜像、--force 重装）
pliers update                # 哪个旧就更新哪个（已经一样就跳过）
```

运行中也能改（`set` 只改内存，重启就回去；`config set` 写文件并保留注释）：

```bash
pliers set                          # 交互模式：上下选着改
pliers set scheme.kind double-pinyin
pliers config set scheme.layout flypy
pliers reload
pliers mode [chinese|english]
pliers toggle
```

区别和每一项的取值见 [docs/config.md](docs/config.md)。

## 文件

每个库一个文件（外加用户数据），各管各的：

| 文件 | 是什么 | 怎么更新 |
| --- | --- | --- |
| `~/.local/share/pliers/pinyin.db` | 拼音词库 + 音节表（约 86 MB） | `pliers fetch pinyin --force` / `pliers build pinyin` |
| `~/.local/share/pliers/wubi.db` | 码表库（五笔/郑码/仓颉，用自己的码表建） | `pliers build wubi <码表.txt>` |
| `~/.local/share/pliers/user.db` | 你选过的词、自己拼的句子、按 `Del` 拉黑的词（几个库共用） | 自动写；想清空就删掉它 |
| `~/.local/share/pliers/english.db` | 英文候选词表（SQLite，25223 词） | `pliers fetch english` / `pliers build english 词表.txt` |

老版本里拼音词库叫 `dict.db`，第一次用新版本时会自动改名成 `pinyin.db`；改名失败
（文件系统只读之类）就继续用老名字那份。

重导拼音词库不会弄丢你的习惯（`user.db` 是另一个文件），也不会把五笔抹掉。英文词表
没装/读不了时，引擎会用二进制里那份兜底。表结构、权重和 SQL 用法见
[docs/dictionary.md](docs/dictionary.md)。

## 配置与托盘

配置默认是全拼，不用写任何文件；要一份带注释的模板就 `pliers --init-config`。
改完不用重启：跑着的实例每 0.7 秒看一眼文件 mtime，自动重读。每一项见 [docs/config.md](docs/config.md)。

托盘图标是自动的（输入法启动时注册 `org.kde.StatusNotifierItem`），显示当前「中」/「英」，
左键切中英文，右键菜单改的会写回 `config.toml`；不想开：`PLIERS_NO_TRAY=1 pliers`。
更想要 bar 里的一行文字，可以用 `contrib/noctalia` 的文字版插件，二选一。

**同一个 seat 上只能有一个输入法**：起第二个实例时旧实例会退出，所以别同时跑两个。

## 按键速查

| 按键 | 行为 |
| --- | --- |
| `a`–`z`（小写） | 组词；**只有小写参与匹配**，大写一律当英文字符 |
| 打英文单词 | 给补全候选（`hel` → help/hello/hell，`kuber` → kubernetes）：切不出拼音时才出，空格上屏选中的那个 |
| 空格 | 上屏选中的候选（可能是"只匹配了前面一段"的分段候选） |
| `←` `→` / `Tab` / `Shift+Tab` | 挪选中的候选（挪出这一页会自动翻页） |
| `↑` `↓` / `,` `.` / `-` `=` / `PageUp` `PageDown` | 整页翻，页内位置保持 |
| `1`–`9` / 小键盘 `1`–`9` | 选这一页的第几个 |
| 其他符号 | **先把候选上屏、再把符号转给应用**（反了屏幕上就是 `,你好`） |
| 大写字母 | 没组词 → 原样转发；组词当中 → 并进预编辑，整串当英文原文 |
| 回车 / `Esc` | 原样提交 / 取消这次组词（这个键不给应用） |
| 退格 | 删掉一个字符；**按住不放会一直删**（跟普通键盘一样） |
| `Del` | 删掉**自己拼出来的**候选（词库里原本就有的删不了）；按住不放会重复 |
| `Ctrl` + 空格 | 切中英文（可在配置/托盘菜单里改；切换时半截拼音先上屏） |
| `Ctrl` / `Alt` / `Super` + 任何键 | 不组词，原样转发 |

完整行为、中文标点、英文候选的规则、分段上屏的"记性"见 [docs/usage.md](docs/usage.md)。

## 开发与测试

```bash
cargo test --workspace        # 272 个单测，不需要合成器、不需要词库
./tools/run_mock_tests.sh     # mock 合成器跑 30 个场景（含在线改配置）
nix build .#                  # 只编包（同时产出 pliers 和 pliers-dict）
nix develop                   # Rust + libxkbcommon + wayland + bindgen
```

`PLIERS_DEBUG=1 pliers` 会把每个按键的判定过程打到 stderr；`pliers doctor` 先查环境。
更细的测试说明见 [docs/testing.md](docs/testing.md)。

## 文档

| 文档 | 讲什么 |
| --- | --- |
| [docs/usage.md](docs/usage.md) | 按键全表、大写字母为什么不参与匹配、中英文切换、中文标点、分段上屏 + 记性、`Del` 的语义 |
| [docs/config.md](docs/config.md) | `config.toml` 每一项（全拼/双拼/码表/engine/english）、`pliers set` vs `pliers config set`、自动重读、交互模式 |
| [docs/install.md](docs/install.md) | 安装与部署：Nix / NixOS / Home Manager、源码构建、词库下载与镜像、打不出字怎么排查 |
| [docs/ranking.md](docs/ranking.md) | 选词排序原理：词频 + 调频、整句 Viterbi 的每个常量、怎么跑排序回归测试 |
| [docs/dictionary.md](docs/dictionary.md) | 词库怎么装、换源、自己从语料构建、表结构与权重、用 SQL 加词、`lookup` 看候选 |
| [docs/internals.md](docs/internals.md) | crate 划分、Wayland 协议、**为什么拼音查询不能交给 SQL**、整句候选、长按重复、候选框怎么画 |
| [docs/pitfalls.md](docs/pitfalls.md) | 实测踩出来的坑（Ctrl+A 被吃掉、松手后应用以为键还按着……）+ 已知不足 |
| [docs/testing.md](docs/testing.md) | 单测、跑起来、`PLIERS_DEBUG`、`pliers doctor`、mock 场景都验了什么 |
| [docs/nix.md](docs/nix.md) | flake 安装、Home Manager 模块、NixOS `/etc/nixos` 改法、词库和 service 的注意事项 |

## 代码结构

一个 cargo workspace，按"谁管什么"切成五块（详细文件分工见 [docs/internals.md](docs/internals.md)）：

| crate | 管什么 |
| --- | --- |
| `crates/pliers-engine` | 按键状态机 + 输入方案（全拼/双拼/码表）+ 词库 + 英文词表 + 配置 |
| `crates/pliers-popup` | 候选框长什么样：找字体、排版、画像素、共享内存文件 |
| `crates/pliers-wayland` | 跟合成器说协议：注册、抓键盘、转发按键、贴候选框、托盘图标 |
| `crates/pliers-ime` | `main()`：读配置、把上面几个拼起来（命令是 `pliers`） |
| `crates/pliers-dict` | 导入工具：rime 词库（`.dict.yaml`）→ SQLite 词库 |

这么切是为了**输入方案、词库、候选框长相都能脱离合成器跑测试**，协议层里只剩下
"Wayland 要求这么做"的东西：

* 换输入方案 → 改 `~/.config/pliers/config.toml`；加一套新方案 → 在 `scheme.rs` 里实现 `Scheme`
* 加词 / 调词频 → 用 SQL 改词库，或者重新跑一遍 `pliers-dict`
* 换候选框长相（甚至换成 egui/Slint 画）→ `crates/pliers-popup`
* 加协议功能（比如 `delete_surrounding_text`）→ `crates/pliers-wayland`

## 许可

* **代码**：[MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)，随你挑一个用
* **词库资产**（Release 里的 `pinyin.db.zst`）：**GPL-3.0** —— 它是
  [rime-frost](https://github.com/gaboolic/rime-frost) 那份 GPL-3.0 语料的衍生作品，
  跟代码的许可是两回事。不想碰它就 `pliers build pinyin` 自己从上游构建（那只是下载语料，
  不涉及再分发）—— 见 [docs/dictionary.md](docs/dictionary.md#许可)
* **英文词表数据**（`crates/pliers-engine/data/english.txt`，编译进二进制那份兜底；发布出去的
  `english.db.zst` 也是它的衍生作品）：
  **CC-BY-SA-4.0** —— 词频来自 [FrequencyWords](https://github.com/hermitdave/FrequencyWords)
  的 `en_50k`（OpenSubtitles2018 词频）；里面掺的开发常用词
  （`tools/english-extra.txt`）是本项目自己写的，跟代码同许可。出处和重新生成的步骤见
  [data/README.md](crates/pliers-engine/data/README.md)

## 名字

**pliers / 钳子** —— 螃蟹那对钳子。crates.io 上 `pliers` 已被占，所以主包叫
`pliers-ime`，但**命令还是 `pliers`**（配置目录 `~/.config/pliers/`、环境变量 `PLIERS_*` 也一样短）。
