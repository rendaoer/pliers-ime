# 安装与部署

[← 返回首页](../README.md) · 相关：[NixOS / Home Manager / Hjem](nix.md) · [日常使用](usage.md) · [词库管理](dictionary.md)

## 前置要求

* **Wayland 合成器**：需支持 `zwp_input_method_v2` 和 `zwp_virtual_keyboard_v1`（如 niri、Sway、Hyprland、River 等）。
* **中文字体**：系统需安装任意矢量中文字体（推荐 `noto-fonts-cjk-sans`、思源黑体、霞鹜文楷等；安装 `noto-fonts-color-emoji` 后支持全彩 Emoji）。

## 安装方式

### 1. Nix / NixOS（推荐）

```bash
# 直接运行
nix run github:rendaoer/pliers-ime

# 安装到用户环境（包含 pliers 与 pliers-dict）
nix profile install github:rendaoer/pliers-ime
```

如果使用 NixOS、Home Manager 或 Hjem 声明式管理配置与自启动服务，请直接查看 **[docs/nix.md](nix.md)**。

### 2. crates.io

需要先安装 `libxkbcommon` 开发包和 `pkg-config`：

* **Debian / Ubuntu**：`sudo apt install libxkbcommon-dev pkg-config`
* **Arch Linux**：`sudo pacman -S libxkbcommon pkgconf`
* **Fedora**：`sudo dnf install libxkbcommon-devel pkgconf-pkg-config`

然后安装：

```bash
cargo install pliers-ime
```

### 3. 从源码构建

```bash
git clone https://github.com/rendaoer/pliers-ime.git
cd pliers-ime
cargo build --release
./target/release/pliers init
./target/release/pliers
```

> NixOS 上请通过 Nix 包或 `nix develop` 运行，直接将 `target/release/pliers` 放入 `PATH` 会缺少 `libxkbcommon` 动态库路径。

## 初始化配置与词库

安装程序后，运行一次初始化向导即可完成方案选择、配置写入与词库下载：

```bash
pliers init        # 交互式向导（脚本/自动化可加 -y 直接安装默认组合）
pliers doctor      # 检查配置、词库、字体与 Wayland 环境
pliers             # 启动输入法
```

平时随时运行 `pliers dict` 可管理词包，运行 `pliers config` 可调整配置。

## Shell 自动补全（可选）

支持 `bash`、`zsh`、`fish` 与 `nu`（Nushell）：

```bash
pliers completions bash > ~/.local/share/bash-completion/completions/pliers
pliers completions zsh  > ~/.zfunc/_pliers
pliers completions fish > ~/.config/fish/completions/pliers.fish
pliers completions nu   > ~/.config/nushell/pliers-completions.nu
```

## 常见排查

装好后无法输入或候选框异常，优先运行 `pliers doctor`，它会逐项检查并给出修复提示：

* **提示缺少词库**：运行 `pliers init` 或 `pliers dict` 安装中文词包；直连 GitHub 较慢时，下载器会自动回退内置镜像，也可指定 `pliers dict install cn-wanxiang --mirror ghproxy`。
* **部分应用里打不出中文**：应用需要支持 Wayland `text-input-v3`（Firefox、GTK、Qt、Alacritty、Foot 等均支持；Chromium / Electron 需开启 Wayland IME 启动参数）。
* **候选框无文字或字体不理想**：确认已安装中文字体，再运行 `pliers config` 选择「候选框字体」即可浏览并切换系统中的所有中文字体，或临时指定 `pliers --font /path/to/font.ttc`。
