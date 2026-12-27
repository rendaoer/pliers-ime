# 配置：TOML 文件 + 运行中改动

[← README](../README.md) · 相关：[自定义教程](customize.md) · [使用](usage.md) · [词库](dictionary.md)

行为全在配置文件里 —— 换方案、换词库、改候选个数、改切换键都不用动代码。

## 配置文件在哪

`~/.config/pliers/config.toml` —— 注意是 **config** 目录，词库在 `~/.local/share/pliers/`。
没有这个文件就用内置默认值（全拼）。想要一份带注释的模板：

```bash
pliers config init          # 写到 ~/.config/pliers/config.toml，已存在就不覆盖（--force 强制）
```

模板本身也躺在仓库里：`crates/pliers-engine/config.example.toml`（`--init-config` 写的就是它，
代码里是 `include_str!` 嵌进去的，不会两边漂移）。最小的一份：

```toml
[scheme]
kind = "full-pinyin"      # full-pinyin | double-pinyin | wubi

[dict]
# path = "~/.local/share/pliers/pinyin.db"
# max_candidates = 7
```

改完**不用重启**：跑着的实例每 0.7 秒看一眼文件的 mtime，自动重读（见[下面](#跑着的时候改配置不用重启)）。

## 输入方案

### 全拼

默认就是它，什么都不用写。查询规则见[实现](internals.md#全拼的几条规矩)。

### 双拼

三套预设 + 自己写键位：

```toml
[scheme]
kind = "double-pinyin"
layout = "natural"        # natural(自然码) | flypy(小鹤) | mspy(微软双拼) | none(空表)

# 可选：在预设上改几个键（layout = "none" 时这里就是全部键位）
[scheme.keys]
ao = "c"                  # 把 ao 从 k 挪到 c
zh = "v"                  # zh/ch/sh 是声母，别的名字都当韵母
```

自然码下 `nihk` → 你好（`hao` 在 `k` 键上），小鹤是 `nihc`。零声母（`ang` → `ah`）
这类规则在 `crates/pliers-engine/src/scheme.rs` 的 `encode()` 里，一个音节两键。

键位写错了会在**启动时**报错，而不是等你打字打不出来才发现 —— 它会反推出你漏了哪个韵母：

```text
Error: "这套双拼键位缺韵母：ai an ang ei en eng ia ian iang iao ie in 等 26 个
        （把它们补进 [scheme.keys]，比如 `ai = \"x\"`）"
```

（单键的感叹词音节 `m`/`n`/`ng` 双拼本来就没法打，不算漏。）

零声母音节（安 爱 昂 欧 恩 儿 …）**两种打法都认**：小鹤自家的规则是"首字母 + 韵母键"
（安 = `aj`、爱 = `ad`），Rime / fcitx5 / 搜狗那边习惯直接打全拼（安 = `an`、爱 = `ai`）——
两种都收，按哪个习惯打都行（`ou` `en` `er` 本来就是全拼，重复的那个自动跳过）。

### 五笔 / 码表方案（`kind = "wubi"`）

五笔（以及郑码、仓颉这类码表方案）走这条：

```toml
[scheme]
kind = "wubi"             # 五笔（郑码/仓颉这类"键本身就是码"的方案也走这条）
name = "wubi"             # 码表在库里的名字；就是 wubi 的话可以不写

[dict]
wubi_path = "~/.local/share/pliers/wubi.db"   # 码表库；默认就是这个位置
```

码表**在自己的一个库里**（跟拼音词库 `pinyin.db` 分开），用自己的码表构建：

```bash
pliers dict build wubi 我的五笔.txt                  # 每行 `词<TAB>码[<TAB>权重]`（rime 那种 .txt 就这格式）
pliers dict build wubi 我的郑码.txt --scheme zhengma # 别的码表：名字要跟 scheme.name 对上
```

分开的好处：重导（或重新下载）拼音词库不会把五笔抹掉，反之也一样。
`pliers status wubi` 看它的现状、`pliers path wubi` 拿路径；
**仓库里没有码表数据**（各家的码不一样、许可也各不相同），所以得用你手上那份 ——
见[词库](dictionary.md#码表方案五笔--郑码--仓颉)和[已知不足](pitfalls.md#已知不足)。

### 整句候选（全拼/双拼共用）

库里没有整词时，把音节切成词拼一句（`nihaoma` → 你好吗），默认开着：

```toml
[scheme]
sentence = true           # 想要"只出词库里真有的词"就设 false
```

做法和局限见[实现](internals.md#整句候选)。

### 自定义输入法（`pliers scheme`）

除了内置全拼（支持 `fuzzy = ["zh=z", "in=ing"]` 模糊音）、双拼、五笔外，还可以在 `~/.config/pliers/schemes/<name>.toml` 定义自己的输入法：

```bash
pliers scheme create latex --kind table           # 自定义码表/符号/短语（支持内联 entries 或纯文本 .txt）
pliers scheme create ziguang --kind double-pinyin # 自定义双拼键位
pliers scheme create southern --kind full-pinyin  # 带模糊音的全拼
pliers scheme list                                # 查看全部内置与自定义方案
pliers scheme validate latex                      # 校验方案语法与词库
pliers lookup alpha -s latex                      # 直接在命令行试打
pliers scheme use latex                           # 启用并热重载（加 --temp 仅改内存）
```

码表方案还支持自定义 `alphabet`（编码字符集）、`max_code_len` + `auto_commit = true`（满码唯一候选自动上屏）以及纯文本/内联 `[entries]` 零数据库运行。保存自定义方案文件后，运行中的实例会在 1 秒内自动热更新。完整从零制作教程见 **[docs/customize.md](customize.md)**。

## 词典与候选数量

```toml
[dict]
path = "~/.local/share/pliers/pinyin.db"        # 拼音词库（派生物，可以随时换/重建）
wubi_path = "~/.local/share/pliers/wubi.db"   # 码表库（五笔/郑码/仓颉，自己用码表构建）
user_path = "~/.local/share/pliers/user.db"   # 用户数据（选过的词/自己拼的句子/拉黑的词）
max_candidates = 7                       # 一页显示几个候选（默认 7）
pool_size = 90                           # 一次准备多少个候选 = 最多能翻多少页（90 就是 10 页，得 ≥ max_candidates）
```

`path` / `wubi_path` / `user_path` 都认 `~`；也可以整个用环境变量顶掉：
`PLIERS_PINYIN=/path/to/pinyin.db`、`PLIERS_WUBI=/path/to/wubi.db`、`PLIERS_USER_DB=/path/to/user.db`。
**哪个库被打开由方案决定**：`scheme.kind = "wubi"` 时用 `wubi_path`，别的方案用 `path`。
（`path` 的默认值以前是 `dict.db`，现在跟另外两个对齐成 `pinyin.db` —— 第一次用新版本时
会自动把老名字那份改名过来，不用手动搬；`PLIERS_DICT` / `PLIERS_DICT_URL` 这些老环境变量也还认。）

**词库、码表库、用户数据是三个文件**：换词库（`pliers dict` / `pliers dict build pinyin`）
只会动 `path`，`wubi_path` 和 `user_path` 里那些"你的五笔码表、你选过的词、你自己拼出来的句子、
你按 Del 拉黑的词"都不受影响；反过来想把输入法的记性清掉，删 `user_path` 那个文件就行，
两个库都不用重装。库和用户数据内部用 SQLite 的 `ATTACH` 连起来，所以排序还是一条 SQL ——
见[词库](dictionary.md#表结构每个库一个文件用户数据单独一个)。

## 输入习惯（engine）

```toml
[engine]
toggle_keys = ["ctrl+space"]   # 中英切换键：ctrl+space / shift（轻按）；[] = 不切
page_keys = ["arrows", "page"] # 整页翻页键：arrows(↑↓) / page(PgUp/Dn) / tab / bracket([]) / minus_equal(-=) / comma_period(,.)；未含 arrows 或 tab 时对应键用于逐个选词
left_right = "cursor"          # 组词中 ←/→ 行为：cursor（编码光标编辑，默认）| candidate（左右逐个选词）
start_mode = "chinese"         # 启动模式：chinese | english
indicator = true               # 切换时那个「中」/「英」小方块
chinese_punctuation = true     # 中文模式下 , → ，（配对引号 “”/‘’；数字后 . : 保持半角）
predict = false                # 上屏后联想下一个词（按 user_bigram 推荐，默认关）
learn = true                   # 记录学习词频到 user.db（false = 全局隐私模式，只读不写）
bracket_pick = true            # 以词定字：[ 取当前词首字、] 取尾字（未开 bracket 翻页时生效）
snippets = ""                  # 自定义短语 TOML 文件路径（留空默认加载 ~/.config/pliers/snippets.toml）
auto_space = false             # 中英文自动加空格（盘古之白，默认关）
calculator = true              # = 前缀内联快捷计算器与中文金额大写
quick_symbol = true            # / 前缀快捷特殊符号面板（自动兼容 /etc/... 路径原文）
traditional = false            # 离线简繁转换：开启后输出繁体中文（与简体共用学习词频）
capital_english = false        # 中文模式下敲首字母大写自动进英文补全（默认关，保持 CapsLock 直通）
```

### 自定义短语（`[snippets]` 与 `snippets.toml`）

既可以在 `~/.config/pliers/snippets.toml` 独立维护（输入法自动热监听，保存即生效），也可以直接在 `config.toml` 中内联 `[snippets]` 段（内联优先）：

```toml
[snippets]
mail = "alice@example.com"
addr = ["北京市海淀区", "上海市浦东新区"]
todo = "TODO({date}): "
shrug = "¯\\_(ツ)_/¯"
"邮箱" = "alice@example.com"
```

* 支持动态模板占位符：`{date}`、`{time}`、`{datetime}`、`{iso}`、`{timestamp}`、`{uuid}`。
* 内置常用触发词：`时间` / `time`、`现在` / `now`、`日期` / `今天` / `date`、`明天` / `昨天`、`星期` / `week`、`时间戳` / `timestamp`、`iso`、`uuid`。

这几项的运行时效果见[使用](usage.md#实用效率工具)。

## 英文候选（english）

中文模式下打英文单词的补全（`hel` → help/hello/hell，空格上屏）。词表编译在二进制里，
**不用下载、也不进词库** —— 行为和判断规则见[使用](usage.md#英文单词补全英文候选)。

```toml
[english]
enabled = true                                       # false = 只有中文候选
limit = 5                                            # 一次最多给几个英文候选
# path  = "~/.local/share/pliers/english.db"         # 词表库（pliers dict update en-common 更新它）
# extra = "~/.config/pliers/my-words.txt"            # 自己额外加的词，排在最前面
```

两个路径都认 `~`，也都能用环境变量顶掉（`PLIERS_ENGLISH` 顶 `path`）。
`extra` 是自己加词的地方（**纯文本**，一行一个）—— 项目名、内部术语、词表里没有的词；
`path` 那个库才是主词表，可以整个换成别的：

```nushell
pliers dict update en-common          # 从 Release 增量更新主词表
pliers dict install en-common --url <别的地址>  # 换成别的源（认 .zst / 纯文本 / file://）
pliers status english                 # 看现在用的是哪份、多少词

# 自己构建一份（词表是文本，一行一个词，`#` 注释）
pliers-dict --english 词表.txt --out ~/.local/share/pliers/english.db
```

词表的来历（上游 FrequencyWords + 我们那份开发词）和重新生成的办法见
[`crates/pliers-engine/data/README.md`](../crates/pliers-engine/data/README.md)。

## 托盘菜单样式

右键菜单默认是分组子菜单（`grouped`），包含中英快捷切换、输入方案、外观主题（含跟随系统）、候选布局、快捷键、候选数与常用开关。Noctalia 的二级菜单是向下展开的独立弹层，没有“返回上一级”；想一次改多项可以切成一层平铺（`flat`）：

```toml
[tray]
menu = "grouped"          # grouped（分组子菜单，紧凑）| flat（一层平铺，好翻）
```

也可以不改文件，直接点菜单底部的「切换为平铺菜单」，或者：

```bash
pliers config set tray.menu flat      # 写进配置文件，跑着的实例会自己重读
```

## 候选框皮肤与外观（`pliers skin`）

默认主题为 `auto`（跟随系统配色：默认浅色 `light`，系统切换到深色时通过 XDG Desktop Portal 自动切换为 `dark`，托盘图标也会同步适配浅/深色状态栏）。同时内置 7 套配色主题（`light` / `dark` / `catppuccin-mocha` / `catppuccin-latte` / `nord` / `tokyo-night` / `gruvbox-dark`），并支持**自定义皮肤文件**（`~/.config/pliers/skins/<name>.toml`）与 `config.toml` 内联覆盖（配色、横/竖排布局、字号、字体、圆角、描边、框内编码栏）：

```bash
pliers skin list                                          # 列出所有内置与自定义皮肤
pliers skin create neon --from tokyo-night --layout vertical
pliers skin edit neon                                     # 保存后 1 秒内热更新
pliers skin use neon                                      # 启用并热重载（--temp 仅临时预览）
pliers skin show neon                                     # 查看皮肤解析后的完整配色与尺寸
```

也可以直接在 `config.toml` 的 `[popup]` / `[popup.colors]` 中覆盖：

```toml
[popup]
theme = "catppuccin-mocha"   # 或自定义皮肤名 / 文件路径
layout = "vertical"          # horizontal（横排）| vertical（竖排）
show_preedit = true          # 框内顶部显示编码
font = "Noto Sans CJK SC"    # 字体家族名或字体文件路径
font_size = 19.0
radius = 12.0

[popup.colors]
bg = "#1e1e2ef2"
sel_bg = "#cba6f7"
sel_fg = "#1e1e2e"
```

更多自定义皮肤实战（竖排、透明色、Nix 声明式配置与全部字段说明）见 **[docs/customize.md](customize.md#一自定义皮肤)**。

## 跑着的时候改配置（不用重启）

输入法起来之后会在 `$XDG_RUNTIME_DIR/pliers.sock` 上听命令，另开一个终端就能问它、改它：

```bash
pliers status [--json]                    # 实例现状 + 词库（给个种类就只看那一块）
pliers config                             # 交互模式：上下选着改配置（支持 `/` 搜索、空格快切、只读配置自动改内存）
pliers config list [--json]               # 分组列出全部可配置项及当前值
pliers config get <项> [--json]           # 读取单项配置值
pliers config set <项> [值] [-t/--temp]   # 写配置文件并热重载（缺值弹选择器，-t 仅改运行中实例内存）
pliers config show | edit | init          # 查看内容 / $VISUAL|$EDITOR 打开 / 生成模板
pliers scheme                             # 交互式管理与切换输入方案（支持 list / use / create / edit / validate）
pliers skin                               # 交互式管理与切换候选框皮肤（支持 list / use / create / edit / show）
pliers reload                             # 手动让它重读一遍配置文件
pliers mode [chinese|english|toggle] [-q] # 打印「中」/「英」、指定模式或翻转一次（状态栏/快捷键用）
pliers lookup <输入>                      # 不启输入法直接命令行试打，看候选与耗时（使用临时副本不写脏 user.db）
pliers dict                               # 交互式管理中英文分类词包（支持 list / install / update / enable / disable / remove / import / build）
pliers user                               # 交互式管理 user.db 学习记录（支持 stats / prune / clear，自动 0600 + VACUUM）
```

**落盘改配置 vs 仅改内存（`--temp`）**：

| | 改哪儿 | 需要实例在跑吗 | 什么时候失效 | 用途 |
| --- | --- | --- | --- | --- |
| `pliers config set … --temp` | 只改内存里那份配置 | **需要** —— 通过 Unix socket 发给正在跑的进程 | 重启就回去 | 试手感（"小鹤换微软试试"） |
| `pliers config set …` | 写进 `~/.config/pliers/config.toml`（若配置为只读文件则自动改为改内存） | 不需要（可写配置没跑也能改） | 不会失效 | 定下来（写的时候注释、空行、行尾注释都留着） |

（`pliers dict …` / `pliers status …` / `pliers path` 这些都不需要实例在跑；
只有 `config set --temp`、`reload`、`mode` 是跟**正在跑的那个进程**说话 —— `pliers status` 没实例时
照样把字典报出来，只是最上面那行会写「没在跑」。）

没在跑却敲了 `pliers config set … --temp` 的话，它会说「连不上正在跑的输入法」并顺手提示去掉 `--temp` 直接写配置文件
（`pliers reload` 也一样要实例 —— 没实例时"现状"就是配置文件本身，`pliers config show` 直接看）

**配置文件改了就自动生效**：跑着的实例每 0.7 秒看一眼文件的 mtime，发现变了就重读
（`pliers config set`、`$EDITOR` 里保存、`echo >>` 都算），不用重启、也不用敲 `reload`。
改坏了不慌：新配置建不出引擎就**继续用旧的**，只在 stderr 上吼一句
（`pliers: 配置文件有问题，继续用旧的：…`）。

`pliers status` 一项一行（服务端给的是 tab 分隔的 `名=值`，排版在命令行这边做的，
所以 `socat` 接上去也是一眼看懂的数据）：

```
实例        正在跑（socket /run/user/1000/pliers.sock）
方案        双拼（小鹤）
词库        /home/dao/.local/share/pliers/pinyin.db（86 MB）
词条        996446（单字 51855 + 词 944591）
候选        一页 9 个，池子 90 个
用户数据    /home/dao/.local/share/pliers/user.db（8 KB）
英文候选    开（词表 25223 个词，一次最多 5 个）
中英切换    ctrl+space
中英提示    开
模式        中（启动时 chinese）
配置文件    /home/dao/.config/pliers/config.toml
socket      /run/user/1000/pliers.sock
```

实例在跑的时候，`pliers status` 只问它就够了（词库被实例独占着，命令行再去开一次只会
得到"读不了"，还白等几秒）；要看磁盘上那份的详细体检，先停掉实例，再
`pliers status pinyin` / `pliers status english`。`pliers doctor` 则是"打不出字"时用的：
它一项一项检查字体、词库、Wayland、下载/解压工具，标出 ✗ 的还会告诉你怎么修。

### 交互模式

`pliers set` / `pliers config` 不带参数就是交互模式 —— 可滚动的上下选列表（矮终端自动视口滚动，按 `/` 可按中文标签或英文键名实时过滤，↑↓ 或 j/k 挪、Enter 确认、q/Esc 退出）；只给配置项名如 `pliers config set popup.theme` 也会直接弹出该项的选择器或带光标移动的行输入框（支持 `←→`/`Home`/`End`/`Ctrl+U`/`Ctrl+W`）：

```
$ pliers set
现在跑着的是：
方案         双拼（小鹤）
…

? 要改哪一项？
    输入方案     double-pinyin      full-pinyin / double-pinyin / wubi
❯   双拼键位     flypy              natural / flypy / mspy / none
    整句候选     开                 true / false
    码表名       —                  手输
    拼音词库文件 /home/dao/.local/share/pliers/pinyin.db   手输
    一页候选数   9                  1 / 2 / 3 / 4 / 5 / 6 / 7 / 8 / 9
    …
    用户数据文件 /home/dao/.local/share/pliers/user.db   手输
    码表库文件   /home/dao/.local/share/pliers/wubi.db   手输
    重新读配置文件
    看完整现状
  ↑↓ 选择 · Enter 确认 · q 退出
```

选中一项之后：**有固定选项的**再给一个列表上下选，光标先停在现在这个值上（带绿点 ●）；
**要手输的**（三个文件路径、池子深度、码表名）给一行输入框、预填现在的值。
中文按两列算宽度，所以列是对齐的；`NO_COLOR=1` 或重定向到文件时自动不上色。

改完把结果和新的现状打在滚动历史里，回到列表时**光标停在你刚改的那项上** —— 连着调几项不用重新挪。

没终端时（管道、脚本、CI）自动退回行式：把项列出来（带 `<项>` 名字），输编号或直接
`<项> <值>` —— 这样交互模式也能自动化测（mock 那套测试就是两边都跑一遍）。

### 几个要点

* **`set` 只改正在跑的那个实例，不写配置文件** —— 下次启动还是配置文件里的值。
  想让它长期生效，就把同样的值抄进 `~/.config/pliers/config.toml`。
* 改完**立刻**生效：`set scheme.kind double-pinyin` + `set scheme.layout flypy` 之后，
  下一个键就按小鹤解。mock 测试验的就是这个：客户端跑着的时候切方案，再喂 `nihc` → 提交「你好」。
* 值写错了会**整个退回**，正在跑的实例不受影响：`scheme.layout 只认 natural（自然码）/
  flypy（小鹤）/ mspy（微软）/ none，给的是 "flpy"`（退出码 1）。`config set` 同一个校验，
  验不过**不写文件**。
* 中/英模式在 `reload`/`set` 之后**保持不变**（不会跳回 `start_mode`）；
  打到一半的拼音也留着 —— 重建引擎时会把它塞回去、按新方案重查候选。
* `pliers set` 不连合成器 —— 它只跟已经跑着的那个实例说话，不会抢 seat。

实现就一条 Unix socket 上的一问一答（纯文本，`socat - UNIX-CONNECT:$XDG_RUNTIME_DIR/pliers.sock`
也能直接跟它说话）。主循环用 `poll(2)` 同时等 Wayland socket 和它，所以没开线程、也没加定时器 ——
见 `crates/pliers-wayland/src/control.rs` 和 `poll.rs`。socket 路径可以用 `PLIERS_SOCKET` 改。

## 命令与 shell（Nushell 等）

文档里所有命令在 bash 和 Nushell 里都能直接跑（在 Nushell 0.115 上验过）。
只有三处写法两边不一样，文档里已经都避开了：

| 想干的事 | bash / zsh | Nushell |
| --- | --- | --- |
| 临时设环境变量再跑 | `PLIERS_DEBUG=1 cargo run` | 一样能写（nushell ≥0.99）<br>老版本用 `with-env { PLIERS_DEBUG: 1 } { cargo run }` |
| 连着跑两条 | `a && b` | `a; b`（nushell **不支持** `&&`） |
| 命令换行接着写 | `cmd \` | nushell **不支持** `\` 续行，写成一行或用括号 |

`~` 在两边都会展开（包括传给 `cargo` / `curl` 这种外部命令的参数），`mkdir` 在 Nushell 里
本身就会建中间目录，不用 `-p`。

托盘图标默认开（`[engine]` 里没有开关）；不想要就 `PLIERS_NO_TRAY=1 pliers`。mock 测试
也是这么关的，免得每跑一个场景都往真桌面的 tray 里挂一个图标。托盘右键菜单里改的方案/开关
会**写回配置文件**（跟 `pliers config set` 一样），不是只改内存。
