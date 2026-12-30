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
      scheme = mkSection "输入方案（全拼 / 双拼 / 五笔 / 自定义方案）。" {
        kind = mkOpt {
          type = lib.types.enum [
            "full-pinyin"
            "double-pinyin"
            "wubi"
            "table"
            "custom"
          ];
          example = "double-pinyin";
          description = "输入方案类型：`full-pinyin`、`double-pinyin`、`wubi`（`table` 为别名）、`custom`（独立方案文件）。";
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

        fuzzy = mkOpt {
          type = lib.types.listOf lib.types.str;
          example = [
            "zh=z"
            "ch=c"
            "sh=s"
            "in=ing"
          ];
          description = "全拼/双拼模糊音规则列表（双向互通，如 `zh=z`、`in=ing`、`l=n`）。";
        };

        typo_correct = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "全拼/双拼是否开启常见拼写与相邻键颠倒纠错（默认开启）。";
        };

        name = mkOpt {
          type = lib.types.str;
          example = "wubi";
          description = "码表方案的 `word.scheme` 名称，或 `kind = \"custom\"` 时的自定义方案名/路径。";
        };

        alphabet = mkOpt {
          type = lib.types.str;
          example = "abcdefghijklmnopqrstuvwxyz;";
          description = "码表方案允许参与组词的字符集（默认 a-z）。";
        };

        max_code_len = mkOpt {
          type = lib.types.int;
          example = 4;
          description = "码表方案的最大码长（配合 `auto_commit` 使用）。";
        };

        auto_commit = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "码表方案达到 `max_code_len` 且候选唯一时自动上屏。";
        };

        prefix_match = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "码表方案是否启用前缀匹配补全（默认 `true`）。";
        };

        dict = mkOpt {
          type = lib.types.str;
          example = "~/.config/pliers/my-table.txt";
          description = "码表方案覆盖词库路径（支持 `.db` 或纯文本 `词<TAB>码` 文件）。";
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

        packs_dir = mkOpt {
          type = lib.types.str;
          example = "~/.local/share/pliers/packs";
          description = "本地中英文分类词包目录路径。";
        };

        packs = mkOpt {
          type = lib.types.listOf lib.types.str;
          example = [
            "cn-base"
            "cn-ext"
          ];
          description = "启用的中文分类词包名列表（留空则自动加载主库及全部已安装中文词包）。";
        };

        max_candidates = mkOpt {
          type = lib.types.int;
          example = 7;
          description = "候选框每页显示的候选数量（默认 `7`）。";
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
          description = "中英文切换键列表（如 `\"ctrl+space\"`、`\"shift\"`、`\"lshift\"`、`\"rshift\"`）；空列表表示禁用切换键。";
        };

        shift_tap_ms = mkOpt {
          type = lib.types.int;
          example = 300;
          description = "轻按 Shift 切中英文的最大按住时长（毫秒，默认 `300`；`0` 表示不限时）。";
        };

        auto_english_purpose = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "在 URL 栏 / 邮箱 / 数字 / 终端等标准输入框自动临时切英文，离开后恢复（默认 `true`）。";
        };

        page_keys = mkOpt {
          type = lib.types.listOf (
            lib.types.enum [
              "arrows"
              "page"
              "tab"
              "bracket"
              "minus_equal"
              "comma_period"
            ]
          );
          example = [
            "arrows"
            "page"
          ];
          description = "候选框整页翻页键（默认 `[\"arrows\", \"page\"]`，释放 `-` `=`；可选 `bracket`、`minus_equal`、`comma_period`）。";
        };

        left_right = mkOpt {
          type = lib.types.enum [
            "cursor"
            "candidate"
          ];
          example = "cursor";
          description = "组词中 `←`/`→` 方向键行为：`cursor`（编码内光标编辑，默认）或 `candidate`（左右逐个选词）。";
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

        learn = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "是否将选词词频与相邻词搭配写入 `user.db`（`false` 即隐私模式，只读不写；默认 `true`）。";
        };

        bracket_pick = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "以词定字：组词中按 `[` 取首字、按 `]` 取尾字（未开启 `bracket` 翻页时生效；默认 `true`）。";
        };

        quick_pick = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "组词中按 `;` 快选第 2 候选、按 `'` 快选第 3 候选（小鹤/自然码双拼强烈推荐；默认 `false`）。";
        };

        aux_code = mkOpt {
          type = lib.types.bool;
          example = false;
          description = "是否启用反引号 `` ` `` 引导的辅助码单字过滤（如 `ni` + `` `r `` 筛出「你」；默认 `false`）。";
        };

        aux_table = mkOpt {
          type = lib.types.str;
          example = "~/.config/pliers/aux.txt";
          description = "可选外部辅助码表纯文本文件路径（留空默认尝试加载 `~/.config/pliers/aux.txt` 并叠加内置常用形码表）。";
        };

        snippets = mkOpt {
          type = lib.types.str;
          example = "~/.config/pliers/snippets.toml";
          description = "自定义短语 TOML 文件路径（留空默认自动加载 `~/.config/pliers/snippets.toml`）。";
        };

        auto_space = mkOpt {
          type = lib.types.bool;
          example = false;
          description = "盘古之白：连续提交的汉字与英文/数字之间自动补半角空格（默认 `false`）。";
        };

        calculator = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "是否启用 `=` 前缀内联快捷计算器与中文金额大写（默认 `true`）。";
        };

        quick_symbol = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "是否启用 `/` 前缀快捷特殊符号、动态命令与 `/单词` 补全面板（默认 `true`）。";
        };

        traditional = mkOpt {
          type = lib.types.bool;
          example = false;
          description = "离线简繁转换：开启后候选与上屏自动输出繁体中文（与简体共用学习词频；默认 `false`）。";
        };

        capital_english = mkOpt {
          type = lib.types.bool;
          example = false;
          description = "首字母大写自动进英文补全（中文模式下直接敲 `Hello`/`NixOS`；默认 `false`）。";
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

        packs = mkOpt {
          type = lib.types.listOf lib.types.str;
          example = [
            "en-os"
            "en-dev"
            "en-ai"
            "en-acronyms"
          ];
          description = "启用的英文分类词包名列表（留空则自动加载全部已安装英文词包）。";
        };

        limit = mkOpt {
          type = lib.types.int;
          example = 5;
          description = "一次最多显示的英文候选数量（默认 `5`）。";
        };
      };

      popup = mkSection "候选框外观与自定义皮肤设置。" {
        theme = mkOpt {
          type = lib.types.either (lib.types.enum [
            "auto"
            "light"
            "dark"
            "catppuccin-mocha"
            "catppuccin-latte"
            "nord"
            "tokyo-night"
            "gruvbox-dark"
          ]) lib.types.str;
          example = "auto";
          description = "候选框皮肤名（`auto` 跟随系统且默认浅色、内置主题名、`~/.config/pliers/skins/<name>.toml` 自定义皮肤名或文件路径）。";
        };

        theme_light = mkOpt {
          type = lib.types.str;
          example = "catppuccin-latte";
          description = "`theme = \"auto\"` 时浅色系统使用的主题或自定义皮肤名（留空默认 `light`）。";
        };

        theme_dark = mkOpt {
          type = lib.types.str;
          example = "catppuccin-mocha";
          description = "`theme = \"auto\"` 时深色系统使用的主题或自定义皮肤名（留空默认 `dark`）。";
        };

        layout = mkOpt {
          type = lib.types.enum [
            "horizontal"
            "vertical"
          ];
          example = "vertical";
          description = "候选框排列方向：`horizontal`（横排，默认）或 `vertical`（竖排）。";
        };

        font = mkOpt {
          type = lib.types.str;
          example = "Noto Sans CJK SC";
          description = "自定义候选框字体家族名或字体文件路径。";
        };

        font_size = mkOpt {
          type = lib.types.number;
          example = 19.0;
          description = "候选字号（逻辑像素，10–48，默认 19）。";
        };

        index_size = mkOpt {
          type = lib.types.number;
          example = 12.0;
          description = "序号与页码字号（逻辑像素，8–32，默认 12）。";
        };

        radius = mkOpt {
          type = lib.types.number;
          example = 10.0;
          description = "候选框外圆角半径（逻辑像素，默认 10）。";
        };

        item_radius = mkOpt {
          type = lib.types.number;
          example = 7.0;
          description = "选中项高亮圆角半径（逻辑像素，默认 7）。";
        };

        border_width = mkOpt {
          type = lib.types.number;
          example = 1.0;
          description = "候选框描边宽度（逻辑像素，0 表示无边框，默认 1）。";
        };

        padding = mkOpt {
          type = lib.types.number;
          example = 10.0;
          description = "候选框外留白（逻辑像素，默认 10）。";
        };

        item_padding = mkOpt {
          type = lib.types.number;
          example = 10.0;
          description = "单个候选左右内边距（逻辑像素，默认 10）。";
        };

        gap = mkOpt {
          type = lib.types.number;
          example = 6.0;
          description = "候选间距（逻辑像素，默认 6）。";
        };

        show_preedit = mkOpt {
          type = lib.types.bool;
          example = true;
          description = "是否在候选框顶部显示当前输入的编码（竖排推荐开启；双拼自动按音节分组）。";
        };

        preedit_pinyin = mkOpt {
          type = lib.types.bool;
          example = false;
          description = "开启编码栏时，双拼模式是否在编码右侧附带解码后的全拼提示（默认 `false`）。";
        };

        shadow = mkOpt {
          type = lib.types.bool;
          example = false;
          description = "是否为候选框绘制柔和底部外投影（默认 `false`）。";
        };

        colors = mkSection "内联颜色覆盖（支持 #RGB / #RGBA / #RRGGBB / #RRGGBBAA）。" {
          bg = mkOpt {
            type = lib.types.str;
            example = "#1e1e2ef2";
            description = "候选框背景色。";
          };
          fg = mkOpt {
            type = lib.types.str;
            example = "#cdd6f4";
            description = "普通候选文字颜色。";
          };
          dim = mkOpt {
            type = lib.types.str;
            example = "#7f849c";
            description = "序号与页码颜色。";
          };
          sel_bg = mkOpt {
            type = lib.types.str;
            example = "#cba6f7";
            description = "选中项高亮背景色。";
          };
          sel_fg = mkOpt {
            type = lib.types.str;
            example = "#1e1e2e";
            description = "选中项文字颜色。";
          };
          sel_dim = mkOpt {
            type = lib.types.str;
            example = "#45355c";
            description = "选中项序号颜色。";
          };
          border = mkOpt {
            type = lib.types.str;
            example = "#45475af0";
            description = "候选框描边颜色。";
          };
          preedit = mkOpt {
            type = lib.types.str;
            example = "#f9e2af";
            description = "框内预编辑编码文字颜色。";
          };
        };
      };

      snippets = mkSection "内联自定义短语表（支持字符串或字符串列表，及 `{date}`/`{time}`/`{iso}`/`{uuid}` 模板）。" { };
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
