# Nix / NixOS / Home Manager / Hjem 部署指南

[← 返回首页](../README.md) · 相关：[安装与部署](install.md) · [配置参考](config.md)

仓库内置 `flake.nix`，同时提供 **Home Manager**（`homeManagerModules.default`）、**Hjem**（`hjemModules.default`）与 **overlay**（`overlays.default`），可直接声明式安装、配置并托管 `systemd --user` 自启动服务。

## 1. 引入 Flake 输入

在你的 `flake.nix` 中添加：

```nix
inputs = {
  pliers = {
    url = "github:rendaoer/pliers-ime";
    inputs.nixpkgs.follows = "nixpkgs";
  };
};
```

> 本地尚未推送的仓库可使用 `git+file:///home/你的用户名/Projects/pliers-ime`（不要用 `path:`，避免把 `target/` 拷进 Nix store）。

## 2. 使用 Home Manager 模块

```nix
{ inputs, ... }:
{
  imports = [ inputs.pliers.homeManagerModules.default ];

  services.pliers = {
    enable = true;
    settings = {
      scheme = {
        kind = "double-pinyin";
        layout = "flypy";
      };
      dict.max_candidates = 7;
      engine.toggle_keys = [ "ctrl+space" ];
      popup = {
        theme = "auto";
        # font = "Noto Sans CJK SC";
      };
    };
  };
}
```

## 3. 使用 Hjem 模块

```nix
{ inputs, ... }:
{
  hjem.extraModules = [ inputs.pliers.hjemModules.default ];

  hjem.users.你的用户名.services.pliers = {
    enable = true;
    settings = {
      scheme = {
        kind = "double-pinyin";
        layout = "flypy";
      };
      dict.max_candidates = 7;
      engine.toggle_keys = [ "ctrl+space" ];
      popup.theme = "auto";
    };
  };
}
```

## 4. 模块选项一览

Home Manager 与 Hjem 模块提供一致的配置接口（所有 `settings` 字段均自带类型定义与 `nixd` LSP 补全）：

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `services.pliers.enable` | `false` | 安装程序、生成配置并启用用户服务 |
| `services.pliers.package` | flake 默认包 | 覆盖使用的 `pliers` 包 |
| `services.pliers.autoStart` | `true` | 启用 `systemd --user` 自启动；关闭后由合成器自行拉起 |
| `services.pliers.tray` | `true` | 注册系统托盘图标；关闭时自动设 `PLIERS_NO_TRAY=1` |
| `services.pliers.waylandDisplay` | `null` | 手动固定 `WAYLAND_DISPLAY`（仅在合成器未导入环境时需要） |
| `services.pliers.environment` | `{}` | 附加环境变量（例如 `PLIERS_FONT`） |
| `services.pliers.settings` | `{}` | 生成 `~/.config/pliers/config.toml` 的声明式配置；留空则不管理配置文件 |
| `services.pliers.overwriteConfig` | `true` | **仅 Home Manager**：`false` 时仅在配置文件不存在时初始化，保留运行时改动 |
| `services.pliers.systemdTarget` | `"graphical-session.target"` | 服务挂载的 systemd user target |

## 5. 首次安装词库与只读配置行为

词库体积较大且需要运行时读取，不包含在 Nix store 中。切换配置后执行一次即可：

```bash
pliers init       # 交互选择词包（或 pliers init -y 直接装默认组合）
systemctl --user status pliers
```

当 `~/.config/pliers/config.toml` 为 Nix / Hjem 生成的**只读符号链接**时：

* 在托盘菜单、`pliers config` 或 `pliers skin` 中修改选项会**自动改为修改运行中实例的内存**并立即生效，不会报错（重启后恢复为 Nix 声明的配置）。
* 在 `pliers dict` 中安装或停用词包后，若需持久化启用列表，按终端提示把 `dict.packs` 同步写进 Nix 的 `settings` 即可。

## 6. 常见问题

### 服务起不来或连不上 Wayland

1. 查看服务日志：`journalctl --user -u pliers -b`
2. 若日志提示找不到 Wayland 显示服务，在合成器启动脚本中加上 `systemctl --user import-environment WAYLAND_DISPLAY`，或在 Nix 中显式设置 `services.pliers.waylandDisplay = "wayland-1";`。
3. 首次装完词库后，如果服务此前因缺词库进入 failed 状态，执行：
   ```bash
   systemctl --user reset-failed pliers
   systemctl --user start pliers
   ```

### 本地开发时与 `pliers.service` 冲突

同一 Wayland seat 只能运行一个输入法。开发调试无需手动停掉线上服务，直接加 `-r` / `--replace`：

```bash
nix develop --command cargo run -- -r
```

`pliers -r` 会自动暂停 `pliers.service` 并接管输入法；按 `Ctrl+C` 退出后会自动恢复原服务（加 `--no-restore` 可跳过自动恢复）。

## 7. Overlay（可选）

如果只想把 `pliers` 加入 `pkgs` 而不启用服务模块：

```nix
nixpkgs.overlays = [ inputs.pliers.overlays.default ];
# 随后即可使用 pkgs.pliers
```
