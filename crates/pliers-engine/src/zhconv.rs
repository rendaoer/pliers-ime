//! 离线轻量简体 → 繁体转换（OpenCC `s2t` 风格，零外部依赖）。
//!
//! 采用「词组最长前缀优先匹配 + 单字 O(1) 查表」：
//! - 词组表优先解决常见一简对多繁歧义（如 `后面→後面` / `皇后→皇后`、`头发→頭髮` / `发现→發現`、`里面→裡面` / `里程→里程`、`干净→乾淨` / `干活→幹活`、`历史→歷史` / `日历→日曆` 等）；
//! - 单字表覆盖现代汉语常用简化字；
//! - 仅在首次调用时一次性构建静态内存表，后续零分配查表开销极低。

use std::collections::HashMap;
use std::sync::OnceLock;

const RAW_TABLE: &str = include_str!("../data/s2t.tsv");

struct ZhConvTable {
    /// 词组表：按原简体串精确查表（最大词组字符数 `max_phrase_chars`）
    phrases: HashMap<&'static str, &'static str>,
    max_phrase_chars: usize,
    /// 单字表
    chars: HashMap<char, char>,
}

fn table() -> &'static ZhConvTable {
    static TABLE: OnceLock<ZhConvTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut phrases = HashMap::new();
        let mut chars = HashMap::new();
        let mut max_phrase_chars = 0usize;

        for line in RAW_TABLE.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((simp, trad)) = line.split_once('\t') else {
                continue;
            };
            let simp_chars = simp.chars().count();
            if simp_chars == 1 && trad.chars().count() == 1 {
                let s = simp.chars().next().unwrap();
                let t = trad.chars().next().unwrap();
                if s != t {
                    chars.entry(s).or_insert(t);
                }
            } else if simp_chars >= 2 {
                max_phrase_chars = max_phrase_chars.max(simp_chars);
                phrases.entry(simp).or_insert(trad);
            }
        }

        ZhConvTable {
            phrases,
            max_phrase_chars,
            chars,
        }
    })
}

/// 将简体中文字符串转为标准繁体中文（ASCII、英文、数字、Emoji 保持原样）
pub fn to_traditional(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    let tbl = table();
    let char_indices: Vec<(usize, char)> = text.char_indices().collect();
    let total = char_indices.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;

    while i < total {
        let start_byte = char_indices[i].0;
        let max_len = tbl.max_phrase_chars.min(total - i);
        let mut matched_len = 0usize;

        if max_len >= 2 {
            for len in (2..=max_len).rev() {
                let end_byte = if i + len < total {
                    char_indices[i + len].0
                } else {
                    text.len()
                };
                let slice = &text[start_byte..end_byte];
                if let Some(&trad) = tbl.phrases.get(slice) {
                    out.push_str(trad);
                    matched_len = len;
                    break;
                }
            }
        }

        if matched_len > 0 {
            i += matched_len;
        } else {
            let ch = char_indices[i].1;
            out.push(tbl.chars.get(&ch).copied().unwrap_or(ch));
            i += 1;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 常用简繁与一简多繁词组转换准确() {
        assert_eq!(to_traditional("中文输入法设置与词库"), "中文輸入法設置與詞庫");
        assert_eq!(to_traditional("后面和皇后"), "後面和皇后");
        assert_eq!(to_traditional("头发和发现"), "頭髮和發現");
        assert_eq!(to_traditional("家里和里程碑"), "家裡和里程碑");
        assert_eq!(to_traditional("干净地干活"), "乾淨地幹活");
        assert_eq!(to_traditional("历史日历"), "歷史日曆");
        assert_eq!(to_traditional("手表和表示"), "手錶和表示");
        assert_eq!(to_traditional("复杂复习恢复回复"), "複雜複習恢復回覆");
        // ASCII 与 Emoji 原样保留
        assert_eq!(to_traditional("NixOS 100% 👍"), "NixOS 100% 👍");
    }
}
