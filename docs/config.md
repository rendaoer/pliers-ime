# 配置与命令参考

[← 返回首页](../README.md) · 相关：[日常使用](usage.md) · [自定义外观与输入法](customize.md) · [词库管理](dictionary.md)

## 修改配置的三种方式

1. **终端面板（推荐）**。运行 `pliers config`，或从托盘右键菜单打开管理面板。首页只列出 8 项常用设置，按 `←` / `→` 切换到输入、按键、中英文、候选框、外观、词库或高级。词库路径、重载配置和刷新状态都在「高级」里。
2. **托盘右键快捷菜单**：极简平铺菜单提供一键切中英、高频即时开关（中文标点 / 繁体输出 / 隐私模式）以及直达管理面板入口。
3. **直接编辑配置文件**：`~/.config/pliers/config.toml`（可运行 `pliers config edit` 用 `$EDITOR` 打开，或 `pliers config init` 生成带注释的完整模板）。

用 `↑` / `↓` 选中设置，按 `Enter` 编辑，按 `Space` 直接切换开关或轮换选项。按 `/` 可以跨分类搜索名称、说明或配置键，按 `Enter` 确认搜索，再按 `Enter` 编辑。按 `Esc` 清空搜索并返回原来的位置。

用 `Tab` / `Shift+Tab` 或数字键 `1–5` 在配置、词库、皮肤、方案和数据管理页之间切换。返回配置页时会保留本次会话的浏览位置。

![pliers config 交互式配置管理面板](assets/tui.png)

运行中的输入法通过内核 `inotify` 监听配置文件、皮肤、自定义方案与短语文件，**保存即自动热重载，无需重启**；如果某次改坏了配置，会自动保留旧状态继续运行并在日志中提示原因。

> 如果 `config.toml` 是只读文件（例如 Nix / Hjem 生成的符号链接），在 `pliers config`、托盘菜单或 `pliers config set` 里修改配置时会自动改为修改运行中实例的内存（即时生效，重启恢复）。

## 常用命令行速查

终端无参运行 `config` / `dict` / `scheme` / `skin` / `user` 时进入统一的全屏交互管理界面；管道或脚本中自动输出纯文本列表，大部分查询命令支持 `--json`。

| 命令 | 说明 |
| --- | --- |
| `pliers` / `pliers run` | 启动 Wayland 输入法（`-r` 可接管正在运行的 `pliers.service`，退出后自动恢复） |
| `pliers init [-y]` | 交互式初始化配置与词库（`-y` 非交互安装默认组合） |
| `pliers doctor [--json]` | 环境自检：配置、词库、字体、Wayland 与合成器协议 |
| `pliers status [--json]` | 查看运行中实例与各词库状态 |
| `pliers config` | 打开交互式配置管理面板 |
| `pliers config set <项> [值] [-t]` | 修改配置项并热重载（缺值弹选择器，`-t`/`--temp` 仅改内存不落盘） |
| `pliers config get / list / show / edit / init / path` | 查询单项、列出全部、查看原文、编辑器打开、生成模板、打印路径 |
| `pliers dict` | 打开词包交互管理面板（支持 `list` / `install` / `update` / `enable` / `disable` / `remove` / `import` / `build`） |
| `pliers scheme` | 交互式管理与切换输入方案（支持 `list` / `use` / `create` / `edit` / `validate`） |
| `pliers skin` | 交互式管理与切换候选框皮肤（支持 `list` / `use` / `create` / `edit` / `show`） |
| `pliers user` | 交互式管理个人学习数据 `user.db`（支持 `stats` / `prune` / `clear` / `export` / `import [--replace]`） |
| `pliers mode [chinese\|english\|toggle] [-q]` | 查询或切换中英文模式（适合状态栏脚本或合成器快捷键） |
| `pliers lookup <按键> [-s 方案] [-l 键位] [--explain] [--json]` | 逐键查看候选与耗时。加 `--explain` 可查看当前页的编码、分词和评分，试打使用含已提交 WAL 记录的临时快照 |
| `pliers guide [keys\|symbols\|tools\|modes]` | 打印快捷键、符号/Emoji 触发词与工具速查手册 |
| `pliers reload` | 通知运行中的实例立即重新加载配置文件 |
| `pliers path [config\|pinyin\|wubi\|english\|user\|skins\|schemes\|socket]` | 打印各类文件与目录路径 |
| `pliers completions <bash\|zsh\|fish\|nu>` | 生成 Shell 自动补全脚本 |

## `config.toml` 配置项速查

完整带注释模板见仓库 [config.example.toml](../crates/pliers-engine/config.example.toml)（运行 `pliers config init` 即可生成到本地）。下面列出所有常用分段与默认值：

### `[scheme]` 输入方案

```toml
[scheme]
kind = "full-pinyin"       # full-pinyin（全拼）| double-pinyin（双拼）| wubi（五笔/码表）| custom（自定义）
layout = "natural"         # 双拼预设：natural（自然码）| flypy（小鹤）| mspy（微软）| none（完全自定义）
sentence = true            # 是否开启整句拼词候选（全拼 / 双拼）
fuzzy = []                 # 全拼/双拼模糊音，如 ["zh=z", "ch=c", "sh=s", "in=ing", "en=eng"]
typo_correct = true        # 全拼/双拼常见误拼与相邻键颠倒自动纠错（如 nihoa→nihao、小鹤 ubng→bung）
# name = "wubi"            # kind = "wubi" 时为码表名；kind = "custom" 时为自定义方案名或路径

# 可选：在双拼预设上微调键位（layout = "none" 时为完整键位表）
# [scheme.keys]
# ao = "c"
# zh = "v"
```

* 双拼同时兼容零声母全拼与各方案自带规则（例如小鹤下 `安` 打 `aj` 或 `an` 均可）。
* 更多自定义码表、自定义双拼和模糊音用法见 **[docs/customize.md](customize.md)**。

### `[dict]` 词库与候选

```toml
[dict]
max_candidates = 7                             # 每页候选数量（1–9，默认 7）
pool_size = 90                                 # 候选池深度（决定最多可翻页数，需 >= max_candidates）
# packs = ["cn-wanxiang", "cn-zhwiki", "cn-emoji"]  # 启用的中文词包列表（留空自动加载全部已安装词包）
# path = "~/.local/share/pliers/pinyin.db"     # 单文件整库路径（可选）
# wubi_path = "~/.local/share/pliers/wubi.db"  # 五笔/码表 SQLite 路径
# user_path = "~/.local/share/pliers/user.db"  # 个人学习数据路径（独立文件，换词库不丢失）
```

### `[engine]` 按键与输入习惯

```toml
[engine]
toggle_keys = ["ctrl+space"]   # 中英切换键：ctrl+space / shift / lshift / rshift；[] 表示禁用
shift_tap_ms = 300             # 轻按 Shift 切中英的最大按住时长（毫秒，0=不限时，防犹豫误切）
auto_english_purpose = true    # 地址栏（URL）/ 邮箱 / 数字 / 终端等标准输入框自动临时英文，离开恢复
page_keys = ["arrows", "page"] # 整页翻页键：arrows(↑↓) / page(PgUp/Dn) / tab / bracket([]) / minus_equal(-=) / comma_period(,.)
left_right = "cursor"          # 组词中 ←/→ 行为：cursor（编码光标编辑，默认）| candidate（左右逐个选词）
start_mode = "chinese"         # 启动模式：chinese | english
indicator = true               # 切换中英文时在光标处短暂弹出「中」/「英」提示
chinese_punctuation = true     # 中文模式下将半角标点转为全角（引号成对开闭，数字后 . : 保持半角）
bracket_pick = true            # 以词定字：[ 取首字、] 取尾字（未启用 bracket 翻页时生效）
quick_pick = false             # 组词中按 ; 快选第 2 候选、' 快选第 3 候选（小鹤/自然码双拼强烈推荐）
aux_code = false               # 启用反引号 ` 引导的辅助码筛字（如 ni`r → 你、ni`d → 泥）
# aux_table = "~/.config/pliers/aux.txt"  # 可选外部辅助码表路径（留空叠加内置常用小鹤形码表）
calculator = true              # = 前缀内联快捷计算器与中文金额大写
quick_symbol = true            # / 前缀快捷特殊符号与表情面板
traditional = false            # 离线繁体中文输出（学习词频仍按简体共享）
auto_space = false             # 中英文边界自动加空格（盘古之白，默认关）
predict = false                # 上屏后联想下一个词（默认关）
capital_english = false        # 未组词时敲首字母大写直接进入英文补全（默认关）
learn = true                   # 记录学习词频到 user.db（设 false 即全局隐私只读模式）
# snippets = "~/.config/pliers/snippets.toml"  # 自定义短语文件路径
```

### `[english]` 英文候选

```toml
[english]
enabled = true                                 # 中文模式下是否补全英文单词
limit = 5                                      # 每次最多展示几个英文候选
# packs = ["en-os", "en-dev", "en-ai", "en-acronyms"]
# path = "~/.local/share/pliers/english.db"    # 通用英文主词表
# extra = "~/.config/pliers/my-words.txt"      # 个人补充英文词（一行一个，优先级最高）
```

### `[popup]` 候选框外观与字体

```toml
[popup]
theme = "auto"                 # auto（跟随系统浅/深色）| light | dark | catppuccin-latte | catppuccin-mocha | nord | tokyo-night | gruvbox-dark | 自定义皮肤名
# theme_light = "catppuccin-latte"  # theme = "auto" 时浅色系统对应的主题/皮肤名（留空默认 light）
# theme_dark = "catppuccin-mocha"   # theme = "auto" 时深色系统对应的主题/皮肤名（留空默认 dark）
layout = "horizontal"          # horizontal（横排）| vertical（竖排）
show_preedit = false           # 是否在候选框顶部显示编码栏（竖排推荐开启；双拼自动两键音节分组）
preedit_pinyin = false         # 开启编码栏时，双拼模式是否在编码旁附带解码后的全拼提示
shadow = false                 # 是否绘制候选框柔和底部外投影（默认关，保持紧凑贴边）
# font = "Noto Sans CJK SC"    # 字体家族名或字体文件路径；留空或 "auto" 自动选用系统最佳简体无衬线字体
font_size = 19.0               # 候选词字号（逻辑像素 10–48）
# radius = 12.0                # 外框圆角
# item_radius = 7.0            # 选中胶囊圆角
# border_width = 1.0           # 边框宽度（0 为无边框）

# 可选：直接覆盖部分颜色（支持 #RGB / #RGBA / #RRGGBB / #RRGGBBAA）
# [popup.colors]
# sel_bg = "#cba6f7"
# sel_fg = "#1e1e2e"
```

### `[snippets]` 内联自定义短语

可直接写在 `config.toml` 中，也可单独维护在 `~/.config/pliers/snippets.toml`（内联优先，均支持热重载与 `{date}`/`{time}`/`{uuid}` 等动态模板）：

```toml
[snippets]
mail = "alice@example.com"
todo = "TODO({date}): "
```

## 常用环境变量

| 环境变量 | 等价参数 | 说明 |
| --- | --- | --- |
| `PLIERS_CONFIG` | `-c` / `--config` | 指定配置文件路径 |
| `PLIERS_SOCKET` | `--socket` | 指定控制 Unix socket 路径（默认 `$XDG_RUNTIME_DIR/pliers.sock`） |
| `PLIERS_FONT` | `--font` | 强制指定候选框字体家族名或字体文件路径 |
| `PLIERS_SCALE` | `--scale` | 强制指定候选框 HiDPI 缩放倍数（1–4） |
| `PLIERS_NO_TRAY` | `--no-tray` | 设为 `1` 时不注册系统托盘图标 |
| `PLIERS_TERMINAL` | — | 覆盖托盘「打开管理面板…」唤起的终端模拟器程序 |
| `PLIERS_DEBUG` | `-d` / `--debug` | 设为 `1` 时输出按键判定日志到 stderr。已识别的敏感框和无焦点期间会隐藏按键与输入内容 |
| `PLIERS_MIRROR` | `--mirror` | 词库下载镜像（`official` / `ghproxy` / `gh-proxy` / 自定义前缀） |
| `PLIERS_PINYIN` / `PLIERS_WUBI` / `PLIERS_ENGLISH` / `PLIERS_USER_DB` | — | 分别覆盖拼音词库、码表库、英文主词表或用户数据文件路径 |
