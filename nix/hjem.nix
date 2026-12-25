# pliers 的 Hjem 模块。
#
#   hjem = {
#     extraModules = [ inputs.pliers.hjemModules.default ];   # 全局所有用户
#     users.dao = {
#       services.pliers.enable = true;
#     };
#   };
#
# 或者只给单个用户：
#   hjem.users.dao.imports = [ inputs.pliers.hjemModules.default ];
#
# 与 Home Manager 模块（nix/home-manager.nix）基本同样的 options 接口，
# 只是 config 侧用 Hjem 的原语（packages / xdg.config.files / systemd.*）实现。
# 差异：配置文件在这里是只读 symlink（声明式），托盘改动不落盘，所以没有
# Home Manager 那个 `overwriteConfig` 选项。
# 词库不在 Nix store 里（太大，而且输入法要往里写 WAL），第一次装完手动跑一次
# `pliers init`（或 `pliers --init` / `pliers fetch all`）。
{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.pliers;

  system = pkgs.stdenv.hostPlatform.system;
  defaultPackage = lib.attrByPath [
    "packages"
    system
    "default"
  ] (throw "pliers：这个 flake 没有 ${system} 的包（它只支持 Linux）") self;

  settingsLib = import ./settings.nix { inherit lib pkgs; };
  cleanSettings = settingsLib.cleanSettings cfg.settings;
  configFile = settingsLib.toml.generate "pliers-config.toml" cleanSettings;

  # systemd 服务要用的环境变量。
  # Home Manager 那边是拼一个 `Environment` 字符串列表，Hjem 里直接用 NixOS 风格的
  # `environment` attrset，更清爽。XDG 目录取 Hjem 的 xdg.config/data.directory。
  environment = {
    XDG_CONFIG_HOME = config.xdg.config.directory;
    XDG_DATA_HOME = config.xdg.data.directory;
  }
  // lib.optionalAttrs (!cfg.tray) { PLIERS_NO_TRAY = "1"; }
  // lib.optionalAttrs (cfg.waylandDisplay != null) { WAYLAND_DISPLAY = cfg.waylandDisplay; }
  // lib.mapAttrs (_: v: toString v) cfg.environment;
in
{
  _class = "hjem";

  options.services.pliers = {
    enable = lib.mkEnableOption "pliers Wayland 中文输入法";

    package = lib.mkOption {
      type = lib.types.package;
      default = defaultPackage;
      defaultText = lib.literalExpression "inputs.pliers.packages.\${pkgs.stdenv.hostPlatform.system}.default";
      description = "pliers 包。";
    };

    autoStart = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        是否起一个 systemd user service 自动启动。关掉的话只装包/写配置，
        适合自己在合成器的 `spawn-at-startup` 里启动。
      '';
    };

    tray = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "是否注册 StatusNotifierItem 托盘图标（Noctalia / waybar / KDE）。";
    };

    waylandDisplay = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "wayland-1";
      description = ''
        systemd user service 里固定 WAYLAND_DISPLAY。一般不用设：合成器会
        把 WAYLAND_DISPLAY import 进用户 systemd 环境；如果你的合成器没做，
        或者 service 报「连不上 Wayland」，再设这个。
      '';
    };

    environment = lib.mkOption {
      type = lib.types.attrsOf (
        lib.types.oneOf [
          lib.types.str
          lib.types.int
          lib.types.bool
        ]
      );
      default = { };
      example = {
        PLIERS_FONT = "/run/current-system/sw/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc";
      };
      description = "传给 pliers 的额外环境变量。";
    };

    settings = lib.mkOption {
      type = settingsLib.settingsType;
      default = { };
      example = lib.literalExpression ''
        {
          scheme = {
            kind = "double-pinyin";
            layout = "flypy";
          };
          engine.toggle_keys = [ "ctrl+space" ];
          dict.max_candidates = 7;
          tray.menu = "grouped";
          popup.theme = "auto";
        }
      '';
      description = ''
        写进 `~/.config/pliers/config.toml` 的配置（TOML 结构）。
        留空 = 不碰配置文件。

        这里是只读 symlink：托盘里改的设置不会写回这个文件（pliers 检测到只读/
        symlink 就只改内存），重启后回到这里声明的值。
      '';
    };

    systemdTarget = lib.mkOption {
      type = lib.types.str;
      default = "graphical-session.target";
      description = "service 挂在哪个 systemd user target 上（PartOf/After/WantedBy）。";
    };
  };

  config = lib.mkIf cfg.enable {
    packages = [ cfg.package ];

    # 配置文件用 symlink（只读、声明式）。pliers 检测到配置文件只读/symlink 时，
    # 托盘里改设置只改内存、不落盘，所以可以放心用默认的 symlink，不用再拷贝可写文件。
    # clobber = true 是接管之前可能存在的旧 config.toml（比如 pliers init 写的）。
    xdg.config.files."pliers/config.toml" = lib.mkIf (cleanSettings != { }) {
      source = configFile;
      clobber = true;
    };

    systemd.services.pliers = lib.mkIf cfg.autoStart {
      description = "pliers Wayland input method";
      documentation = [ "https://github.com/rendaoer/pliers-ime" ];
      partOf = [ cfg.systemdTarget ];
      after = [ cfg.systemdTarget ];
      # 词库没装时 pliers 会反复退出；别无限重启把 journal 刷满
      unitConfig = {
        StartLimitBurst = 5;
        StartLimitIntervalSec = 60;
      };
      serviceConfig = {
        Type = "simple";
        ExecStart = "${cfg.package}/bin/pliers";
        Restart = "on-failure";
        RestartSec = 3;
      };
      inherit environment;
      wantedBy = [ cfg.systemdTarget ];
    };
  };
}
