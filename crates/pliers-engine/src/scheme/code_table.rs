//! 码表方案（五笔 / 郑码 / 仓颉 / 自定义符号与短语输入法）。

use super::Scheme;
use crate::Candidate;
use crate::dict::Dict;

/// 码表方案选项（默认与旧 `CodeTable::new` 行为完全一致）
#[derive(Debug, Clone)]
pub struct TableOptions {
    pub label: Option<String>,
    /// 允许进组词的字符集合（空表示默认 a-z）
    pub alphabet: Option<String>,
    pub prefix_match: bool,
    pub max_code_len: Option<usize>,
    pub auto_commit: bool,
    pub allow_english: bool,
    /// 可选的内存码表词条：`(码, 词, 权重)`（来自内联 `[entries]` 或纯文本码表）
    pub memory_entries: Vec<(String, String, i64)>,
}

impl Default for TableOptions {
    fn default() -> Self {
        Self {
            label: None,
            alphabet: None,
            prefix_match: true,
            max_code_len: None,
            auto_commit: false,
            allow_english: false,
            memory_entries: Vec::new(),
        }
    }
}

/// 码表方案：键本身就是码，支持 SQLite 词库与内存码表（纯文本/内联 TOML）混合查询。
pub struct CodeTable {
    name: String,
    label: String,
    alphabet: Option<Vec<char>>,
    prefix_match: bool,
    max_code_len: Option<usize>,
    auto_commit: bool,
    allow_english: bool,
    /// 内存词条（按 `(code, text, weight)` 存，精确与前缀都很快）
    memory_entries: Vec<(String, String, i64)>,
}

impl CodeTable {
    pub fn new(name: &str) -> Self {
        Self::with_options(name, TableOptions::default())
    }

    pub fn with_options(name: &str, opts: TableOptions) -> Self {
        let alphabet = opts
            .alphabet
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().collect());
        Self {
            name: name.to_string(),
            label: opts.label.unwrap_or_else(|| name.to_string()),
            alphabet,
            prefix_match: opts.prefix_match,
            max_code_len: opts.max_code_len,
            auto_commit: opts.auto_commit,
            allow_english: opts.allow_english,
            memory_entries: opts.memory_entries,
        }
    }
}

impl Scheme for CodeTable {
    fn name(&self) -> &str {
        &self.name
    }

    fn label(&self) -> String {
        self.label.clone()
    }

    fn accepts(&self, ch: char) -> bool {
        match &self.alphabet {
            Some(chars) => chars.contains(&ch),
            None => ch.is_ascii_lowercase(),
        }
    }

    fn auto_commit_len(&self) -> Option<usize> {
        if self.auto_commit {
            self.max_code_len.filter(|&n| n > 0)
        } else {
            None
        }
    }

    fn looks_pinyin(&self, _input: &str) -> bool {
        // 默认不掺英文候选；允许用户显式在自定义码表里开启 allow_english
        !self.allow_english
    }

    fn candidates(&self, dict: &Dict, input: &str, limit: usize) -> Vec<Candidate> {
        // 1. 收集精确命中（内存词条 + SQLite 词库）
        let mut exact_scored: Vec<(String, i64, String)> = dict
            .exact(&self.name, input, limit)
            .into_iter()
            .map(|(text, score)| (text, score, input.to_string()))
            .collect();
        if !self.memory_entries.is_empty() {
            for (code, text, weight) in &self.memory_entries {
                if code == input {
                    let count = dict
                        .boost_count_for(code, text)
                        .min(crate::dict::USER_BOOST_CAP);
                    exact_scored.push((
                        text.clone(),
                        weight.saturating_add(count * crate::dict::USER_BOOST),
                        code.clone(),
                    ));
                }
            }
        }
        exact_scored.sort_by_key(|(_, score, _)| std::cmp::Reverse(*score));

        let mut out: Vec<(String, String)> = Vec::new();
        for (text, _, code) in exact_scored {
            if !out.iter().any(|(old, _)| old == &text) {
                out.push((text, code));
                if out.len() >= limit {
                    break;
                }
            }
        }

        // 2. 前缀命中（开启 prefix_match 且还没凑满 limit）
        if self.prefix_match && out.len() < limit {
            let mut prefix_scored: Vec<(String, i64, String)> =
                dict.prefix_with_code(&self.name, input, limit);
            if !self.memory_entries.is_empty() {
                for (code, text, weight) in &self.memory_entries {
                    if code != input && code.starts_with(input) {
                        let count = dict
                            .boost_count_for(code, text)
                            .min(crate::dict::USER_BOOST_CAP);
                        prefix_scored.push((
                            text.clone(),
                            weight.saturating_add(count * crate::dict::USER_BOOST),
                            code.clone(),
                        ));
                    }
                }
            }
            prefix_scored.sort_by_key(|(_, score, _)| std::cmp::Reverse(*score));
            for (text, _, code) in prefix_scored {
                if !out.iter().any(|(old, _)| old == &text) {
                    out.push((text, code));
                    if out.len() >= limit {
                        break;
                    }
                }
            }
        }

        // 码表方案没有"分段"这回事：码就是码，一次打完
        out.into_iter()
            .map(|(text, code)| Candidate::whole(text, input).from_dict().with_code(code))
            .collect()
    }
}
