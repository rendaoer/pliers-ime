//! `pliers guide [主题]`：高级功能速查页面。

use pliers_engine::symbols;

use crate::cli::GuideArgs;
use crate::ui;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn command(args: &GuideArgs) -> Result<()> {
    let text = render(&args.topic)?;
    print!("{text}");
    Ok(())
}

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
    format!("  {}  {right}\n", ui::command(ui::pad(left, 26)))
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
            "Ctrl + 空格 / Shift",
            "默认 Ctrl+空格切中英（toggle_keys 支持 shift/lshift/rshift，shift_tap_ms 防误触）",
        ),
        (
            "; / '（快选第 2/3 词）",
            "开启 engine.quick_pick 后组词中 ; 选第 2、' 选第 3，手不离主行（非组词仍出标点）",
        ),
        (
            "` + 形码（辅助码筛字）",
            "开启 engine.aux_code 后组词中按反引号 ` + 1~2 位小鹤形码精准筛单字（如 ni`r → 你）",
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
        "三、`/` 快捷符号、动态命令与 `/单词` 补全面板（engine.quick_symbol = true）",
    ));
    out.push('\n');

    let defaults_preview = symbols::quick_defaults().join(" ");
    out.push_str(&kv(
        "/  或  //",
        &format!("`/` 空格直接出斜杠，紧跟 {defaults_preview} 与可下钻分类菜单；`//` 展开完整目录"),
    ));
    out.push_str(&kv(
        "/pi  /alpha  /check  /rmb",
        "单符号直达：π · α · ✓ · ¥ · ★ · ∞ · © · ™ 等（无需死记分组代码）",
    ));
    out.push_str(&kv(
        "/time /date /ts /iso /uuid",
        "动态命令：实时输出时间/日期/星期/时间戳/ISO 8601/UUID v4（也支持 /sj /rq /xq）",
    ));
    out.push_str(&kv(
        "/com  /pl  /sw  /gr",
        "`/单词` 补全：内置高频 Agent/CLI 命令（/compact /plan /swarm /grill-me）+ 英文词表，记住常用项",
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
        ui::dim("提示：支持模糊匹配与单字符纠错（如 /emjoi、/arw、/grk）；选中分类项自动下钻展开；打路径（/etc/nixos/flake.nix）自动转原文。")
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
            "pliers config set engine.auto_space true（盘古之白，默认关闭）",
        ),
        (
            "地址栏/终端自动英文",
            "engine.auto_english_purpose = true（默认开启，进入 URL/邮箱/终端框临时切英，离开恢复）",
        ),
        (
            "首字母大写自动英文",
            "pliers config set engine.capital_english true（中文模式下直接敲 Hello/NixOS，默认关）",
        ),
        (
            "分号快选 & 反引号辅助码",
            "engine.quick_pick = true（;/' 选第 2/3 词）；engine.aux_code = true（`+形码，支持 ~/.config/pliers/aux.txt）",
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
            "隐私模式 & 备份迁移",
            "pliers config set engine.learn false；pliers user export/import 跨设备无损合并备份",
        ),
        (
            "一站式多标签管理面板",
            "pliers config / dict / skin / scheme / user 任一入口打开后，按 Tab 或 1–5 无缝切页",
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
