# 自定义外观、字体与输入法

[← 返回首页](../README.md) · 相关：[配置参考](config.md) · [词库管理](dictionary.md) · [NixOS 部署](nix.md)

pliers 将**候选框皮肤**与**自定义输入法**都设计为独立的 TOML 文件：无需改代码或重新编译，修改保存后通过 `inotify` **即时自动热重载**。

* 皮肤目录：`~/.config/pliers/skins/`（`pliers path skins`）
* 方案目录：`~/.config/pliers/schemes/`（`pliers path schemes`）

---

## 一、切换字体与自定义皮肤

### 1. 切换候选框中文字体

默认自动选用系统最佳的简体中文无衬线字体（遵循系统 fontconfig 与内置优先级，对 Noto Sans CJK 等可变字体自动渲染为常规字重 `400 Regular`，避免细体或误落日文等宽）。

随时切换为系统中的其他中文字体（如宋体、楷体、霞鹜文楷等）：

* **交互式挑选**：运行 `pliers config`，选中「候选框字体」按 `Enter` 即可浏览本机所有已安装中文字体并切换（按 `Space` 可快速轮换；也支持手输 `.ttf` / `.otf` / `.ttc` 文件路径）。
* **托盘右键菜单**：直接在「候选字体」子菜单中点选。
* **命令行切换**：
  ```bash
  pliers config set popup.font "Noto Serif CJK SC"   # 切换为思源宋体（加 --temp 仅改内存）
  pliers config set popup.font auto                  # 恢复自动默认字体
  ```

### 2. 创建与编辑自定义皮肤

皮肤按「内置主题（7 套）→ 自定义皮肤文件 → `config.toml` 的 `[popup]` 内联覆盖」顺序叠加生效。

![7 套内置主题预览](assets/themes.png)

```bash
pliers skin                                      # 打开交互式皮肤浏览与切换面板
pliers skin create neon --from nord --layout vertical
pliers skin edit neon                            # 保存后自动热更新
pliers skin use neon --temp                      # 仅在内存中临时预览
pliers skin use neon                             # 正式启用
pliers skin show neon                            # 查看解析后的最终字号与颜色
```

### 3. 完整自定义皮肤示例

`~/.config/pliers/skins/cyber.toml`：

```toml
name = "cyber"
description = "竖排赛博霓虹风格"
extends = "tokyo-night"      # 继承一套内置主题，下面只写要覆盖的项

layout = "vertical"          # horizontal（横排）| vertical（竖排）
show_preedit = true          # 在候选框顶部显示输入编码（竖排推荐开启）

# font = "LXGW WenKai"       # 可选：字体家族名或字体文件路径（支持 ~）
font_size = 20.0
index_size = 12.0
radius = 12.0
item_radius = 8.0
border_width = 1.5           # 0.0 为无边框
padding = 10.0
item_padding = 10.0
gap = 6.0

# 配色支持 #RGB / #RGBA / #RRGGBB / #RRGGBBAA
[colors]
bg = "#10121cf0"             # 候选框背景
fg = "#e0f7ff"               # 普通候选字
dim = "#6c7a96"              # 序号与页码
sel_bg = "#00e5ff"           # 选中高亮胶囊背景
sel_fg = "#0b0d14"           # 选中文字
sel_dim = "#104c5c"          # 选中序号
border = "#00e5ffcc"         # 边框色
preedit = "#ff2a85"          # 框内编码文字色
```

如果只想微调某几项（例如开启竖排、改字号或换个高亮色），也可以直接写在 `~/.config/pliers/config.toml` 的 `[popup]` 与 `[popup.colors]` 中，无需新建皮肤文件。

---

## 二、自定义输入法（`pliers scheme`）

在 `~/.config/pliers/schemes/<name>.toml` 中可定义三种输入法引擎：

| `kind` | 适用场景 | 词库方式 |
| --- | --- | --- |
| `table` | 五笔、仓颉、郑码、LaTeX 符号、团队术语速录 | 内联 `[entries]` 或 `.txt` **免数据库**；大词表可配 `.db` |
| `double-pinyin` | 紫光、智能 ABC 或个人魔改双拼键位 | 共用拼音词库 |
| `full-pinyin` | 带模糊音规则的自定义全拼 | 共用拼音词库 |

### 1. 内联符号 / 短语输入法（免数据库）

```bash
pliers scheme create latex --kind table
pliers scheme edit latex
```

示例 `~/.config/pliers/schemes/latex.toml`：

```toml
name = "latex"
label = "LaTeX 符号"
description = "数学符号与箭头速录"
kind = "table"
alphabet = "abcdefghijklmnopqrstuvwxyz"
prefix_match = true

[entries]
alpha = ["α"]
beta = ["β"]
delta = ["δ", "Δ"]
lambda = ["λ", "Λ"]
sum = ["∑"]
inf = ["∞"]
arrow = ["→", "←", "↔", "⇒", "⇐"]
```

校验、试打并启用：

```bash
pliers scheme validate latex
pliers lookup alpha -s latex
pliers scheme use latex
```

### 2. 纯文本 `.txt` 或 SQLite `.db` 码表（五笔 / 仓颉 / 速录）

* **中小型码表（几百到几万条）**：直接挂纯文本文件（每行 `词<TAB>码[<TAB>权重]`），修改 `.txt` 保存即热重载：
  ```toml
  name = "my-shorthand"
  label = "个人速录"
  kind = "table"
  dict = "my-shorthand.txt"   # 相对路径相对于当前 .toml 所在目录
  max_code_len = 3
  auto_commit = true          # 满码且唯一候选时自动上屏
  ```
* **大型码表（完整五笔 / 郑码 / 仓颉）**：先用 `pliers dict build wubi <码表.txt> --scheme cangjie` 构建成 `wubi.db`，再在方案中设置 `dict = "~/.local/share/pliers/wubi.db"` 与 `table_scheme = "cangjie"`。

### 3. 自定义双拼键位

```bash
pliers scheme create ziguang --kind double-pinyin
pliers scheme edit ziguang
```

可在内置预设（`natural` / `flypy` / `mspy`）上覆盖少量键位，或设 `layout = "none"` 从零定义完整 `[keys]`（声母只需写 `zh` / `ch` / `sh`，其余为韵母）。运行 `pliers scheme validate <方案名>` 会自动检查是否遗漏任何韵母。

### 4. 自定义模糊音全拼

在方案文件（或主配置 `[scheme]`）中设置 `fuzzy`（双向互通）：

```toml
name = "southern"
label = "南方模糊音"
kind = "full-pinyin"
sentence = true
fuzzy = ["zh=z", "ch=c", "sh=s", "an=ang", "en=eng", "in=ing"]
```

支持的规则：声母 `zh=z`、`ch=c`、`sh=s`、`l=n`、`f=h`、`r=l`、`k=g`；韵母 `an=ang`、`en=eng`、`in=ing`、`ian=iang`、`uan=uang`。

---

## 三、自定义方案字段速查

| 字段 | 适用 `kind` | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` / `label` / `description` | 全部 | 文件名 / 同 `name` / — | 标识名、展示名与简介 |
| `kind` | 全部 | `"table"` | `"table"` \| `"double-pinyin"` \| `"full-pinyin"` |
| `dict` | 全部 | 按类型默认 | 词库路径（`table` 支持 `.db` 与 `.txt`/`.tsv`） |
| `table_scheme` | `table` | 同 `name` | SQLite 码表库中的 `word.scheme` 值 |
| `alphabet` | `table` | `a-z` | 允许进入组词缓冲的字符集合 |
| `prefix_match` | `table` | `true` | 是否开启前缀匹配 |
| `max_code_len` / `auto_commit` | `table` | 不限 / `false` | 满码且唯一候选时自动上屏 |
| `allow_english` | `table` | `false` | 是否允许穿插英文补全 |
| `entries` | `table` | `{}` | 内联词条表：`码 = ["词1", "词2"]` |
| `layout` / `keys` | `double-pinyin` | `"natural"` / `{}` | 基准双拼预设与键位映射 |
| `sentence` | 全拼 / 双拼 | `true` | 是否开启整句候选 |
| `fuzzy` | `full-pinyin` | `[]` | 模糊音规则列表 |

## 四、常见问题

* **修改皮肤或方案时提示 `config.toml` 只读**：Nix / Hjem 声明式管理时可加 `--temp` 立即在内存中预览，满意后把对应配置写进 Nix 的 `services.pliers.settings` 再 switch。
* **换了 `font` 没变化**：检查是否设置了优先级更高的 `PLIERS_FONT` 环境变量，并运行 `pliers doctor` 确认当前实际加载到的字体名称。
* **一键恢复默认**：`pliers scheme use full-pinyin`（或 `flypy`）、`pliers skin use auto`、`pliers config set popup.font auto`。
