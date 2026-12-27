//! 终端排版小工具：颜色、中文对齐（基于 `unicode-width`）、人类可读大小与拼写建议。

use std::io::IsTerminal;
use std::path::Path;

use unicode_width::UnicodeWidthStr;

/// stdout 是否应该带 ANSI 颜色：遵守 `NO_COLOR`，尊重 `CLICOLOR_FORCE`，默认仅在终端着色
pub fn color_enabled() -> bool {
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if std::env::var("CLICOLOR_FORCE").is_ok_and(|v| !v.is_empty() && v != "0") {
        return true;
    }
    std::io::stdout().is_terminal()
}

/// stdout 和 stdin 是否都是交互终端
pub fn is_interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// 按需包一层 ANSI SGR 样式
pub fn style(text: impl AsRef<str>, sgr: &str) -> String {
    let text = text.as_ref();
    if color_enabled() {
        format!("\x1b[{sgr}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn bold(text: impl AsRef<str>) -> String {
    style(text, "1")
}

pub fn dim(text: impl AsRef<str>) -> String {
    style(text, "2")
}

pub fn good(text: impl AsRef<str>) -> String {
    style(text, "32")
}

pub fn warn(text: impl AsRef<str>) -> String {
    style(text, "33")
}

pub fn bad(text: impl AsRef<str>) -> String {
    style(text, "31")
}

pub fn command(text: impl AsRef<str>) -> String {
    style(text, "36")
}

/// 区块小标题：`▌ 标题`
pub fn heading(title: impl AsRef<str>) -> String {
    format!("{} {}", style("▌", "36"), bold(title))
}

/// 字符串终端显示宽度（基于 `unicode-width`）
pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// 补空格到指定显示宽度
pub fn pad(text: &str, target: usize) -> String {
    let mut out = text.to_string();
    let current = width(text);
    if current < target {
        out.extend(std::iter::repeat_n(' ', target - current));
    }
    out
}

/// 键值对齐行：左列固定 12 列宽（支持中文宽字符），右列跟值
pub fn row(label: &str, value: impl std::fmt::Display) -> String {
    format!("{}  {value}", dim(pad(label, 12)))
}

/// 缩进的补充说明行
pub fn note(text: impl AsRef<str>) -> String {
    format!("              {}", dim(text))
}

/// 字节数 → 人类可读大小
pub fn human_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{} MB", bytes / MB)
    } else if bytes >= KB {
        format!("{} KB", bytes / KB)
    } else {
        format!("{bytes} B")
    }
}

/// 文件大小（不存在返回 None）
pub fn size(path: &Path) -> Option<String> {
    Some(human_size(std::fs::metadata(path).ok()?.len()))
}

/// 布尔字符串转中文「开」/「关」
pub fn on_off(raw: &str) -> &'static str {
    match raw {
        "true" => "开",
        "false" => "关",
        _ => "—",
    }
}

/// 双拼键位英文名转中文名
pub fn layout_name(layout: &str) -> &str {
    match layout {
        "natural" => "自然码",
        "flypy" => "小鹤",
        "mspy" => "微软",
        other => other,
    }
}

/// Damerau-Levenshtein 拼写建议（用于配置键/皮肤名/方案名纠错）
pub fn suggest<'a>(input: &str, candidates: &[&'a str], max_distance: usize) -> Option<&'a str> {
    let input = input.to_ascii_lowercase();
    let mut best: Option<(&'a str, usize)> = None;
    for &candidate in candidates {
        let dist = edit_distance(&input, &candidate.to_ascii_lowercase());
        if dist <= max_distance && best.is_none_or(|(_, d)| dist < d) {
            best = Some((candidate, dist));
        }
    }
    best.map(|(word, _)| word)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (m, n) = (a.len(), b.len());
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for (i, row) in dp.iter_mut().enumerate().take(m + 1) {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate().take(n + 1) {
        *cell = j;
    }
    for i in 1..=m {
        for j in 1..=n {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut val = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                val = val.min(dp[i - 2][j - 2] + 1);
            }
            dp[i][j] = val;
        }
    }
    dp[m][n]
}

/// 取消操作时的统一错误提示
pub fn cancelled() -> Box<dyn std::error::Error> {
    "已取消（什么都没改）".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 大小格式化不含零_mb() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(60 * 1024), "60 KB");
        assert_eq!(human_size(27 * 1024 * 1024), "27 MB");
        assert_eq!(human_size(2 * 1024 * 1024 * 1024), "2.0 GB");
    }

    #[test]
    fn 拼写建议认相邻互换() {
        let keys = ["scheme.kind", "popup.theme", "dict.packs"];
        assert_eq!(suggest("scheme.kidn", &keys, 2), Some("scheme.kind"));
        assert_eq!(suggest("poppu.theme", &keys, 2), Some("popup.theme"));
        assert_eq!(suggest("zzzzzz", &keys, 2), None);
    }

    #[test]
    fn 中文宽度对齐准确() {
        assert_eq!(width("中文"), 4);
        assert_eq!(width(&pad("中文", 8)), 8);
    }
}
