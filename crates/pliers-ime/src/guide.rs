//! `pliers guide [主题]`：高级功能速查页面。
//!
//! 把平时最容易忘记的按键技巧、翻页/选词组合、`=` 计算器、`/` 符号与 Emoji 分组表、
//! 动态时间/UUID/ISO、自定义短语模板、简繁切换和常用配置命令浓缩成一屏可读的终端手册。

use pliers_engine::symbols;

use crate::args::Parsed;
use crate::{help, pick, ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// 支持的主题列表（用于帮助文本与补全）
pub const TOPICS: &[&str] = &["all", "keys", "symbols", "tools", "modes"];

pub fn command(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, &[], "guide")?;
    if parsed.help {
        print!("{}", help::subcommand("guide"));
        return Ok(());
    }
    parsed.ensure_max_positional(1, "guide")?;
    let topic = parsed.at(0).unwrap_or("all");
    let text = render(topic)?;
    print!("{text}");
    Ok(())
}

/// 渲染指定主题的高级功能速查文本
pub fn render(topic: &str) -> Result<String> {
    let normalized = topic.trim().to_ascii_lowercase();
    let mut out = String::new();
    match normalized.as_str() {
        "" | "all" | "全部" => {
            out.push_str(&format!(
                "{} {}\n\n",
                ui::bold(format!("pliers {} 高级功能速查", env!("CARGO_PKG_VERSION"))),
                ui::dim("可按主题分块查看：pliers guide keys | symbols | tools | modes")
            ));
            out.push_str(&section_keys());
            out.push('\n');
            out.push_str(&section_tools());
            out.push('\n');
            out.push_str(&section_symbols());
            out.push('\n');
            out.push_str(&section_modes());
        }
        "keys" | "key" | "nav" | "快捷键" | "按键" => {
            out.push_str(&section_keys());
        }
        "symbols" | "symbol" | "sym" | "emoji" | "符号" | "表情" => {
            out.push_str(&section_symbols());
        }
        "tools" | "tool" | "calc" | "snippets" | "snippet" | "工具" | "短语" | "计算器" => {
            out.push_str(&section_tools());
        }
        "modes" | "mode" | "advanced" | "进阶" | "开关" => {
            out.push_str(&section_modes());
        }
        other => {
            return Err(format!(
                "不认识的速查主题 {other:?}（可选：all / keys / symbols / tools / modes）"
            )
            .into());
        }
    }
    Ok(out)
}

fn kv(left: &str, right: &str) -> String {
    format!("  {}  {right}\n", ui::command(pick::pad(left, 26)))
}

fn section_keys() -> String {
    let mut out = String::new();
    out.push_str(&ui::heading("一、按键与翻页/选词配置"));
    out.push('\n');
    for (k, v) in [
        (
            "← / → / Home / End",
            "默认在预编辑编码中移动光标编辑（中间可插字、Backspace 删左、Del 删右）",
        ),
        (
            "Tab / Shift+Tab",
            "默认逐个选择下一个/上一个候选（跨页自动翻页；加入 page_keys 后可整页翻）",
        ),
        (
            "↑ / ↓ / PgUp / PgDn",
            "默认整页上下翻页；从 page_keys 去掉 arrows 后 ↑/↓ 改为上下逐个选词",
        ),
        (
            "Ctrl + 空格",
            "默认切换中英文（可通过 engine.toggle_keys 增加轻按 Shift）",
        ),
        (
            "[ / ]（以词定字）",
            "对多字中文词按 [ 取首字、] 取尾字（如「深邃」+] → 邃；开 bracket 翻页时翻页优先）",
        ),
        (
            "Del（光标在末尾）",
            "删掉自己分段拼出的整句，或清除词库词的个人调频恢复默认权重（绝不删词库词）",
        ),
        (
            "Enter / Esc",
            "Enter 原样提交原始编码（不交给应用）；Esc 取消本次组词",
        ),
    ] {
        out.push_str(&kv(k, v));
    }

    out.push_str(&format!("\n  {}\n", ui::bold("常用翻页 / 选词配置方案：")));
    for (cmd, desc) in [
        (
            "pliers config set engine.page_keys arrows,page",
            "默认：↑/↓ + PgUp/Dn 整页翻页，Tab/Shift+Tab 逐个选词，←/→ 改编码光标",
        ),
        (
            "pliers config set engine.page_keys arrows,page,tab",
            "Tab 翻页模式：Tab/Shift+Tab 也整页翻页，配合数字键 1–9 选词",
        ),
        (
            "pliers config set engine.page_keys page,tab",
            "竖排推荐：↑/↓ 上下逐个选词，Tab + PgUp/Dn 翻页",
        ),
        (
            "pliers config set engine.left_right candidate",
            "传统横排：←/→ 改为左右逐个选词（切回 cursor 恢复光标编辑）",
        ),
        (
            "pliers config set engine.page_keys arrows,page,minus_equal",
            "额外启用 - / = 翻页（或把 minus_equal 换成 bracket 启用 [/]）",
        ),
    ] {
        out.push_str(&format!(
            "    {}\n      {}\n",
            ui::command(cmd),
            ui::dim(desc)
        ));
    }
    out
}

fn section_tools() -> String {
    let mut out = String::new();
    out.push_str(&ui::heading("二、快捷计算器、动态时间与自定义短语"));
    out.push('\n');

    out.push_str(&format!(
        "  {}\n",
        ui::bold("1) 内联计算器 & 中文金额大写（`=` 触发，engine.calculator = true）")
    ));
    for (k, v) in [
        (
            "=128*36",
            "→ 4608 · 128*36=4608 · 肆仟陆佰零捌元整 · 四千六百零八",
        ),
        (
            "=(199+299)*0.8",
            "→ 398.4 · 支持 + - * / % ^ (...) 与小键盘，单页 Tab 切大写金额",
        ),
        ("= + 空格", "只打一个等号直接输出 `=`，不影响正常使用"),
    ] {
        out.push_str(&kv(k, v));
    }

    out.push_str(&format!(
        "\n  {}\n",
        ui::bold("2) 内置动态时间 / UUID / ISO（永远排次位，不抢第 1 位，不入库）")
    ));
    for (k, v) in [
        ("时间 / time", "HH:MM:SS · YYYY-MM-DD HH:MM:SS"),
        ("现在 / now / datetime", "YYYY-MM-DD HH:MM:SS · HH:MM"),
        (
            "日期 / 今天 / date / today",
            "YYYY-MM-DD · YYYY年MM月DD日（同样支持 明天/tomorrow、昨天/yesterday）",
        ),
        ("星期 / 周几 / week", "星期X · 周X"),
        ("时间戳 / timestamp", "当前 Unix 秒时间戳"),
        (
            "iso / uuid",
            "本地时区 ISO 8601 时间 / 随机 RFC 4122 UUID v4",
        ),
    ] {
        out.push_str(&kv(k, v));
    }

    out.push_str(&format!(
        "\n  {}\n",
        ui::bold("3) 自定义短语（~/.config/pliers/snippets.toml 或 config.toml 的 [snippets]）")
    ));
    out.push_str(&format!(
        "    {}\n    {}\n    {}\n    {}\n",
        ui::dim("mail = \"alice@example.com\"          # 有常规词时排第 2 位"),
        ui::dim("shrug = \"¯\\\\_(ツ)_/¯\"               # 无常规词时直接排第 1 位"),
        ui::dim("todo = \"TODO({date}): \"             # 支持 {date} {time} {datetime} {iso} {timestamp} {uuid}"),
        ui::dim("\"邮箱\" = [\"a@b.com\", \"c@d.com\"]     # 中文触发词加引号，改完保存自动热重载"),
    ));
    out
}

fn section_symbols() -> String {
    let mut out = String::new();
    out.push_str(&ui::heading(
        "三、`/` 快捷特殊符号与彩绘 Emoji 面板（engine.quick_symbol = true）",
    ));
    out.push('\n');

    let defaults_preview: String = symbols::quick_defaults()
        .iter()
        .take(10)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    out.push_str(&kv(
        "/",
        &format!("常用速选：{defaults_preview} …（空格直接输出 `/`）"),
    ));

    for group in symbols::groups() {
        let triggers = group
            .aliases
            .iter()
            .take(2)
            .map(|a| format!("/{a}"))
            .collect::<Vec<_>>()
            .join("  ");
        let preview = group
            .items
            .iter()
            .take(12)
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        let suffix = if group.items.len() > 12 { " …" } else { "" };
        out.push_str(&kv(
            &format!("{} ({triggers})", group.name),
            &format!("{preview}{suffix}"),
        ));
    }

    out.push_str(&format!(
        "\n  {}\n",
        ui::dim("提示：支持前缀匹配（如 /arr → 箭头）；打 Unix 路径（如 /etc/nixos/flake.nix）自动转路径原文，数字不误触选词。")
    ));
    out
}

fn section_modes() -> String {
    let mut out = String::new();
    out.push_str(&ui::heading("四、进阶模式与常用开关"));
    out.push('\n');
    for (k, v) in [
        (
            "离线简繁切换",
            "pliers config set engine.traditional true（或托盘右键勾选「繁体输出」，与简体共享词频）",
        ),
        (
            "中英文自动加空格",
            "pliers config set engine.auto_space true（盘古之白，默认关闭，也可在托盘切换）",
        ),
        (
            "首字母大写自动英文",
            "pliers config set engine.capital_english true（中文模式下直接敲 Hello/NixOS，默认关）",
        ),
        (
            "长句多档逐词分段",
            "默认开启（最多 16 音节、4 档前缀词）：选前半段上屏，剩余编码自动保留继续选",
        ),
        (
            "彩绘 Emoji 词包",
            "pliers dict install cn-emoji（支持全拼/双拼/英文关键词直接出彩绘 Emoji）",
        ),
        (
            "隐私模式 & 清理",
            "pliers config set engine.learn false；或 pliers user stats / prune / clear",
        ),
        (
            "交互词库与配置",
            "pliers dict（交互勾选下载/启停词包）· pliers config（全配置面板）",
        ),
    ] {
        out.push_str(&kv(k, v));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 各速查主题正常渲染且包含核心内容() {
        let all = render("all").unwrap();
        assert!(all.contains("以词定字"), "{all}");
        assert!(all.contains("engine.page_keys"), "{all}");
        assert!(all.contains("engine.left_right"), "{all}");
        assert!(all.contains("=128*36"), "{all}");
        assert!(all.contains("/bq"), "{all}");
        assert!(all.contains("snippets.toml"), "{all}");
        assert!(all.contains("engine.traditional"), "{all}");

        for topic in ["keys", "symbols", "emoji", "tools", "modes"] {
            assert!(!render(topic).unwrap().is_empty(), "{topic}");
        }
        assert!(render("nosuch").is_err());
    }
}
