# 安装与部署

[← README](../README.md) · 相关：[词库](dictionary.md) · [Nix](nix.md) · [配置](config.md)

## Nix / NixOS

```bash
nix run github:rendaoer/pliers-ime              # 直接跑
nix profile install github:rendaoer/pliers-ime  # 装进 profile
```

Home Manager 里：

```nix
imports = [ inputs.pliers.homeManagerModules.default ];
services.pliers.enable = true;
```

细节（NixOS `/etc/nixos` 的改法、service、词库）见 [Nix 文档](nix.md)。
Nix 只装程序；Home Manager 模块才会写配置。**词库要单独装一次**（见下）。

## 源码 / crates.io

需要 **libxkbcommon** 的开发包和 `pkg-config`（Debian/Ubuntu：`libxkbcommon-dev`；
Arch：`libxkbcommon`；Fedora：`libxkbcommon-devel`）。少了它链接会报
`unable to find library -lxkbcommon`。

```bash
cargo run -- init        # 写配置 + 下载词库（交互向导；脚本用 init --yes）
cargo run                # 跑起来（支持 --debug / --no-tray）
```

装完自检：

```bash
pliers doctor            # 字体、词库、Wayland、合成器协议、下载工具，一项一项告诉你缺什么
```

（还在仓库里直接 `cargo run` 的话，把 `pliers` 换成 `cargo run --`，比如 `cargo run -- doctor`。）

已发布到 crates.io（版本可能比仓库旧）：

```bash
cargo install pliers-ime     # 命令叫 pliers；一样需要 libxkbcommon
pliers init
pliers
```

生成 Shell 补全（支持 bash / zsh / fish / Nushell）：

```bash
pliers completions fish > ~/.config/fish/completions/pliers.fish
pliers completions nu   > ~/.config/nushell/pliers-completions.nu
```

从仓库构建发布版：

```bash
cargo build --release
./target/release/pliers --init
./target/release/pliers
```

> NixOS 上别把 `target/release/pliers` 直接放进 PATH：cargo 编出来的二进制没有 rpath，
> 会报 `libxkbcommon.so.0: cannot open shared object file`。用 Nix 包或 `nix develop`。

## 词库

`--init` 会装拼音词库和英文词表；也可以只装词库：

```bash
pliers fetch all         # 拼音 + 英文
pliers fetch pinyin      # 只装拼音
pliers update            # 哪个旧就更新哪个（已经一样就跳过）
```

词库默认用[白霜拼音 rime-frost](https://github.com/gaboolic/rime-frost)（约 100 万条，
自带字频词频；装好后约 86 MB，Release 上的压缩资产 27 MB）。不想下载现成的、想自己从
语料构建：`cargo install pliers-dict` 之后 `pliers build pinyin`；换源或离线装：
`PLIERS_PINYIN_URL=... pliers fetch pinyin --url file:///...`；直连 GitHub 太慢就加镜像：
`pliers fetch pinyin --mirror ghproxy`（自动在官方地址和内置镜像之间重试，断点续传，
下完用 Release 上的 `.sha256` 校验）。词库资产按 GPL-3.0 分发（语料是 GPL-3.0 的），
代码本身不受影响。

## 跑起来与排错

把焦点放进输入框，敲 `n i h a o` 再按空格。合成器要支持 `zwp_input_method_v2` 和
虚拟键盘（`pliers doctor` 会检查）；应用那边要自己实现 text-input 协议：
Firefox / GTK / Qt 应用都行，alacritty 0.17（基于 winit）实测也可以。

**装好了却打不出字？** 先跑 `pliers doctor`。两种最常见的情况它都会直接指出来：

* **没有词库** —— `pliers --init` 没跑成功（下载断了）。重跑同一条命令会接着下；
* **候选框弹出来但里面没字** —— 系统里没有中文字体，或者字体在 NixOS 的 `/nix/store`
  这种非常规目录。候选框现在会读 fontconfig 的配置去找字体，找不到时用
  `PLIERS_FONT=/path/to/font.ttc pliers` 手动指定。

