//! 全拼模糊音规则（双向互通，如 `zh=z`、`in=ing`、`l=n`）。

/// 全拼模糊音规则（双向互通，如 `zh=z`、`in=ing`、`l=n`）。
#[derive(Debug, Clone, Default)]
pub struct FuzzyRules {
    /// 声母模糊对（如 `("zh", "z")`）
    initials: Vec<(String, String)>,
    /// 韵母模糊对（如 `("in", "ing")`）
    finals: Vec<(String, String)>,
}

impl FuzzyRules {
    pub fn parse(specs: &[String]) -> Result<Self, String> {
        let mut out = Self::default();
        for raw in specs {
            let trimmed = raw.trim().to_ascii_lowercase();
            if trimmed.is_empty() {
                continue;
            }
            let Some((a, b)) = trimmed.split_once('=') else {
                return Err(format!(
                    "模糊音规则格式不对 {raw:?}（应写成 `a=b`，例如 `zh=z`、`in=ing`）"
                ));
            };
            let (a, b) = (a.trim(), b.trim());
            if a.is_empty() || b.is_empty() || a == b {
                return Err(format!("模糊音规则无效 {raw:?}"));
            }
            match (a, b) {
                ("zh" | "z", "zh" | "z")
                | ("ch" | "c", "ch" | "c")
                | ("sh" | "s", "sh" | "s")
                | ("l" | "n", "l" | "n")
                | ("f" | "h", "f" | "h")
                | ("r" | "l", "r" | "l")
                | ("k" | "g", "k" | "g") => out.initials.push((a.to_string(), b.to_string())),
                ("an" | "ang", "an" | "ang")
                | ("en" | "eng", "en" | "eng")
                | ("in" | "ing", "in" | "ing")
                | ("ian" | "iang", "ian" | "iang")
                | ("uan" | "uang", "uan" | "uang") => {
                    out.finals.push((a.to_string(), b.to_string()))
                }
                _ => {
                    return Err(format!(
                        "暂不支持的模糊音规则 {raw:?}（支持：zh=z / ch=c / sh=s / l=n / f=h / r=l / an=ang / en=eng / in=ing / ian=iang / uan=uang）"
                    ));
                }
            }
        }
        Ok(out)
    }

    pub fn is_empty(&self) -> bool {
        self.initials.is_empty() && self.finals.is_empty()
    }

    /// 单个音节按模糊音规则展开（含自身，去重，结果只保留合法音节）
    fn expand_syllable(&self, syl: &str, valid: &std::collections::HashSet<String>) -> Vec<String> {
        let mut variants = vec![syl.to_string()];
        // 1. 声母替换
        for (a, b) in &self.initials {
            let snapshot = variants.clone();
            for cur in snapshot {
                if let Some(rest) = cur.strip_prefix(a.as_str()) {
                    let cand = format!("{b}{rest}");
                    if valid.contains(&cand) && !variants.contains(&cand) {
                        variants.push(cand);
                    }
                } else if let Some(rest) = cur.strip_prefix(b.as_str()) {
                    let cand = format!("{a}{rest}");
                    if valid.contains(&cand) && !variants.contains(&cand) {
                        variants.push(cand);
                    }
                }
            }
        }
        // 2. 韵母替换
        for (a, b) in &self.finals {
            let snapshot = variants.clone();
            for cur in snapshot {
                if let Some(stem) = cur.strip_suffix(a.as_str()) {
                    let cand = format!("{stem}{b}");
                    if valid.contains(&cand) && !variants.contains(&cand) {
                        variants.push(cand);
                    }
                } else if let Some(stem) = cur.strip_suffix(b.as_str()) {
                    let cand = format!("{stem}{a}");
                    if valid.contains(&cand) && !variants.contains(&cand) {
                        variants.push(cand);
                    }
                }
            }
        }
        variants
    }

    /// 把一串音节按模糊音展开成最多 `max_out` 种组合（优先原音节，防止组合爆炸）
    pub(super) fn expand_sequence(
        &self,
        seq: &[String],
        valid: &std::collections::HashSet<String>,
        max_out: usize,
    ) -> Vec<Vec<String>> {
        if self.is_empty() || seq.is_empty() {
            return vec![seq.to_vec()];
        }
        let mut acc: Vec<Vec<String>> = vec![Vec::with_capacity(seq.len())];
        for syl in seq {
            let alts = self.expand_syllable(syl, valid);
            let mut next = Vec::new();
            for prefix in &acc {
                for alt in &alts {
                    let mut item = prefix.clone();
                    item.push(alt.clone());
                    next.push(item);
                    if next.len() >= max_out {
                        break;
                    }
                }
                if next.len() >= max_out {
                    break;
                }
            }
            acc = next;
        }
        acc
    }
}
