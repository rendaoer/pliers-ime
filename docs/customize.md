# 自定义教程：自定义输入法与自定义皮肤

[← README](../README.md) · 相关：[配置](config.md) · [词库](dictionary.md) · [Nix](nix.md)

pliers 把**输入方案**和**候选框皮肤**都做成了独立的 TOML 文件：不需要改代码、不用重新编译，写好文件保存后，运行中的输入法会在 **1 秒内自动热更新**。

* 自定义皮肤目录：`~/.config/pliers/skins/`（可用 `pliers path skins` 查看）
* 自定义输入法目录：`~/.config/pliers/schemes/`（可用 `pliers path schemes` 查看）

---

## 一、自定义皮肤

皮肤支持两种写法，优先级从低到高叠加：

```text
内置主题（7 套） → 自定义皮肤文件（skins/<name>.toml） → config.toml 的 [popup] 内联覆盖
```

### 1. 快速上手：5 分钟做一个自己的皮肤

```bash
# 1. 基于 nord 主题生成一份竖排皮肤模板
pliers skin create neon --from nord --layout vertical

# 2. 用默认编辑器打开修改配色、圆角、字体、字号
pliers skin edit neon

# 3. 先在运行中的实例里临时预览（重启恢复，不改 config.toml）
pliers skin use neon --temp

# 4. 满意后正式写入配置并热更新
pliers skin use neon
```

随时查看当前或指定皮肤解析后的完整参数：

```bash
pliers skin list           # 列出全部内置 + 自定义皮肤（支持 --json）
pliers skin show neon      # 查看解析后的布局、字号、字体和所有颜色值
```

### 2. 实战：写一个竖排赛博霓虹皮肤

新建或编辑 `~/.config/pliers/skins/cyber.toml`：

```toml
name = "cyber"
description = "竖排赛博霓虹风格"
# 可选：继承一套内置主题当底色，下面只需写你想改的那几项
extends = "tokyo-night"

# horizontal（横排，默认）| vertical（竖排）
layout = "vertical"
# 在候选框顶部显示当前输入的编码（竖排推荐开启）
show_preedit = true

# 可选：指定字体家族名或字体文件路径（支持 ~）
# font = "LXGW WenKai"
# font = "~/.local/share/fonts/MyFont.ttf"

# 尺寸与圆角（单位：逻辑像素，HiDPI 会自动缩放）
font_size = 20.0
index_size = 12.0
radius = 12.0
item_radius = 8.0
border_width = 1.5         # 设为 0.0 即无边框
padding = 10.0
item_padding = 10.0
gap = 6.0

# 配色支持 #RGB / #RGBA / #RRGGBB / #RRGGBBAA
[colors]
bg = "#10121cf0"           # 半透明深蓝黑底
fg = "#e0f7ff"             # 候选字
dim = "#6c7a96"            # 序号与页码
sel_bg = "#00e5ff"         # 选中项高亮块
sel_fg = "#0b0d14"         # 选中项文字
sel_dim = "#104c5c"        # 选中项序号
border = "#00e5ffcc"       # 描边色
preedit = "#ff2a85"        # 框内顶部编码颜色
```

然后启用：

```bash
pliers skin use cyber
```

> 启用后，只要继续编辑保存 `cyber.toml`，运行中的 pliers 会自动感知文件变化并实时刷新候选框，调色非常方便。

### 3. 不想新建皮肤文件？直接在 `config.toml` 里微调

如果只是想在内置主题上改个竖排、调大字号或换个选中色，可以直接写在 `~/.config/pliers/config.toml`：

```toml
[popup]
theme = "catppuccin-mocha"
layout = "vertical"
show_preedit = true
font = "Noto Sans CJK SC"
font_size = 21.0
radius = 12.0

[popup.colors]
sel_bg = "#f5c2e7"
sel_fg = "#1e1e2e"
```

也可以直接用命令行单项修改：

```bash
pliers config set popup.layout vertical
pliers config set popup.show_preedit true
pliers config set popup.font_size 21
```

### 4. 在 Nix / Home Manager / Hjem 中声明式配置皮肤

`services.pliers.settings.popup` 完整支持所有皮肤和配色字段（且带 `nixd` LSP 补全）：

```nix
services.pliers.settings.popup = {
  theme = "catppuccin-mocha";   # 也可填自定义皮肤名（如 "cyber"）或文件路径
  layout = "vertical";
  show_preedit = true;
  font = "Noto Sans CJK SC";
  font_size = 20.0;
  radius = 12.0;
  colors = {
    sel_bg = "#cba6f7";
    sel_fg = "#1e1e2e";
  };
};
```

### 5. 皮肤字段完整参考

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 文件名 | 皮肤名称 |
| `description` | 字符串 | — | 皮肤简介（显示在 `pliers skin list`） |
| `extends` | 字符串 | `"light"` | 继承的内置主题基准（7 套内置主题之一） |
| `layout` | `"horizontal"` \| `"vertical"` | `"horizontal"` | 横排或竖排候选框 |
| `show_preedit` | 布尔 | `false` | 是否在候选框顶部显示当前编码栏 |
| `font` | 字符串 | 自动查找 | 字体家族名（如 `"Noto Sans CJK SC"`）或 `.ttf`/`.otf`/`.ttc` 路径 |
| `font_size` | 浮点（10–48） | `19.0` | 候选词字号（逻辑像素） |
| `index_size` | 浮点（8–32） | `12.0` | 序号与页码字号 |
| `radius` | 浮点（0–32） | `12.0` | 候选框外圆角 |
| `item_radius` | 浮点（0–24） | `7.0` | 选中项高亮块圆角 |
| `border_width` | 浮点（0–8） | `1.0` | 描边宽度（`0.0` 为无边框） |
| `padding` | 浮点（0–32） | `6.0` | 外框内边距 |
| `item_padding` | 浮点（2–32） | `10.0` | 单个候选左右留白 |
| `gap` | 浮点（0–24） | `4.0` | 候选之间的间隔 |
| `colors.bg` | 颜色 | 按主题 | 框底色 |
| `colors.fg` | 颜色 | 按主题 | 普通候选文字色 |
| `colors.dim` | 颜色 | 按主题 | 序号与页码颜色 |
| `colors.sel_bg` | 颜色 | 按主题 | 选中项背景色 |
| `colors.sel_fg` | 颜色 | 按主题 | 选中项文字色 |
| `colors.sel_dim` | 颜色 | 按主题 | 选中项序号色 |
| `colors.border` | 颜色 | 按主题 | 外框描边色 |
| `colors.preedit` | 颜色 | 按主题 | 框内编码文字颜色 |

---

## 二、自定义输入法

自定义输入法存放在 `~/.config/pliers/schemes/<name>.toml`，支持三种引擎类型：

| `kind` | 适用场景 | 是否需要 `.db` 词库 |
| --- | --- | --- |
| `table` | 五笔、仓颉、郑码、注音、LaTeX 符号、Emoji/颜文字、团队术语速录 | 可选：内联 `[entries]` 或 `.txt` **免数据库**；大词表可配 `.db` |
| `double-pinyin` | 自定义双拼键位（如紫光、智能 ABC、搜狗魔改、个人键位） | 共用拼音词库 `pinyin.db` |
| `full-pinyin` | 带模糊音规则的自定义全拼或自定义词库全拼 | 共用拼音词库 `pinyin.db`（或自定义 `dict`） |

### 1. 实战 A：30 秒做一个「LaTeX / 符号」内联输入法（免数据库）

不需要任何外部词库文件，一个 TOML 文件就是一个完整输入法：

```bash
# 1. 生成码表类型模板
pliers scheme create latex --kind table

# 2. 编辑 ~/.config/pliers/schemes/latex.toml
pliers scheme edit latex
```

示例内容：

```toml
name = "latex"
label = "LaTeX 符号"
description = "常用数学符号、箭头与快捷短语"
kind = "table"

# 允许进组词缓冲的字符（可把 `\` 或 `;` 也加进来）
alphabet = "abcdefghijklmnopqrstuvwxyz"
# 输入前缀即可提示候选（打 al 就能看到 α）
prefix_match = true

# 直接内联词条：码 = [候选1, 候选2, ...]
[entries]
alpha = ["α"]
beta = ["β"]
gamma = ["γ"]
delta = ["δ", "Δ"]
lambda = ["λ", "Λ"]
pi = ["π", "Π"]
sum = ["∑"]
inf = ["∞"]
neq = ["≠"]
leq = ["≤"]
geq = ["≥"]
arrow = ["→", "←", "↔", "⇒", "⇐"]
check = ["✓", "✗"]
```

立刻校验并在命令行试打（不用先切输入法）：

```bash
pliers scheme validate latex
pliers lookup alpha -s latex
# ▌ 试打结果  LaTeX 符号 · ~/.config/pliers/schemes/latex.toml（独立码表）
#   a   160µs  [α] → ← ↔ ⇒
#   al   68µs  [α]
#   ...
#   空格上屏 α
```

满意后一键启用（同样支持 `--temp` 临时试用）：

```bash
pliers scheme use latex
```

### 2. 实战 B：用纯文本码表（`.txt`）或 SQLite 词库（`.db`）做五笔 / 仓颉 / 速录

#### 方式 1：小型/中型码表（几百到几万条）—— 直接挂纯文本 `.txt`

新建 `~/.config/pliers/schemes/my-shorthand.txt`（每行 `词<TAB>码[<TAB>权重]`，权重可省）：

```text
# 个人速录码表
你好	nh	500
谢谢	xx	400
请问	qw	300
NixOS	nix
```

新建 `~/.config/pliers/schemes/my-shorthand.toml`：

```toml
name = "my-shorthand"
label = "个人速录"
description = "纯文本码表，改完保存即热重载"
kind = "table"
# 相对路径相对于当前 .toml 所在目录，也支持 ~ 或绝对路径
dict = "my-shorthand.txt"
alphabet = "abcdefghijklmnopqrstuvwxyz"
prefix_match = true
# 可选：满码且唯一候选时自动上屏（比如四码定长五笔设 max_code_len = 4）
max_code_len = 3
auto_commit = true
```

校验、试打并启用：

```bash
pliers scheme validate my-shorthand
pliers lookup nix -s my-shorthand
pliers scheme use my-shorthand
```

> 纯文本码表文件同样在热监听列表里：以后往 `my-shorthand.txt` 里加完新词保存，1 秒内直接能打出来。

#### 方式 2：大型码表（如完整五笔 86 / 98 / 郑码 / 仓颉，数万至数十万条）—— 导入成 `.db`

大型码表建议先用 `pliers dict build wubi` 导成 SQLite 索引库（查询更快、占内存更少）：

```bash
# 导入成 ~/.local/share/pliers/wubi.db（scheme 名填 cangjie）
pliers dict build wubi 我的仓颉码表.txt --scheme cangjie
```

然后写 `~/.config/pliers/schemes/cangjie.toml`：

```toml
name = "cangjie"
label = "仓颉五代"
description = "仓颉码表（四码满码唯一自动上屏）"
kind = "table"
dict = "~/.local/share/pliers/wubi.db"
table_scheme = "cangjie"
alphabet = "abcdefghijklmnopqrstuvwxyz"
prefix_match = true
max_code_len = 5
auto_commit = true
```

启用：

```bash
pliers scheme validate cangjie
pliers scheme use cangjie
```

### 3. 实战 C：自定义一套双拼方案（如紫光双拼 / 魔改键位）

```bash
pliers scheme create ziguang --kind double-pinyin
pliers scheme edit ziguang
```

可以在 `natural` / `flypy` / `mspy` 上只改几个键，也可以 `layout = "none"` 从零定义完整键位：

```toml
name = "ziguang"
label = "紫光双拼"
description = "紫光双拼键位"
kind = "double-pinyin"

# 填 "none" 从零定义；填 "flypy" / "natural" / "mspy" 则只写要改的键
layout = "none"
sentence = true

[keys]
# 声母（只写 zh / ch / sh，其余声母都是它自己）
zh = "a"
ch = "u"
sh = "i"

# 韵母
ai = "p"
an = "r"
ang = "s"
ao = "q"
ei = "k"
en = "w"
eng = "t"
er = "j"
ia = "x"
ian = "f"
iang = "g"
iao = "b"
ie = "d"
in = "y"
ing = ";"
iong = "h"
iu = "j"
ong = "h"
ou = "z"
ua = "x"
uai = "y"
uan = "l"
uang = "g"
ue = "n"
ui = "n"
un = "m"
uo = "o"
van = "l"
ve = "n"
vn = "m"
```

写完用 `validate` 检查有没有漏韵母（如果漏了会直接告诉你缺哪些韵母）：

```bash
pliers scheme validate ziguang
pliers lookup nihq -s ziguang
pliers scheme use ziguang
```

### 4. 实战 D：自定义模糊音全拼

适合平翘舌（`zh=z`、`ch=c`、`sh=s`）、前后鼻音（`an=ang`、`en=eng`、`in=ing`）或边鼻音（`l=n`、`f=h`、`r=l`）互通。

**方式 1：做成独立方案**

```bash
pliers scheme create southern --kind full-pinyin
```

`~/.config/pliers/schemes/southern.toml`：

```toml
name = "southern"
label = "南方模糊音"
description = "平翘舌 + 前后鼻音互通"
kind = "full-pinyin"
sentence = true
fuzzy = ["zh=z", "ch=c", "sh=s", "an=ang", "en=eng", "in=ing"]
```

验证试打：

```bash
pliers lookup zongguo -s southern    # 打 zongguo 也能出「中国」
pliers scheme use southern
```

**方式 2：直接在主配置全拼上开模糊音**

```bash
pliers config set scheme.kind full-pinyin
pliers config set scheme.fuzzy zh=z,ch=c,sh=s,in=ing,en=eng
```

支持的全部模糊音规则（均为双向互通）：

* 声母：`zh=z`、`ch=c`、`sh=s`、`l=n`、`f=h`、`r=l`、`k=g`
* 韵母：`an=ang`、`en=eng`、`in=ing`、`ian=iang`、`uan=uang`

### 5. 自定义方案字段完整参考

| 字段 | 适用 `kind` | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 全部 | 文件名 | 方案标识 |
| `label` | 全部 | 同 `name` | 托盘菜单与状态输出中显示的名称 |
| `description` | 全部 | — | 简介（显示在 `pliers scheme list`） |
| `kind` | 全部 | `"table"` | `"table"` \| `"double-pinyin"` \| `"full-pinyin"` |
| `dict` | 全部 | 按类型默认 | 词库路径（`table` 既认 `.db` 也认纯文本 `.txt`/`.tsv`） |
| `table_scheme` | `table` | 同 `name` | SQLite 词库中 `word.scheme` 的值 |
| `alphabet` | `table` | `a-z` | 允许参与组词的字符集 |
| `prefix_match` | `table` | `true` | 是否启用前缀匹配 |
| `max_code_len` | `table` | 不限 | 最大码长（配合 `auto_commit`） |
| `auto_commit` | `table` | `false` | 满码且唯一候选时自动上屏 |
| `allow_english` | `table` | `false` | 是否允许穿插英文单词补全 |
| `entries` | `table` | `{}` | 内联词条映射：`码 = ["词1", "词2"]` |
| `layout` | `double-pinyin` | `"natural"` | 基准双拼预设（`natural` \| `flypy` \| `mspy` \| `none`） |
| `keys` | `double-pinyin` | `{}` | 声母/韵母键位映射表 |
| `sentence` | `full-pinyin` / `double-pinyin` | `true` | 是否开启整句候选 |
| `fuzzy` | `full-pinyin` | `[]` | 模糊音规则列表 |

---

## 三、热更新与排错

### 自动热监听范围

运行中的 `pliers` 每 0.7 秒检查一次以下文件的修改时间，任一保存即自动重读（写坏了会保留旧状态继续运行，不会弄挂正在打字的实例）：

1. `~/.config/pliers/config.toml`
2. 当前启用的自定义皮肤文件（`skins/<name>.toml`）
3. 当前启用的自定义方案文件（`schemes/<name>.toml`）
4. 若自定义方案引用了纯文本码表（`.txt`/`.tsv`），也会一并监听

### 常见问题

* **`pliers skin use` / `pliers scheme use` 提示配置文件只读？**
  你正在使用 Nix / Hjem 的声明式 symlink 配置。可以：
  * 临时体验加 `--temp`（如 `pliers skin use neon --temp`），仅改运行中实例内存；
  * 长期生效请写入 Nix 的 `services.pliers.settings` 后重新 switch。
* **自定义双拼报错「这套双拼键位缺韵母：…」？**
  说明 `layout = "none"` 时 `[keys]` 里漏配了某些韵母。把提示中列出的韵母补进 `[keys]`，再用 `pliers scheme validate <名字>` 复测。
* **自定义皮肤换了 `font` 没生效？**
  检查 `PLIERS_FONT` 环境变量是否被设置（环境变量优先级高于皮肤 `font`），或运行 `pliers doctor` 确认实际加载到的字体名称；字体文件路径可用 `~/` 或绝对路径，字体家族名需与 `fc-list` 里的家族名一致。
* **想快速切回默认方案或默认皮肤？**
  ```bash
  pliers scheme use full-pinyin    # 或 flypy / natural / mspy
  pliers skin use auto             # 跟随系统（默认浅色，系统深色自动切 dark）；也可指定 light / dark / nord / ...
  ```
