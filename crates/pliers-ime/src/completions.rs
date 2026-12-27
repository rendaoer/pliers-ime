//! `pliers completions <bash|zsh|fish|nu>`：打印 Shell 补全脚本。
//!
//! 补全内容全部从 [`crate::help::VERBS`] 与 [`crate::settings::SETTINGS`] 派生，
//! 覆盖所有子命令、选项、20 个配置键以及枚举配置项的全部合法值。

use crate::args::Parsed;
use crate::{help, settings};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PATH_NAMES: &[&str] = &[
    "config", "skins", "schemes", "pinyin", "wubi", "user", "english", "corpus", "socket",
];
const CONFIG_SUBS: &[&str] = &["set", "get", "list", "show", "edit", "init"];
const DICT_SUBS: &[&str] = &[
    "list", "install", "update", "enable", "disable", "remove", "import", "build", "dir",
];
const USER_SUBS: &[&str] = &["stats", "prune", "clear"];
const SKIN_SUBS: &[&str] = &["list", "use", "create", "edit", "show", "dir"];
const SCHEME_SUBS: &[&str] = &["list", "use", "create", "edit", "validate", "dir"];
const SHELLS: &[&str] = &["bash", "zsh", "fish", "nu"];

pub fn command(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[], "completions")?;
    if parsed.help {
        print!("{}", help::subcommand("completions"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "completions")?;
    let shell = parsed.at(0);
    let script = generate(shell)?;
    print!("{script}");
    Ok(())
}

pub fn generate(shell: Option<&str>) -> Result<String> {
    match shell {
        Some("bash") => Ok(bash()),
        Some("zsh") => Ok(zsh()),
        Some("fish") => Ok(fish()),
        Some("nu" | "nushell") => Ok(nushell()),
        _ => Err("用法：pliers completions bash|zsh|fish|nu\n\
                  \x20 例（fish）：pliers completions fish > ~/.config/fish/completions/pliers.fish\n\
                  \x20 例（nu）  ：pliers completions nu   > ~/.config/nushell/pliers-completions.nu"
            .into()),
    }
}

fn bash() -> String {
    let verbs = help::VERBS.join(" ");
    let keys = settings::keys().join(" ");
    let path_names = PATH_NAMES.join(" ");
    let config_subs = CONFIG_SUBS.join(" ");
    let dict_subs = DICT_SUBS.join(" ");
    let user_subs = USER_SUBS.join(" ");
    let skin_subs = SKIN_SUBS.join(" ");
    let scheme_subs = SCHEME_SUBS.join(" ");
    let builtin_themes = pliers_engine::config::POPUP_THEMES.join(" ");
    let shells = SHELLS.join(" ");
    let guide_topics = crate::guide::TOPICS.join(" ");

    let mut value_cases = String::new();
    for spec in settings::SETTINGS {
        if let settings::ValueKind::Choice(opts) = spec.kind {
            value_cases.push_str(&format!(
                "      {}) COMPREPLY=($(compgen -W \"{}\" -- \"$cur\")); return ;;\n",
                spec.key,
                opts.join(" ")
            ));
        }
    }

    format!(
        r#"_pliers() {{
  local cur=${{COMP_WORDS[COMP_CWORD]}}
  local prev=${{COMP_WORDS[COMP_CWORD-1]}}
  local cmd=${{COMP_WORDS[1]}}

  if [[ $COMP_CWORD -eq 1 ]]; then
    COMPREPLY=($(compgen -W "{verbs} --debug --no-tray --config --socket --help --version" -- "$cur"))
    return
  fi

  case "$cmd" in
    run)
      COMPREPLY=($(compgen -W "--debug --no-tray --scale --font --config --socket --help" -- "$cur"))
      ;;
    init)
      COMPREPLY=($(compgen -W "--yes --config-only --force --build --mirror --url --help" -- "$cur"))
      ;;
    doctor)
      COMPREPLY=($(compgen -W "--json --no-fix --help" -- "$cur"))
      ;;
    status)
      COMPREPLY=($(compgen -W "pinyin wubi english --json --help" -- "$cur"))
      ;;
    path)
      COMPREPLY=($(compgen -W "{path_names} --json --help" -- "$cur"))
      ;;
    dict)
      if [[ $COMP_CWORD -eq 2 ]]; then
        COMPREPLY=($(compgen -W "{dict_subs} --help" -- "$cur"))
      elif [[ "${{COMP_WORDS[2]}}" == "build" ]]; then
        COMPREPLY=($(compgen -W "pinyin wubi english --refresh --scheme --help" -- "$cur"))
      elif [[ "$prev" == "--mirror" || "$prev" == "-m" ]]; then
        COMPREPLY=($(compgen -W "auto official ghproxy gh-proxy" -- "$cur"))
      else
        COMPREPLY=($(compgen -W "all cn en --force --mirror --offline --json --yes --help" -- "$cur"))
      fi
      ;;
    user)
      if [[ $COMP_CWORD -eq 2 ]]; then
        COMPREPLY=($(compgen -W "{user_subs} --json --help" -- "$cur"))
      elif [[ "${{COMP_WORDS[2]}}" == "clear" ]]; then
        COMPREPLY=($(compgen -W "all bigrams words phrases hidden --yes --help" -- "$cur"))
      fi
      ;;
    mode)
      COMPREPLY=($(compgen -W "chinese english toggle --quiet --help" -- "$cur"))
      ;;
    lookup)
      if [[ "$prev" == "--scheme" || "$prev" == "-s" ]]; then
        COMPREPLY=($(compgen -W "full-pinyin double-pinyin wubi" -- "$cur"))
      elif [[ "$prev" == "--layout" || "$prev" == "-l" ]]; then
        COMPREPLY=($(compgen -W "flypy natural mspy" -- "$cur"))
      else
        COMPREPLY=($(compgen -W "--scheme --layout --limit --json --config --help" -- "$cur"))
      fi
      ;;
    config)
      if [[ $COMP_CWORD -eq 2 ]]; then
        COMPREPLY=($(compgen -W "{config_subs} --help" -- "$cur"))
      elif [[ "${{COMP_WORDS[2]}}" == "set" || "${{COMP_WORDS[2]}}" == "get" ]]; then
        if [[ $COMP_CWORD -eq 3 ]]; then
          COMPREPLY=($(compgen -W "{keys} --temp --json --help" -- "$cur"))
        else
          case "$prev" in
{value_cases}            *) ;;
          esac
        fi
      fi
      ;;
    completions)
      COMPREPLY=($(compgen -W "{shells}" -- "$cur"))
      ;;
    guide)
      COMPREPLY=($(compgen -W "{guide_topics} --help" -- "$cur"))
      ;;
    skin)
      if [[ $COMP_CWORD -eq 2 ]]; then
        COMPREPLY=($(compgen -W "{skin_subs} --help" -- "$cur"))
      elif [[ "${{COMP_WORDS[2]}}" == "use" || "${{COMP_WORDS[2]}}" == "show" || "${{COMP_WORDS[2]}}" == "edit" ]]; then
        COMPREPLY=($(compgen -W "{builtin_themes} --temp --json --help" -- "$cur"))
      elif [[ "${{COMP_WORDS[2]}}" == "create" ]]; then
        COMPREPLY=($(compgen -W "--from --layout --force --help" -- "$cur"))
      fi
      ;;
    scheme)
      if [[ $COMP_CWORD -eq 2 ]]; then
        COMPREPLY=($(compgen -W "{scheme_subs} --help" -- "$cur"))
      elif [[ "${{COMP_WORDS[2]}}" == "use" ]]; then
        COMPREPLY=($(compgen -W "full-pinyin flypy natural mspy wubi --temp --help" -- "$cur"))
      elif [[ "${{COMP_WORDS[2]}}" == "create" ]]; then
        COMPREPLY=($(compgen -W "--kind --force --help" -- "$cur"))
      fi
      ;;
  esac
}}
complete -F _pliers pliers
"#
    )
}

fn zsh() -> String {
    let verbs = help::VERBS.join(" ");
    let keys = settings::keys().join(" ");
    let path_names = PATH_NAMES.join(" ");
    let config_subs = CONFIG_SUBS.join(" ");
    let dict_subs = DICT_SUBS.join(" ");
    let user_subs = USER_SUBS.join(" ");
    let skin_subs = SKIN_SUBS.join(" ");
    let scheme_subs = SCHEME_SUBS.join(" ");
    let builtin_themes = pliers_engine::config::POPUP_THEMES.join(" ");
    let shells = SHELLS.join(" ");
    let guide_topics = crate::guide::TOPICS.join(" ");

    let mut value_cases = String::new();
    for spec in settings::SETTINGS {
        if let settings::ValueKind::Choice(opts) = spec.kind {
            value_cases.push_str(&format!(
                "          {}) _values value {} ;;\n",
                spec.key,
                opts.join(" ")
            ));
        }
    }

    format!(
        r#"#compdef pliers

_pliers() {{
  if (( CURRENT == 2 )); then
    _values 'pliers command' {verbs}
    return
  fi

  case "$words[2]" in
    run)
      _arguments '-d[调试输出]' '--debug[调试输出]' '--no-tray[关闭托盘]' '--scale[缩放倍数]:scale:' '--font[字体路径]:font:_files' '-c[配置文件]:file:_files' '--config[配置文件]:file:_files' '--socket[socket 路径]:socket:_files' '-h[帮助]' '--help[帮助]'
      ;;
    init)
      _arguments '-y[非交互]' '--yes[非交互]' '--config-only[只写配置模板]' '-f[覆盖]' '--force[覆盖]' '--build[本地构建]' '-m[镜像]:mirror:(auto official ghproxy gh-proxy)' '--mirror[镜像]:mirror:(auto official ghproxy gh-proxy)' '-u[地址]:url:' '--url[地址]:url:' '-h[帮助]' '--help[帮助]'
      ;;
    doctor)
      _arguments '-j[JSON 输出]' '--json[JSON 输出]' '--no-fix[不询问修复]' '-h[帮助]' '--help[帮助]'
      ;;
    status)
      _values kind pinyin wubi english --json --help
      ;;
    path)
      _values target {path_names} --json --help
      ;;
    dict)
      if (( CURRENT == 3 )); then
        _values subcommand {dict_subs} --help
      elif [[ "$words[3]" == "build" ]]; then
        _values kind pinyin wubi english --refresh --scheme --help
      else
        _values arg all cn en --force --mirror --offline --json --yes --help
      fi
      ;;
    user)
      if (( CURRENT == 3 )); then
        _values subcommand {user_subs} --json --help
      elif [[ "$words[3]" == "clear" ]]; then
        _values scope all bigrams words phrases hidden --yes --help
      fi
      ;;
    mode)
      _values mode chinese english toggle --quiet --help
      ;;
    lookup)
      _arguments '-s[方案]:scheme:(full-pinyin double-pinyin wubi)' '--scheme[方案]:scheme:(full-pinyin double-pinyin wubi)' '-l[双拼键位]:layout:(flypy natural mspy)' '--layout[双拼键位]:layout:(flypy natural mspy)' '-n[候选个数]:limit:(1 2 3 4 5 6 7 8 9)' '--limit[候选个数]:limit:(1 2 3 4 5 6 7 8 9)' '-j[JSON 输出]' '--json[JSON 输出]' '-h[帮助]' '--help[帮助]'
      ;;
    config)
      if (( CURRENT == 3 )); then
        _values subcommand {config_subs} --help
      elif [[ "$words[3]" == "set" || "$words[3]" == "get" ]]; then
        if (( CURRENT == 4 )); then
          _values key {keys}
        else
          case "$words[4]" in
{value_cases}          esac
        fi
      fi
      ;;
    completions)
      _values shell {shells}
      ;;
    guide)
      _values topic {guide_topics} --help
      ;;
    skin)
      if (( CURRENT == 3 )); then
        _values subcommand {skin_subs} --help
      else
        _values skin {builtin_themes} --from --layout --temp --json --force --help
      fi
      ;;
    scheme)
      if (( CURRENT == 3 )); then
        _values subcommand {scheme_subs} --help
      else
        _values scheme full-pinyin flypy natural mspy wubi --kind --temp --json --force --help
      fi
      ;;
  esac
}}

_pliers "$@"
"#
    )
}

fn fish() -> String {
    let mut out = String::new();
    out.push_str("complete -c pliers -f\n");
    for (verb, desc) in [
        ("run", "启动输入法"),
        ("init", "初始化配置与词库"),
        ("doctor", "环境自检"),
        ("status", "查看实例与词库状态"),
        ("config", "管理配置"),
        ("scheme", "管理内置与自定义输入法方案"),
        ("skin", "管理内置与自定义候选框皮肤"),
        ("dict", "管理本地中英文分类词包与构建"),
        ("user", "查看与清理个人学习数据"),
        ("path", "查看文件路径"),
        ("mode", "查询或切换中英文模式"),
        ("reload", "热重载配置文件"),
        ("lookup", "命令行试打候选"),
        ("guide", "高级功能与符号表速查"),
        ("completions", "生成 Shell 补全"),
        ("version", "打印版本"),
    ] {
        out.push_str(&format!(
            "complete -c pliers -n __fish_use_subcommand -a {verb} -d '{desc}'\n"
        ));
    }

    let keys = settings::keys().join(" ");
    let path_names = PATH_NAMES.join(" ");
    let config_subs = CONFIG_SUBS.join(" ");
    let dict_subs = DICT_SUBS.join(" ");
    let user_subs = USER_SUBS.join(" ");
    let skin_subs = SKIN_SUBS.join(" ");
    let scheme_subs = SCHEME_SUBS.join(" ");
    let builtin_themes = pliers_engine::config::POPUP_THEMES.join(" ");
    let shells = SHELLS.join(" ");
    let guide_topics = crate::guide::TOPICS.join(" ");

    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from dict; and not __fish_seen_subcommand_from {dict_subs}' -a '{dict_subs}'\n"
    ));
    out.push_str(
        "complete -c pliers -n '__fish_seen_subcommand_from dict; and __fish_seen_subcommand_from build' -a 'pinyin wubi english'\n",
    );
    out.push_str(
        "complete -c pliers -n '__fish_seen_subcommand_from dict; and __fish_seen_subcommand_from update install' -s f -l force -d '强制覆盖'\n",
    );
    out.push_str(
        "complete -c pliers -n '__fish_seen_subcommand_from dict; and __fish_seen_subcommand_from update install' -s m -l mirror -xa 'auto official ghproxy gh-proxy' -d '下载镜像'\n",
    );
    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from user; and not __fish_seen_subcommand_from {user_subs}' -a '{user_subs}'\n"
    ));
    out.push_str(
        "complete -c pliers -n '__fish_seen_subcommand_from user; and __fish_seen_subcommand_from clear' -a 'all bigrams words phrases hidden'\n",
    );
    out.push_str(
        "complete -c pliers -n '__fish_seen_subcommand_from status' -a 'pinyin wubi english'\n",
    );
    out.push_str("complete -c pliers -n '__fish_seen_subcommand_from status doctor path lookup' -s j -l json -d 'JSON 输出'\n");
    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from path' -a '{path_names}'\n"
    ));
    out.push_str("complete -c pliers -n '__fish_seen_subcommand_from mode' -a 'chinese english toggle'\n");
    out.push_str("complete -c pliers -n '__fish_seen_subcommand_from mode' -s q -l quiet -d '静默切换'\n");
    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from config; and not __fish_seen_subcommand_from {config_subs}' -a '{config_subs}'\n"
    ));
    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from config; and __fish_seen_subcommand_from set get' -a '{keys}'\n"
    ));
    for spec in settings::SETTINGS {
        if let settings::ValueKind::Choice(opts) = spec.kind {
            out.push_str(&format!(
                "complete -c pliers -n '__fish_seen_subcommand_from {}' -a '{}'\n",
                spec.key,
                opts.join(" ")
            ));
        }
    }
    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from completions' -a '{shells}'\n"
    ));
    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from guide' -a '{guide_topics}'\n"
    ));
    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from skin; and not __fish_seen_subcommand_from {skin_subs}' -a '{skin_subs}'\n"
    ));
    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from skin; and __fish_seen_subcommand_from use show edit' -a '{builtin_themes}'\n"
    ));
    out.push_str(&format!(
        "complete -c pliers -n '__fish_seen_subcommand_from scheme; and not __fish_seen_subcommand_from {scheme_subs}' -a '{scheme_subs}'\n"
    ));
    out
}

/// Nushell 补全脚本（`export extern` + 自定义 completer）
fn nushell() -> String {
    let mut out = String::new();
    out.push_str("# pliers Nushell 补全脚本\n");
    out.push_str(
        "# 用法：pliers completions nu | save -f ~/.config/nushell/pliers-completions.nu\n",
    );
    out.push_str("#       在 config.nu 里加上：source ~/.config/nushell/pliers-completions.nu\n\n");

    // 配置项 completer（带中文说明）
    out.push_str("def \"nu-complete pliers keys\" [] {\n  [\n");
    for spec in settings::SETTINGS {
        out.push_str(&format!(
            "    {{ value: \"{}\", description: \"{}\" }}\n",
            spec.key, spec.desc
        ));
    }
    out.push_str("  ]\n}\n\n");

    // 根据前一个词动态补全配置项枚举值
    out.push_str("def \"nu-complete pliers value\" [context: string] {\n");
    out.push_str("  let words = ($context | split row -r '\\s+')\n");
    out.push_str("  let key = ($words | where {|w| $w in [");
    let key_literals: Vec<String> = settings::SETTINGS
        .iter()
        .map(|s| format!("\"{}\"", s.key))
        .collect();
    out.push_str(&key_literals.join(" "));
    out.push_str("]} | last | default \"\")\n");
    out.push_str("  match $key {\n");
    for spec in settings::SETTINGS {
        if let settings::ValueKind::Choice(opts) = spec.kind {
            let vals: Vec<String> = opts.iter().map(|v| format!("\"{v}\"")).collect();
            out.push_str(&format!("    \"{}\" => [{}]\n", spec.key, vals.join(" ")));
        }
    }
    out.push_str("    _ => []\n  }\n}\n\n");

    out.push_str(
        r#"def "nu-complete pliers dict-kinds" [] { ["pinyin" "wubi" "english"] }
def "nu-complete pliers mirrors" [] { ["auto" "official" "ghproxy" "gh-proxy"] }
def "nu-complete pliers paths" [] { ["config" "skins" "schemes" "pinyin" "wubi" "user" "english" "corpus" "socket"] }
def "nu-complete pliers modes" [] { ["chinese" "english" "toggle"] }
def "nu-complete pliers clear-scopes" [] { ["all" "bigrams" "words" "phrases" "hidden"] }
def "nu-complete pliers shells" [] { ["bash" "zsh" "fish" "nu"] }
def "nu-complete pliers schemes" [] {
  let builtin = ["full-pinyin" "double-pinyin" "flypy" "natural" "mspy" "wubi"]
  let dir = ($env.XDG_CONFIG_HOME? | default ($env.HOME | path join ".config") | path join "pliers" "schemes")
  let custom = (if ($dir | path exists) { ls $dir | where name =~ '\.toml$' | each {|f| $f.name | path parse | get stem } } else { [] })
  $builtin | append $custom | uniq
}
def "nu-complete pliers skins" [] {
  let builtin = ["auto" "light" "dark" "catppuccin-mocha" "catppuccin-latte" "nord" "tokyo-night" "gruvbox-dark"]
  let dir = ($env.XDG_CONFIG_HOME? | default ($env.HOME | path join ".config") | path join "pliers" "skins")
  let custom = (if ($dir | path exists) { ls $dir | where name =~ '\.toml$' | each {|f| $f.name | path parse | get stem } } else { [] })
  $builtin | append $custom | uniq
}
def "nu-complete pliers popup-layouts" [] { ["horizontal" "vertical"] }
def "nu-complete pliers scheme-kinds" [] { ["table" "double-pinyin" "full-pinyin"] }
def "nu-complete pliers layouts" [] { ["flypy" "natural" "mspy"] }

# 启动 pliers 输入法
export extern "pliers" [
  --debug(-d)             # 将按键判定日志打印到 stderr
  --no-tray               # 不注册系统托盘图标
  --scale: int            # 强制候选框 HiDPI 缩放倍数
  --font: path            # 手动指定候选框字体文件
  --config(-c): path      # 指定配置文件路径
  --socket: path          # 指定遥控 socket 路径
  --help(-h)              # 查看帮助
  --version(-V)           # 打印版本号
]

export extern "pliers run" [
  --debug(-d)             # 将按键判定日志打印到 stderr
  --no-tray               # 不注册系统托盘图标
  --scale: int            # 强制候选框 HiDPI 缩放倍数
  --font: path            # 手动指定候选框字体文件
  --config(-c): path      # 指定配置文件路径
  --socket: path          # 指定遥控 socket 路径
  --help(-h)
]

export extern "pliers init" [
  --yes(-y)               # 跳过交互向导，按默认直接执行
  --config-only           # 仅写入配置模板
  --force(-f)             # 覆盖已有配置和词库
  --build                 # 本地构建拼音词库
  --mirror(-m): string@"nu-complete pliers mirrors" # 指定下载镜像
  --url(-u): string       # 指定下载地址
  --help(-h)
]

export extern "pliers doctor" [
  --json(-j)              # JSON 输出
  --no-fix                # 仅检查，不询问修复
  --config(-c): path
  --socket: path
  --help(-h)
]

export extern "pliers status" [
  kind?: string@"nu-complete pliers dict-kinds" # 词库种类
  --json(-j)              # JSON 输出
  --config(-c): path
  --socket: path
  --help(-h)
]

export extern "pliers path" [
  name?: string@"nu-complete pliers paths" # 路径名
  --json(-j)              # JSON 输出
  --config(-c): path
  --socket: path
  --help(-h)
]

export extern "pliers dict" [
  --help(-h)
]

export extern "pliers dict list" [
  --json(-j)              # JSON 输出
  --help(-h)
]

export extern "pliers dict install" [
  ...packs: string        # 词包名（all / cn / en 或具体包名）
  --force(-f)             # 强制重新下载
  --offline               # 仅使用内置离线词表
  --mirror(-m): string@"nu-complete pliers mirrors" # 下载镜像
  --help(-h)
]

export extern "pliers dict update" [
  ...packs: string        # 词包名（默认全部已装词包）
  --force(-f)             # 跳过 sha256 校验强制重下
  --mirror(-m): string@"nu-complete pliers mirrors" # 下载镜像
  --help(-h)
]

export extern "pliers dict enable" [
  ...packs: string        # 词包名
  --help(-h)
]

export extern "pliers dict disable" [
  ...packs: string        # 词包名
  --help(-h)
]

export extern "pliers dict remove" [
  ...packs: string        # 词包名
  --yes(-y)               # 跳过确认
  --help(-h)
]

export extern "pliers dict build" [
  kind?: string@"nu-complete pliers dict-kinds" # 词库种类
  file?: path             # 码表或词表文件
  --refresh(-r)           # 重新下载上游语料
  --scheme(-s): string    # 码表方案名
  --help(-h)
]

export extern "pliers dict dir" [
  --help(-h)
]

export extern "pliers user" [
  --json(-j)              # JSON 输出
  --help(-h)
]

export extern "pliers user stats" [
  --json(-j)              # JSON 输出
  --help(-h)
]

export extern "pliers user prune" [
  --help(-h)
]

export extern "pliers user clear" [
  scope?: string@"nu-complete pliers clear-scopes" # 清理范围
  --yes(-y)               # 跳过确认
  --help(-h)
]

export extern "pliers mode" [
  target?: string@"nu-complete pliers modes" # chinese | english | toggle
  --quiet(-q)             # 静默切换，不弹提示
  --socket: path
  --help(-h)
]

export extern "pliers reload" [
  --socket: path
  --help(-h)
]

export extern "pliers config" [
  --config(-c): path
  --help(-h)
]

export extern "pliers config set" [
  key?: string@"nu-complete pliers keys"    # 配置项
  value?: string@"nu-complete pliers value" # 配置值
  --temp(-t)              # 仅修改运行中实例内存
  --config(-c): path
  --socket: path
  --help(-h)
]

export extern "pliers config get" [
  key?: string@"nu-complete pliers keys" # 配置项
  --json(-j)              # JSON 输出
  --config(-c): path
  --help(-h)
]

export extern "pliers config list" [
  --json(-j)              # JSON 输出
  --config(-c): path
  --help(-h)
]

export extern "pliers config show" [
  --config(-c): path
  --help(-h)
]

export extern "pliers config edit" [
  --config(-c): path
  --socket: path
  --help(-h)
]

export extern "pliers config init" [
  --force(-f)             # 覆盖已有配置文件
  --config(-c): path
  --help(-h)
]

export extern "pliers lookup" [
  input: string           # 要试打的按键串
  --scheme(-s): string@"nu-complete pliers schemes" # 临时覆盖方案
  --layout(-l): string@"nu-complete pliers layouts" # 临时覆盖双拼键位
  --limit(-n): int        # 展示候选个数
  --json(-j)              # JSON 输出
  --config(-c): path
  --help(-h)
]

export extern "pliers completions" [
  shell: string@"nu-complete pliers shells" # 目标 Shell
  --help(-h)
]

export extern "pliers skin" [
  --help(-h)
]

export extern "pliers skin list" [
  --json(-j)              # JSON 输出
  --help(-h)
]

export extern "pliers skin use" [
  name?: string@"nu-complete pliers skins" # 皮肤名
  --temp(-t)              # 仅临时预览不落盘
  --help(-h)
]

export extern "pliers skin create" [
  name: string            # 新皮肤名
  --from: string@"nu-complete pliers skins" # 继承的基础主题
  --layout(-l): string@"nu-complete pliers popup-layouts" # horizontal | vertical
  --force(-f)             # 覆盖已有文件
  --help(-h)
]

export extern "pliers skin edit" [
  name?: string@"nu-complete pliers skins" # 皮肤名
  --help(-h)
]

export extern "pliers skin show" [
  name?: string@"nu-complete pliers skins" # 皮肤名
  --json(-j)              # JSON 输出
  --help(-h)
]

export extern "pliers skin dir" [
  --help(-h)
]

export extern "pliers scheme" [
  --help(-h)
]

export extern "pliers scheme list" [
  --json(-j)              # JSON 输出
  --help(-h)
]

export extern "pliers scheme use" [
  name?: string@"nu-complete pliers schemes" # 方案名
  --temp(-t)              # 仅临时修改运行中实例
  --help(-h)
]

export extern "pliers scheme create" [
  name: string            # 新方案名
  --kind(-k): string@"nu-complete pliers scheme-kinds" # table | double-pinyin | full-pinyin
  --force(-f)             # 覆盖已有文件
  --help(-h)
]

export extern "pliers scheme edit" [
  name?: string@"nu-complete pliers schemes" # 方案名
  --help(-h)
]

export extern "pliers scheme validate" [
  name: string@"nu-complete pliers schemes" # 方案名或路径
  --help(-h)
]

export extern "pliers scheme dir" [
  --help(-h)
]

def "nu-complete pliers guide-topics" [] { ["all" "keys" "symbols" "tools" "modes"] }

export extern "pliers guide" [
  topic?: string@"nu-complete pliers guide-topics" # 速查主题（all / keys / symbols / tools / modes）
  --help(-h)
]
"#,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 四个_shell_补全均包含核心子命令和配置项() {
        for sh in ["bash", "zsh", "fish", "nu", "nushell"] {
            let script = generate(Some(sh)).expect("应能生成补全");
            for key in ["popup.theme", "scheme.kind", "english.extra"] {
                assert!(script.contains(key), "{sh} 缺少配置项 {key}");
            }
            for sub in ["lookup", "doctor", "config", "init", "skin", "scheme"] {
                assert!(script.contains(sub), "{sh} 缺少子命令 {sub}");
            }
            // 枚举值补全检查
            assert!(
                script.contains("catppuccin-mocha"),
                "{sh} 缺少主题枚举值补全"
            );
        }
        assert!(generate(Some("tcsh")).is_err());
    }
}
