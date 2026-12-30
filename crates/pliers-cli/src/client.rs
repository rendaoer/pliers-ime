//! 遥控正在运行的输入法实例：Unix socket 通信、状态字段解析与展示。
//!
//! 涵盖 `mode`（含 `toggle`） / `reload` 以及其他子命令复用到的 `ask()` / `Fields`。

use pliers_engine::{Config, Mode};

use crate::cli::{ModeArgs, ModeTarget};
use crate::ui;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// 输入法回话的内容
pub enum Reply {
    /// 成功：后面跟着一串 tab 分隔的 `名=值`
    Done(String),
    /// 它说不行（配置写错了之类）
    Failed(String),
}

/// 实例回的那串 `名=值`（tab 分隔）
pub struct Fields(Vec<(String, String)>);

impl Fields {
    pub fn parse(payload: &str) -> Self {
        Self(
            payload
                .split('\t')
                .filter_map(|field| field.split_once('='))
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        )
    }

    pub fn get(&self, name: &str) -> &str {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value.as_str())
    }

    pub fn pairs(&self) -> &[(String, String)] {
        &self.0
    }
}

/// 连不上实例时的补充说明
pub fn offline_hint(message: &str, hint: &str) -> String {
    format!("{message}\n      {hint}")
}

/// 把一条命令发给正在跑的实例。`Err` = 根本没连上（没有实例在跑）
pub fn ask(command: &str) -> std::result::Result<Reply, String> {
    let path = pliers_wayland::control::socket_path();
    match pliers_wayland::control::send(&path, command) {
        Ok(answer) if answer.starts_with("ERR ") => {
            Ok(Reply::Failed(answer["ERR ".len()..].to_string()))
        }
        Ok(answer) => Ok(Reply::Done(
            answer
                .strip_prefix("OK")
                .unwrap_or(&answer)
                .trim_start_matches('\t')
                .to_string(),
        )),
        Err(e) => Err(format!(
            "无法连接到运行中的 pliers 实例（{}：{e}）\n\
             \x20     请确认输入法已启动，或通过 `--socket` / PLIERS_SOCKET 指定 socket 路径",
            path.display()
        )),
    }
}

/// 把一条命令发给实例、按结果说话。脚本用：出错就退出码 1
pub fn remote(command: &str, hint: &str) -> Result<()> {
    let answer = ask(command).map_err(|error| offline_hint(&error, hint))?;
    match answer {
        Reply::Done(payload) => {
            print_reply(command, &payload);
            Ok(())
        }
        Reply::Failed(message) => {
            eprintln!("{message}");
            std::process::exit(1)
        }
    }
}

/// `pliers mode [chinese|english|toggle] [--quiet]`
pub fn mode_command(args: &ModeArgs) -> Result<()> {
    if let Some(target) = args.target {
        let req = match target {
            ModeTarget::Toggle => {
                if args.quiet {
                    "toggle quiet".to_string()
                } else {
                    "toggle".to_string()
                }
            }
            ModeTarget::Chinese | ModeTarget::English => {
                if args.quiet {
                    format!("mode {} quiet", target.as_str())
                } else {
                    format!("mode {}", target.as_str())
                }
            }
        };
        return remote(&req, "输入法未运行，请先启动 pliers");
    }
    match ask("status") {
        Ok(Reply::Done(payload)) => {
            let fields = Fields::parse(&payload);
            let mode = fields.get("mode");
            if mode.is_empty() {
                return Err("实例未返回当前模式".into());
            }
            println!("{mode}");
            Ok(())
        }
        Ok(Reply::Failed(message)) => {
            eprintln!("{message}");
            std::process::exit(1)
        }
        Err(e) => Err(offline_hint(&e, "输入法未运行，请先启动 pliers").into()),
    }
}

/// `pliers reload`
pub fn reload_command() -> Result<()> {
    remote("reload", "输入法未运行，下次启动将自动加载最新配置")
}

/// 现状：一项一行（标签补齐到 12 列）
pub fn status_lines(fields: &Fields) -> Vec<String> {
    let scheme = match fields.get("kind") {
        "double-pinyin" => format!("双拼（{}）", ui::layout_name(fields.get("layout"))),
        "wubi" => format!("五笔（码表：{}）", fields.get("name")),
        "custom" => {
            let label = fields.get("scheme_label");
            let name = fields.get("name");
            if label.is_empty() || label == name {
                format!("自定义（{name}）")
            } else {
                format!("自定义（{label} / {name}）")
            }
        }
        _ => format!("全拼（整句候选{}）", ui::on_off(fields.get("sentence"))),
    };
    let toggle = fields.get("toggle");
    let mut lines = vec![
        ui::row("方案", scheme),
        ui::row("词库", fields.get("dict").to_string()),
    ];
    let words = fields.get("dict_words");
    if !words.is_empty() && words != "0" {
        let singles = fields.get("dict_singles");
        lines.push(ui::row(
            "词条",
            if singles.is_empty() || singles == "0" {
                format!("{words} 条")
            } else {
                format!(
                    "{words}（单字 {singles} + 词 {}）",
                    words.parse::<i64>().unwrap_or(0) - singles.parse::<i64>().unwrap_or(0)
                )
            },
        ));
    }
    lines.extend([
        ui::row(
            "候选",
            format!(
                "一页 {} 个，池子 {} 个",
                fields.get("candidates"),
                fields.get("pool")
            ),
        ),
        ui::row("用户数据", fields.get("user").to_string()),
        ui::row("英文候选", english_status(fields)),
        ui::row(
            "中英切换",
            if toggle.is_empty() {
                "（没设）".to_string()
            } else {
                toggle.to_string()
            },
        ),
        ui::row("中英提示", ui::on_off(fields.get("indicator")).to_string()),
        ui::row("外观", popup_status(fields)),
        ui::row(
            "模式",
            format!("{}（启动时 {}）", fields.get("mode"), fields.get("start")),
        ),
        ui::row("配置文件", fields.get("config").to_string()),
        ui::row("socket", fields.get("socket").to_string()),
    ]);
    lines
}

fn popup_status(fields: &Fields) -> String {
    let theme = fields.get("popup_theme");
    let effective = fields.get("effective_theme");
    let theme_part = if theme == "auto" && !effective.is_empty() {
        format!("auto（{effective}）")
    } else if theme.is_empty() {
        "auto".to_string()
    } else {
        theme.to_string()
    };
    let layout_part = match fields.get("popup_layout") {
        "vertical" => "竖排",
        _ => "横排",
    };
    let cfg_font = fields.get("popup_font");
    let actual_font = fields.get("popup_font_actual");
    let font_part = if !cfg_font.is_empty() {
        cfg_font.to_string()
    } else if !actual_font.is_empty() {
        format!("{actual_font}（自动）")
    } else {
        "自动".to_string()
    };
    let size = fields.get("popup_font_size");
    if size.is_empty() {
        format!("{theme_part} · {layout_part} · {font_part}")
    } else {
        format!("{theme_part} · {layout_part} · {font_part} {size}px")
    }
}

fn english_status(fields: &Fields) -> String {
    if fields.get("english") == "false" {
        return "关".to_string();
    }
    let limit = fields.get("english_limit");
    let limit = if limit.is_empty() { "—" } else { limit };
    let source = fields.get("english_source");
    let where_from = if source.is_empty() {
        String::new()
    } else {
        format!(" · {source}")
    };
    match fields.get("english_words") {
        "" | "0" => format!("开（一次最多 {limit} 个）{where_from}"),
        words => format!("开（词表 {words} 个词，一次最多 {limit} 个{where_from}）"),
    }
}

/// 一行摘要（`config set` 之后报一句就够了，不用贴整块现状）
pub fn status_summary(fields: &Fields) -> String {
    let scheme = match fields.get("kind") {
        "double-pinyin" => format!("双拼（{}）", ui::layout_name(fields.get("layout"))),
        "wubi" => format!("五笔（码表：{}）", fields.get("name")),
        "custom" => {
            let label = fields.get("scheme_label");
            if label.is_empty() {
                format!("自定义（{}）", fields.get("name"))
            } else {
                label.to_string()
            }
        }
        _ => "全拼".to_string(),
    };
    let mode = fields.get("mode");
    let mode_part = if mode.is_empty() {
        String::new()
    } else {
        format!(" · {mode}模式")
    };
    format!(
        "{scheme} · 一页 {} 个候选{mode_part}",
        fields.get("candidates"),
    )
}

pub fn print_status(fields: &Fields) {
    for line in status_lines(fields) {
        println!("{line}");
    }
}

/// 按命令决定先说一句什么，再把现状贴出来
pub fn print_reply(command: &str, payload: &str) {
    let fields = Fields::parse(payload);
    match command.split(' ').next().unwrap_or("status") {
        "mode" => {
            println!("{}", fields.get("mode"));
            return;
        }
        "toggle" => {
            println!(
                "切到{}",
                match fields.get("mode") {
                    "中" => "中文",
                    "英" => "英文",
                    other => other,
                }
            );
            return;
        }
        "reload" => println!("重新读了配置文件，现在是："),
        "set" | "save" if !fields.get("changed").is_empty() => {
            println!("改好了：{}", fields.get("changed"));
        }
        _ => {}
    }
    print_status(&fields);
}

/// 从配置文件内容算出"现状"字段：没有实例在跑、或者改的就是文件时用它
pub fn fields_from_config(config: &Config) -> Fields {
    let (kind, layout, name, sentence, fuzzy, typo_correct) = match &config.scheme {
        pliers_engine::SchemeConfig::FullPinyin {
            sentence,
            fuzzy,
            typo_correct,
        } => (
            "full-pinyin",
            "",
            "",
            *sentence,
            fuzzy.join(","),
            *typo_correct,
        ),
        pliers_engine::SchemeConfig::DoublePinyin {
            layout,
            sentence,
            fuzzy,
            typo_correct,
            ..
        } => (
            "double-pinyin",
            layout.as_str(),
            "",
            *sentence,
            fuzzy.join(","),
            *typo_correct,
        ),
        pliers_engine::SchemeConfig::Wubi { name, .. } => {
            ("wubi", "", name.as_str(), false, String::new(), false)
        }
        pliers_engine::SchemeConfig::Custom { name } => {
            ("custom", "", name.as_str(), false, String::new(), false)
        }
    };
    let resolved_skin = config.resolve_skin().unwrap_or_default();
    let dict_str = {
        let packs = config.active_pinyin_packs();
        if !packs.is_empty() {
            let names: Vec<String> = packs
                .iter()
                .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
                .collect();
            format!("分类词包（{}）", names.join("、"))
        } else {
            let dict = config.active_dict_path();
            match std::fs::metadata(&dict) {
                Ok(meta) => format!("{}（{}）", dict.display(), ui::human_size(meta.len())),
                Err(_) => format!("{}（未安装）", dict.display()),
            }
        }
    };
    let fields = [
        format!("kind={kind}"),
        format!("layout={layout}"),
        format!("name={name}"),
        format!("sentence={sentence}"),
        format!("fuzzy={fuzzy}"),
        format!("typo_correct={typo_correct}"),
        format!("dict={dict_str}"),
        format!("dict_path={}", config.dict_path().display()),
        format!("wubi_path={}", config.wubi_path().display()),
        format!("dict_packs={}", config.dict.packs.join(",")),
        format!(
            "user={}",
            match std::fs::metadata(config.user_path()) {
                Ok(meta) => format!(
                    "{}（{}）",
                    config.user_path().display(),
                    ui::human_size(meta.len())
                ),
                Err(_) => format!("{}（尚未创建）", config.user_path().display()),
            }
        ),
        format!("user_path={}", config.user_path().display()),
        format!("candidates={}", config.dict.max_candidates),
        format!("pool={}", config.dict.pool_size),
        format!("toggle={}", config.engine.toggle_keys.join(",")),
        format!("shift_tap_ms={}", config.engine.shift_tap_ms),
        format!(
            "auto_english_purpose={}",
            config.engine.auto_english_purpose
        ),
        format!("page_keys={}", config.engine.page_keys.join(",")),
        format!("left_right={}", config.engine.left_right.as_str()),
        format!(
            "start={}",
            match config.engine.start_mode {
                Mode::Chinese => "chinese",
                Mode::English => "english",
            }
        ),
        format!("indicator={}", config.engine.indicator),
        format!("chinese_punctuation={}", config.engine.chinese_punctuation),
        format!("predict={}", config.engine.predict),
        format!("learn={}", config.engine.learn),
        format!("bracket_pick={}", config.engine.bracket_pick),
        format!("quick_pick={}", config.engine.quick_pick),
        format!("aux_code={}", config.engine.aux_code),
        format!("aux_table={}", config.engine.aux_table),
        format!("snippets_path={}", config.engine.snippets),
        format!("auto_space={}", config.engine.auto_space),
        format!("calculator={}", config.engine.calculator),
        format!("quick_symbol={}", config.engine.quick_symbol),
        format!("traditional={}", config.engine.traditional),
        format!("capital_english={}", config.engine.capital_english),
        format!("popup_theme={}", config.popup.theme),
        format!(
            "popup_theme_light={}",
            config.popup.theme_light.as_deref().unwrap_or("")
        ),
        format!(
            "popup_theme_dark={}",
            config.popup.theme_dark.as_deref().unwrap_or("")
        ),
        format!("popup_layout={}", resolved_skin.layout.as_str()),
        format!("popup_font={}", resolved_skin.font.as_deref().unwrap_or("")),
        format!("popup_font_size={}", resolved_skin.font_size),
        format!("popup_show_preedit={}", resolved_skin.show_preedit),
        format!("popup_preedit_pinyin={}", resolved_skin.preedit_pinyin),
        format!("popup_shadow={}", resolved_skin.shadow),
        format!("english={}", config.english.enabled),
        format!("english_limit={}", config.english.limit),
        format!("english_path={}", config.english.path),
        format!("english_extra={}", config.english.extra),
        format!("english_packs={}", config.english.packs.join(",")),
        format!("english_source={}", config.english_path().display()),
        format!("config={}", pliers_engine::config::config_path().display()),
    ];
    Fields::parse(&fields.join("\t"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAYLOAD: &str = concat!(
        "kind=double-pinyin\tlayout=flypy\tname=\tsentence=true\t",
        "dict=/home/dao/.local/share/pliers/pinyin.db（131 MB）\t",
        "dict_path=/home/dao/.local/share/pliers/pinyin.db\t",
        "dict_words=996446\tdict_singles=51855\t",
        "user=/home/dao/.local/share/pliers/user.db（8 KB）\t",
        "user_path=/home/dao/.local/share/pliers/user.db\t",
        "candidates=9\tpool=90\ttoggle=ctrl+space\tstart=chinese\tindicator=true\t",
        "chinese_punctuation=true\tenglish=true\tenglish_limit=5\tenglish_path=\t",
        "english_words=25223\tmode=中\tconfig=/home/dao/.config/pliers/config.toml\t",
        "socket=/run/user/1000/pliers.sock",
    );

    #[test]
    fn 状态按字段渲染成多行() {
        let fields = Fields::parse(PAYLOAD);
        let lines = status_lines(&fields);
        assert_eq!(lines.len(), 12, "一项一行：{lines:?}");
        assert!(lines[0].contains("双拼（小鹤）"), "{:?}", lines[0]);
        assert!(
            lines[1].contains("/home/dao/.local/share"),
            "{:?}",
            lines[1]
        );
        assert!(lines[2].contains("996446"), "{:?}", lines[2]);
        assert!(lines[3].contains("一页 9 个，池子 90 个"), "{:?}", lines[3]);
        assert!(lines[4].contains("user.db"), "{:?}", lines[4]);
        assert!(
            lines[5].contains("开（词表 25223 个词，一次最多 5 个）"),
            "{:?}",
            lines[5]
        );
        assert!(lines[8].contains("auto · 横排 · 自动"), "{:?}", lines[8]);
        assert!(lines[9].contains("中（启动时 chinese）"), "{:?}", lines[9]);
    }

    #[test]
    fn 状态标签按显示宽度对齐() {
        let fields = Fields::parse(PAYLOAD);
        let labels = [
            "方案",
            "词库",
            "词条",
            "候选",
            "用户数据",
            "英文候选",
            "中英切换",
            "中英提示",
            "外观",
            "模式",
            "配置文件",
            "socket",
        ];
        for (line, label) in status_lines(&fields).iter().zip(labels) {
            let prefix = format!("{} ", ui::style(ui::pad(label, 12), "2"));
            assert!(line.starts_with(&prefix), "该以「{prefix}」开头：{line:?}");
            assert!(line.len() > prefix.len(), "每行都该有值：{line:?}");
        }
    }

    #[test]
    fn 全拼和五笔也认得出来() {
        let full = Fields::parse("kind=full-pinyin\tsentence=false");
        assert!(status_lines(&full)[0].contains("全拼（整句候选关）"));
        let wubi = Fields::parse("kind=wubi\tname=wubi");
        assert!(status_lines(&wubi)[0].contains("五笔（码表：wubi）"));
    }

    #[test]
    fn 没设切换键时说清楚() {
        let fields = Fields::parse("kind=full-pinyin\ttoggle=");
        assert!(status_lines(&fields)[5].contains("（没设）"));
    }
}
