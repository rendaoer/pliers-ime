//! 终端输出、配色、对齐与 JSON 输出工具。
//!
//! 所有命令共用同一套排版：标签补齐到 12 列（中文按两列算）、暗色标签、
//! 尊重 `NO_COLOR` 和非终端重定向。

use std::io::{self, IsTerminal};
use std::path::Path;

use crate::pick;

/// 要不要上色：不是终端、或者设了 `NO_COLOR`，就输出纯文本
pub fn colors() -> bool {
    std::env::var_os("NO_COLOR").is_none() && io::stdout().is_terminal()
}

/// ANSI 上色（`code` 比如 `1` 加粗、`2` 变暗、`1;36` 亮青）
pub fn style(text: &str, code: &str) -> String {
    if colors() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// 现状里的一行：标签补齐到 12 列（中文按两列算），值跟在后面。
/// 标签在终端里是暗色 —— 眼睛先看到值，标签只是说明
pub fn row(label: &str, value: impl std::fmt::Display) -> String {
    format!("{} {value}", style(&pick::pad(label, 12), "2"))
}

/// 续行：不写标签，缩进到值那一列
pub fn note(text: impl std::fmt::Display) -> String {
    format!("{}{text}", " ".repeat(13))
}

/// 加粗（标题、命令名）
pub fn bold(text: impl std::fmt::Display) -> String {
    style(&text.to_string(), "1")
}

/// 暗色（次要信息、提示）
pub fn dim(text: impl std::fmt::Display) -> String {
    style(&text.to_string(), "2")
}

/// 绿色（成功、能用）
pub fn good(text: impl std::fmt::Display) -> String {
    style(&text.to_string(), "32")
}

/// 黄色（警告、还没装但能凑合）
pub fn warn(text: impl std::fmt::Display) -> String {
    style(&text.to_string(), "33")
}

/// 红色（错误、不能用）
pub fn bad(text: impl std::fmt::Display) -> String {
    style(&text.to_string(), "31")
}

/// 亮青（命令、可点的东西）
pub fn command(text: impl std::fmt::Display) -> String {
    style(&text.to_string(), "1;36")
}

/// 一小节标题：`▌ 字典`
pub fn heading(text: impl std::fmt::Display) -> String {
    format!("{} {}", style("▌", "36"), bold(text))
}

/// 人看的文件大小
pub fn human_size(len: u64) -> String {
    if len >= 1024 * 1024 {
        format!("{} MB", len / 1024 / 1024)
    } else {
        format!("{} KB", len.max(1024) / 1024)
    }
}

/// 文件多大（小文件也别显示成 0 MB）；读不到（还没建）就是 None
pub fn size(path: &Path) -> Option<String> {
    let len = std::fs::metadata(path).ok()?.len();
    Some(human_size(len))
}

pub fn on_off(value: &str) -> &'static str {
    if value == "true" { "开" } else { "关" }
}

pub fn layout_name(layout: &str) -> &'static str {
    match layout {
        "flypy" => "小鹤",
        "mspy" => "微软",
        "none" => "自定义",
        "" => "—",
        _ => "自然码",
    }
}

/// 字符串的 JSON 字面量（带双引号、按 RFC 8259 转义）。
/// 不为这点需求引入 `serde_json`，十来行够稳也零依赖
pub fn json_str(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 拼一个缩进整齐的 JSON 对象（值已经是合法的 JSON 片段）
pub fn json_object(fields: &[(&str, String)]) -> String {
    if fields.is_empty() {
        return "{}".to_string();
    }
    let mut out = String::from("{\n");
    for (idx, (key, val)) in fields.iter().enumerate() {
        out.push_str("  ");
        out.push_str(&json_str(key));
        out.push_str(": ");
        // 多行嵌套值顺带缩进两格
        let indented = val.replace('\n', "\n  ");
        out.push_str(&indented);
        if idx + 1 < fields.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push('}');
    out
}

/// 拼一个 JSON 数组（元素已经是合法的 JSON 片段）
pub fn json_array(items: &[String]) -> String {
    if items.is_empty() {
        return "[]".to_string();
    }
    let mut out = String::from("[\n");
    for (idx, item) in items.iter().enumerate() {
        out.push_str("  ");
        out.push_str(&item.replace('\n', "\n  "));
        if idx + 1 < items.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push(']');
    out
}

/// 编辑距离（Damerau-Levenshtein：插入/删除/替换/相邻互换各算 1）
pub fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate().take(a.len() + 1) {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate().take(b.len() + 1) {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// 从候选集里挑最像的一个（用于「你是不是想输 xxx」）
pub fn suggest<'a>(typed: &str, candidates: &[&'a str], max_dist: usize) -> Option<&'a str> {
    candidates
        .iter()
        .map(|candidate| (edit_distance(typed, candidate), *candidate))
        .filter(|(dist, candidate)| *dist <= max_dist && *dist < candidate.len())
        .min_by_key(|(dist, _)| *dist)
        .map(|(_, candidate)| candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_转义正确() {
        assert_eq!(json_str("你好"), "\"你好\"");
        assert_eq!(json_str("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
        assert_eq!(json_str("\x07"), "\"\\u0007\"");
    }

    #[test]
    fn json_对象和数组格式化() {
        let obj = json_object(&[("a", json_str("x")), ("b", "42".into())]);
        assert!(obj.contains("\"a\": \"x\""));
        assert!(obj.contains("\"b\": 42"));
        assert_eq!(json_object(&[]), "{}");
        assert_eq!(json_array(&[]), "[]");
    }

    #[test]
    fn 大小格式化不含零_mb() {
        assert_eq!(human_size(10), "1 KB");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5 MB");
    }

    #[test]
    fn 拼写建议认相邻互换() {
        let verbs = ["status", "fetch", "doctor", "lookup"];
        assert_eq!(suggest("stauts", &verbs, 2), Some("status"));
        assert_eq!(suggest("fecth", &verbs, 2), Some("fetch"));
        assert_eq!(suggest("docter", &verbs, 2), Some("doctor"));
        assert_eq!(suggest("bogus", &verbs, 2), None);
    }
}
