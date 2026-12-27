# pliers（钳子）

轻快、原生、开箱即用的 Wayland 中文输入法。

支持全拼、双拼、五笔及自定义方案，自带整句联想、中英混输、彩色 Emoji、内联计算器、符号面板与全屏终端管理面板。

![候选框预览：浅色/深色自动切换、彩绘 Emoji、内联计算器、中英混输、快捷符号与竖排布局](docs/assets/popup.png)

## 30 秒上手

```bash
# 1. 安装（任选一种）
nix profile install github:rendaoer/pliers-ime   # Nix / NixOS
# 或：cargo install pliers-ime                   # crates.io（需 libxkbcommon 开发包）

# 2. 交互式初始化配置与词库
pliers init

# 3. 检查环境并启动
pliers doctor
pliers
```

想在已运行 `pliers.service` 的环境下临时调试新版本，使用 `pliers -r` 即可自动接管并在退出后恢复原服务。

## 主要特性

* **灵活的输入方案**：内置全拼（支持模糊音、简拼、撇号隔音）、双拼（自然码 / 小鹤 / 微软）、五笔/码表，以及基于 TOML 的自定义输入法（支持内联/纯文本码表与满码自动上屏）。
* **准确选词与中英混输**：默认启用万象词库、中文维基百科、彩绘 Emoji 与技术英文词包；按读音隔离个人词频，避免多音字跨读音串频；中文模式下直接补全常见与开发英文词。
* **效率工具内置**：`[` / `]` 以词定字、`=` 内联计算器与中文金额大写、`/` 快捷特殊符号与表情面板、动态时间/日期/UUID/ISO、自定义短语热重载、离线简繁切换、可选中英自动空格。
* **清晰美观的原生候选框**：直接基于 Wayland `input_popup` + `cosmic-text` + `tiny-skia` 渲染，原生支持可变字体常规字重、彩色 Emoji 与多字体缺字过滤；默认跟随系统浅/深色切换，内置 7 套主题并支持自定义皮肤与字体切换。
* **统一交互管理面板与系统托盘**：`pliers config` / `dict` / `scheme` / `skin` / `user` 提供统一的全屏终端界面（支持实时搜索与热重载），桌面自动提供 `StatusNotifierItem` 托盘图标与右键菜单；`user.db` 默认 `0600` 权限，密码框与无痕窗口自动暂停学习。

## 界面预览

### 全屏终端管理面板（`pliers config` / `dict` / `skin` / `scheme` / `user`）

![全屏交互式配置管理面板](docs/assets/tui.png)

### 7 套内置候选框主题

<details>
<summary>展开查看全部 7 套内置主题对比（light / catppuccin-latte / dark / catppuccin-mocha / nord / tokyo-night / gruvbox-dark）</summary>

![7 套内置主题预览](docs/assets/themes.png)

</details>

## 文档导航

### 使用文档

| 文档 | 说明 |
| --- | --- |
| [安装与部署](docs/install.md) | Nix、crates.io、源码构建、Shell 补全与常见问题 |
| [NixOS / Home Manager / Hjem](docs/nix.md) | 声明式部署、模块选项与 systemd 用户服务配置 |
| [日常使用指南](docs/usage.md) | 按键速查、效率工具、中英混输、托盘菜单与 `Del` 行为 |
| [配置与命令参考](docs/config.md) | 常用命令总览、`config.toml` 配置速查与环境变量 |
| [词库与个人数据](docs/dictionary.md) | `pliers dict` 词包管理、自定义词表/五笔构建与 `pliers user` |
| [自定义外观与输入法](docs/customize.md) | 切换中文字体、编写自定义皮肤与自定义码表/双拼/模糊音 |

### 开发文档

| 文档 | 说明 |
| --- | --- |
| [开发与架构说明](docs/development.md) | Workspace 架构、排序原理、Wayland 协议要点、本地调试与测试 |
| [Noctalia 文字插件（可选）](contrib/noctalia/README.md) | 在 Noctalia 状态栏以纯文字显示中/英状态 |

## 许可

* **代码**：[MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)
* **预构建词库资产**：随各上游语料各自授权（万象 CC-BY-4.0、白霜/雾凇 GPL-3.0、zhwiki CC-BY-SA、英文词表 CC-BY-SA-4.0），详见 [docs/dictionary.md](docs/dictionary.md#许可) 与 [data/README.md](crates/pliers-engine/data/README.md)。

> crates.io 上 `pliers` 已被占用，因此发布包名为 `pliers-ime`，安装后的命令仍为 `pliers`。
