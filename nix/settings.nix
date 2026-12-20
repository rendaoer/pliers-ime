# pliers `config.toml` 的类型定义（给 `nix/hjem.nix` 与 `nix/home-manager.nix` 共用）。
#
# 每个字段默认 `null`，生成 TOML 前会递归剔除 `null` 与空 attrset，因此：
# 1. `services.pliers.settings = { };` 仍保持「不碰配置文件」的语义；
# 2. 只声明了部分字段时，只会写入你显式设置的那几项；
# 3. `nixd` 可以补全所有配置项、枚举值与说明；
# 4. 保留 `freeformType = toml.type`，以后新增未列出的 TOML 键也不会报错。
{ lib, pkgs }:
let
  toml = pkgs.formats.toml { };

  mkOpt =
    {
      type,
      description,
      example ? null,
    }:
    lib.mkOption (
      {
        type = lib.types.nullOr type;
        default = null;
        inherit description;
      }
      // lib.optionalAttrs (example != null) { inherit example; }
    );

  mkSection =
    description: options:
    lib.mkOption {
      type = lib.types.submodule {
        freeformType = toml.type;
        inherit options;
      };
      default = { };
      inherit description;
    };

  settingsType = lib.types.submodule {
    freeformType = toml.type;

    options = {
      scheme = mkSection "输入方案（全拼 / 双拼 / 五笔等）。" {
        kind = mkOpt {
          type = lib.types.enum [
            "full-pinyin"
            "double-pinyin"
            "wubi"
            "table"
          ];
          example = "double-pinyin";
          description = "输入方案类型：`full-pinyin`、`double-pinyin`、`wubi`（`table` 为旧别名）。";
        };

        layout = mkOpt {
          type = lib.types.enum [
            "natural"
            "flypy"
            "mspy"
            "none"
          ];
          example = "flypy";
          description = "双拼预设键位：`natural`（自然码）、`flypy`（小鹤）、`mspy`（微软双拼）、`none`（空表，完全由 `keys` 定义）。";
        };

        keys = mkOpt {
          type = lib.types.attrsOf lib.types.str;
          example = {
            "ang" = "h";
          };
          description = "双拼自定义键位，叠加在预设之上（`zh`/`ch`/`sh` 为声母，其余为韵母）。";
        };

        sentence = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "全拼/双拼是否开启整句候选（库里没有整词时按词拼一句）。";
        };

        name = mkOpt {
          type = lib.types.str;
          example = "wubi";
          description = "码表方案在词库中的 `word.scheme` 名称（默认 `wubi`）。";
        };
      };

      dict = mkSection "词典与候选数量设置。" {
        path = mkOpt {
          type = lib.types.str;
          example = "~/.local/share/pliers/pinyin.db";
          description = "拼音词库 SQLite 文件路径。";
        };

        wubi_path = mkOpt {
          type = lib.types.str;
          example = "~/.local/share/pliers/wubi.db";
          description = "码表库（五笔/郑码/仓颉）SQLite 文件路径。";
        };

        user_path = mkOpt {
          type = lib.types.str;
          example = "~/.local/share/pliers/user.db";
          description = "用户词频/自造词数据库路径。";
        };

        max_candidates = mkOpt {
          type = lib.types.int;
          example = 9;
          description = "候选框每页显示的候选数量（默认 `9`）。";
        };

        pool_size = mkOpt {
          type = lib.types.int;
          example = 90;
          description = "一次准备的候选总数（决定翻页深度，默认 `90`）。";
        };
      };

      engine = mkSection "输入行为与快捷键设置。" {
        toggle_keys = mkOpt {
          type = lib.types.listOf lib.types.str;
          example = [ "ctrl+space" ];
          description = "中英文切换键列表（如 `\"ctrl+space\"`、`\"shift\"`）；空列表表示禁用切换键。";
        };

        start_mode = mkOpt {
          type = lib.types.enum [
            "chinese"
            "english"
          ];
          example = "chinese";
          description = "启动时的默认输入模式。";
        };

        indicator = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "切换中英文时是否在光标处弹出「中」/「英」提示。";
        };

        chinese_punctuation = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "中文模式下是否将标点转为全角中文标点。";
        };

        predict = mkOpt {
          type = lib.types.bool;
          example = false;
          description = "上屏后是否联想下一个词（默认 `false`）。";
        };
      };

      english = mkSection "英文单词候选设置。" {
        enabled = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "是否启用英文单词候选补全。";
        };

        path = mkOpt {
          type = lib.types.str;
          example = "~/.local/share/pliers/english.db";
          description = "英文词表 SQLite 文件路径。";
        };

        extra = mkOpt {
          type = lib.types.str;
          example = "~/.config/pliers/my-words.txt";
          description = "额外自定义英文词表路径（一行一个词，优先级最高）。";
        };

        limit = mkOpt {
          type = lib.types.int;
          example = 5;
          description = "一次最多显示的英文候选数量（默认 `5`）。";
        };
      };

      tray = mkSection "托盘图标与右键菜单偏好。" {
        menu = mkOpt {
          type = lib.types.enum [
            "grouped"
            "flat"
          ];
          example = "grouped";
          description = "托盘右键菜单样式：`grouped`（分组子菜单）或 `flat`（一层平铺）。";
        };
      };

      popup = mkSection "候选框外观与主题设置。" {
        theme = mkOpt {
          type = lib.types.enum [
            "dark"
            "light"
            "catppuccin-mocha"
            "catppuccin-latte"
            "nord"
            "tokyo-night"
            "gruvbox-dark"
          ];
          example = "dark";
          description = "内置候选框配色主题（默认 `dark`）。";
        };
      };
    };
  };

  cleanSettings =
    attrs:
    lib.pipe attrs [
      (lib.mapAttrs (_: v: if builtins.isAttrs v then cleanSettings v else v))
      (lib.filterAttrs (_: v: v != null && v != { }))
    ];
in
{
  inherit toml settingsType cleanSettings;
}
