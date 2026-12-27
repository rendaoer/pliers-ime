//! 输入方案：把"用户敲的一串键"翻译成"要查哪些拼音码"。
//!
//! 一个输入法方案要回答三个问题，[`Scheme`] trait 就是这三个：
//!
//! 1. 哪些键算组词（[`Scheme::accepts`]）
//! 2. 这些键对应哪些**完整的码**（查库用）
//! 3. 要不要给这些码的查询结果重新排序
//!
//! 现在有三套：
//!
//! | 方案 | 键 → 码 | 说明 |
//! | --- | --- | --- |
//! | [`FullPinyin`] | `nihao` → `ni hao` | 全拼，靠 [`crate::pinyin::Segmenter`] 切音节 |
//! | [`DoublePinyin`] | `nihc` → `ni hao` | 双拼，两键一音节，解出来还是全拼 |
//! | [`Table`] | `wqiy` → `wqiy` | 码表（五笔这类），键本身就是码 |
//!
//! 加新方案（比如郑码、仓颉、注音）就是实现这个 trait，别的都不用动 ——
//! 词库那张表本来就有 `scheme` 字段，一套方案一个名字。

use std::collections::{BTreeMap, HashMap};

use crate::Candidate;
use crate::dict::Dict;
use crate::pinyin::Segmenter;
use crate::sentence;

/// 输入方案
pub trait Scheme {
    /// 查库用的名字（`word.scheme` 字段）
    fn name(&self) -> &str;

    /// 给人看的名字（状态栏、托盘、CLI 展示用）
    fn label(&self) -> String {
        self.name().to_string()
    }

    /// 这个字符能进组词 buffer 吗（一般都只收小写字母；微软双拼还要收 `;`；自定义码表按 alphabet 定）
    fn accepts(&self, ch: char) -> bool {
        ch.is_ascii_lowercase()
    }

    /// 已经进入组词状态后，额外允许进入 buffer 的字符（全拼支持 `'` 显式隔音，如 `xi'an` → 西安）
    fn accepts_in_composing(&self, ch: char) -> bool {
        self.accepts(ch)
    }

    /// 满码自动上屏长度（仅码表方案开启 `auto_commit` 时返回 `Some(len)`）
    fn auto_commit_len(&self) -> Option<usize> {
        None
    }

    /// 这串字母看起来**还在打中文**吗？英文候选只在"不像"的时候才出来
    ///（见 [`crate::english`]），不然打 `shou` 会冒出 `should`。判据按方案定：
    ///
    /// * 全拼：整串能切成音节（`nihao`），或者还只是某个音节的半截
    ///   （`sho` 是 `shou` 的半截）—— 都算在打中文
    /// * 双拼：两键一组，每组都解得出音节才算（键位跟拼音字母不是一回事，只能这么判）
    /// * 码表：永远算 —— 码表用户敲的每个字母都是码，中间不该插英文
    fn looks_pinyin(&self, input: &str) -> bool;

    /// 输入 → 候选词，按权重从高到低。
    ///
    /// 每个候选都带 `consumed`：**整串匹配**的是全部输入，
    /// **只匹配前面一段**的（`nihaoma` → 「你好」）只吃前面几个字符，
    /// 剩下的留给下一轮 —— 这就是分段上屏
    fn candidates(&self, dict: &Dict, input: &str, limit: usize) -> Vec<Candidate>;

    /// 带上下文（上一词 `prev_word`）查候选词，供整句 Viterbi 从句首就利用上文搭配。
    /// 不需要上下文的方案（如码表）直接复用 [`Scheme::candidates`]
    fn candidates_with_context(
        &self,
        dict: &Dict,
        input: &str,
        _prev_word: Option<&str>,
        limit: usize,
    ) -> Vec<Candidate> {
        self.candidates(dict, input, limit)
    }
}

/// 把好几个码的查询结果并起来：按分数排序、去重，并保留综合得分（词频 + 用户调频）与命中的码。
///
/// 为什么要并：一次输入可能对应好几个码 —— `xian` 既是「先」(xian) 也是「西安」(xi an)；
/// `nih` 的尾巴 `h` 要补成 ha/hai/…/hao。每个码单独查都是一次精确命中（快），
/// 但合起来才对用户有意义，而且必须按分数重排，不能让「妮好」压过「你好」
fn merge(dict: &Dict, scheme: &str, codes: &[String], limit: usize) -> Vec<(String, i64, String)> {
    // 每个码多取一点，合并去重之后才够 limit 个
    let per_code = limit.max(4);
    let mut scored: Vec<(String, i64, String)> = Vec::new();
    for code in codes {
        for (text, score) in dict.exact(scheme, code, per_code) {
            scored.push((text, score, code.clone()));
        }
    }
    scored.sort_by_key(|(_, score, _)| std::cmp::Reverse(*score));

    let mut out: Vec<(String, i64, String)> = Vec::with_capacity(limit);
    for (text, score, code) in scored {
        if !out.iter().any(|(old, _, _)| old == &text) {
            out.push((text, score, code));
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

/// 整串匹配的那批候选。`dict_words` 是词库里真有的词，`built` 是整句拼出来的 ——
/// 两者按统一权重尺度（词库得分 vs 整句纯语料等效权重 + 整句自身按码调频）公平排序：
///
/// * 高频词库词（如「你好」「时候」「时间」）基础权重远高于两个单字拼出的非词组合，稳居首位；
/// * 极冷门词库词（如权重仅 52 的「事妈」）不会压过高频自然整句（如「是吗」）；
/// * 整句等效权重仅由纯语料基线 `base_score` 换算，不会因单字词频或个人 bigram 经 `exp()`
///   爆炸成 8000 万而把真实词库词锁死在后面；
/// * 用户反复选中任意候选后，其个人调频分能公平翻盘。
fn whole(
    dict: &Dict,
    input: &str,
    dict_words: Vec<(String, i64, String)>,
    built: Vec<sentence::SentenceCandidate>,
) -> Vec<Candidate> {
    if built.is_empty() {
        return dict_words
            .into_iter()
            .map(|(text, _, code)| Candidate::whole(text, input).from_dict().with_code(code))
            .collect();
    }

    // 只有整句候选、没有词库整词时：先按用户整句调频排，同档保留 Viterbi 完整顺序
    //（含个人 bigram、静态语言模型与上文穿透）
    if dict_words.is_empty() {
        let mut ranked: Vec<(Candidate, i64, f64)> = built
            .into_iter()
            .map(|item| {
                let boost = dict.user_boost_score_for(&item.code, &item.text);
                let viterbi = item.score;
                (
                    Candidate::whole(item.text, input)
                        .with_segments(item.segments)
                        .with_code(item.code),
                    boost,
                    viterbi,
                )
            })
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.total_cmp(&a.2)));
        return ranked.into_iter().map(|(c, _, _)| c).collect();
    }

    // (候选, 统一尺度得分, 来源优先级：词库词同分略优, Viterbi 次级排序分)
    let mut combined: Vec<(Candidate, i64, bool, f64)> =
        Vec::with_capacity(dict_words.len() + built.len());
    for (text, score, code) in dict_words {
        combined.push((
            Candidate::whole(text, input).from_dict().with_code(code),
            score,
            true,
            f64::NEG_INFINITY,
        ));
    }
    for item in built {
        // 已在词库整词中的候选保留其精确词库得分（含一次个人调频），
        // 不再用 Viterbi 分覆盖，避免调频重复叠加
        if let Some((existing, _, _, viterbi)) =
            combined.iter_mut().find(|(c, _, _, _)| c.text == item.text)
        {
            if existing.segments.is_empty() {
                existing.segments = item.segments;
            }
            if item.score > *viterbi {
                *viterbi = item.score;
            }
            continue;
        }
        let boost = dict.user_boost_score_for(&item.code, &item.text);
        let score = sentence::equivalent_weight(&item.text, item.base_score).saturating_add(boost);
        combined.push((
            Candidate::whole(item.text, input)
                .with_segments(item.segments)
                .with_code(item.code),
            score,
            false,
            item.score,
        ));
    }

    combined.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.total_cmp(&a.3))
    });
    // 若第 1 位是无个人调频的纯表情/符号（例如词库里仅存在表情，而中文短语由整句拼出），
    // 把最靠前的正常中文候选提到第 1 位，表情紧随其后便于速选
    if let Some((first, _, _, _)) = combined.first()
        && crate::dict::is_symbol_only_text(&first.text)
        && first
            .code
            .as_deref()
            .is_none_or(|c| dict.user_boost_score_for(c, &first.text) == 0)
        && let Some(pos) = combined
            .iter()
            .position(|(c, _, _, _)| !crate::dict::is_symbol_only_text(&c.text))
    {
        let top_normal = combined.remove(pos);
        combined.insert(0, top_normal);
    }
    combined.into_iter().map(|(c, _, _, _)| c).collect()
}

/// 把整句候选接到 `out` 后面（按文字去重、不超 `limit`）。
fn push_sentences(
    out: &mut Vec<sentence::SentenceCandidate>,
    dict: &Dict,
    scheme: &str,
    syllables: &[String],
    prev_word: Option<&str>,
    limit: usize,
) {
    for item in sentence::detailed_candidates(dict, scheme, syllables, prev_word, limit) {
        if !out.iter().any(|old| old.text == item.text) {
            out.push(item);
            if out.len() >= limit {
                break;
            }
        }
    }
}

/// 最后一个音节只打了半截（`nawoxmz` 的 `z`）时，把所有可能的补全都当成
/// 句尾拼一遍整句。
///
/// 不这么做的话，`nawoxmz` 只能靠"分段上屏"给一个「那我先」，
/// 而用户真正想要的「那我现在」得再多打一个 `d` 才出得来。
fn push_sentences_with_tail(
    out: &mut Vec<sentence::SentenceCandidate>,
    dict: &Dict,
    scheme: &str,
    prefix: &[String],
    tails: &[String],
    prev_word: Option<&str>,
    limit: usize,
) {
    for item in sentence::detailed_candidates_with_tail(dict, scheme, prefix, tails, prev_word, limit)
    {
        if !out.iter().any(|old| old.text == item.text) {
            out.push(item);
            if out.len() >= limit {
                break;
            }
        }
    }
}

/// 分段匹配：把输入按音节边界切成"前面一段 + 剩下的一截"，
/// 前面那段照常查词（整词 + 整句），候选只吃前面那几个字符。
///
/// 当已经拼出整句时（`has_sentence == true`），从长到短取最多 4 档不同长度的多音节词
/// （每档前 4 个，覆盖长句开头 4/3/2 字词以支持逐词分段确认），再接单音节前缀；
/// 没拼出整句时，找到前 2 档有词的分段后接单音节前缀。
fn prefix_candidates(
    dict: &Dict,
    scheme: &str,
    prefix_codes: &[(String, usize)],
    has_sentence: bool,
    limit: usize,
) -> Vec<Candidate> {
    let per_prefix = limit.max(4);
    let mut out: Vec<Candidate> = Vec::new();
    let shortest_consumed = prefix_codes.last().map(|(_, c)| *c);

    // 1) "前面一整段"：从长到短找多音节词前缀（支持超长句逐词确认）
    let max_tiers = if has_sentence { 4 } else { 2 };
    let per_tier = if has_sentence { 4 } else { per_prefix };
    let mut matched_tiers = 0usize;
    for (code, consumed) in prefix_codes.iter().take(MAX_PREFIX_TRIES) {
        if has_sentence && Some(*consumed) == shortest_consumed {
            break; // 单音节留到下面统一补
        }
        let words = merge(dict, scheme, std::slice::from_ref(code), per_tier);
        if !words.is_empty() {
            let mut added = false;
            for (text, _, matched_code) in words {
                if !out.iter().any(|old| old.text == text) {
                    out.push(
                        Candidate::partial(text, *consumed)
                            .from_dict()
                            .with_code(matched_code),
                    );
                    added = true;
                }
            }
            if added {
                matched_tiers += 1;
                if matched_tiers >= max_tiers {
                    break;
                }
            }
        }
    }

    // 2) 最短的那段（一个音节）：让用户能一个字一个字地走 ——
    //    不然长句子只能整词整词地选，细不到单字
    if let Some((code, consumed)) = prefix_codes.last() {
        for (text, _, matched_code) in merge(dict, scheme, std::slice::from_ref(code), per_prefix) {
            if !out.iter().any(|old| old.text == text) {
                out.push(
                    Candidate::partial(text, *consumed)
                        .from_dict()
                        .with_code(matched_code),
                );
            }
        }
    }
    out
}

/// 分段匹配最多往下试多少个前缀（覆盖最长 16 音节长句的 2/3/4 字词逐词分段确认）
const MAX_PREFIX_TRIES: usize = 16;

// ---- 模糊音（全拼扩展）-------------------------------------------------------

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
    fn expand_sequence(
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

// ---- 全拼 -------------------------------------------------------------------

/// 全拼：`nihao` → 切词 → 查 `ni hao`（可选模糊音扩展）
pub struct FullPinyin {
    segmenter: Segmenter,
    valid_syllables: std::collections::HashSet<String>,
    fuzzy: FuzzyRules,
    label: Option<String>,
    /// 要不要给"整句"候选（`nihaoma` → 你好吗）
    sentence: bool,
}

impl FullPinyin {
    pub fn new(syllables: &[String], sentence: bool) -> Self {
        Self {
            segmenter: Segmenter::new(syllables),
            valid_syllables: syllables.iter().cloned().collect(),
            fuzzy: FuzzyRules::default(),
            label: None,
            sentence,
        }
    }

    pub fn with_fuzzy(mut self, fuzzy: FuzzyRules) -> Self {
        self.fuzzy = fuzzy;
        self
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl Scheme for FullPinyin {
    fn name(&self) -> &str {
        "pinyin"
    }

    fn label(&self) -> String {
        self.label
            .clone()
            .unwrap_or_else(|| "全拼".to_string())
    }

    fn accepts_in_composing(&self, ch: char) -> bool {
        ch.is_ascii_lowercase() || ch == '\''
    }

    fn looks_pinyin(&self, input: &str) -> bool {
        // 打得完（nihao / xi'an）或者还没打完但仍在某个音节上（sho → shou）：都是在打中文
        !self.segmenter.complete_segmentations(input).is_empty()
            || self.segmenter.is_syllable_prefix(input)
    }

    fn candidates(&self, dict: &Dict, input: &str, limit: usize) -> Vec<Candidate> {
        self.candidates_with_context(dict, input, None, limit)
    }

    fn candidates_with_context(
        &self,
        dict: &Dict,
        input: &str,
        prev_word: Option<&str>,
        limit: usize,
    ) -> Vec<Candidate> {
        let mut complete = self.segmenter.complete_segmentations(input);
        if !self.fuzzy.is_empty() {
            let mut expanded = Vec::new();
            for seq in &complete {
                for variant in self.fuzzy.expand_sequence(seq, &self.valid_syllables, 8) {
                    if !expanded.contains(&variant) {
                        expanded.push(variant);
                        if expanded.len() >= 12 {
                            break;
                        }
                    }
                }
            }
            complete = expanded;
        }
        let exact_codes: Vec<String> = complete.iter().map(|s| s.join(" ")).collect();
        let all_codes = self.segmenter.lookup_codes(input);
        let extra_codes: Vec<String> = all_codes
            .into_iter()
            .filter(|code| !exact_codes.contains(code))
            .collect();

        // 1. 精确音节切分对应的词库整词（比如「你好」整词优先于拼句）
        let exact_words = merge(dict, self.name(), &exact_codes, limit);
        // 2. 补全出来的更长码（比如 shiji → shi jian / yigexin → yi ge xing）
        let extra_words = merge(dict, self.name(), &extra_codes, limit);

        // 3. 整句候选：精确覆盖全部输入时同时评估多种音节切分，并把上文 prev_word 透传进 Viterbi
        let mut built: Vec<sentence::SentenceCandidate> = Vec::new();
        if self.sentence {
            if !complete.is_empty() {
                for item in
                    sentence::detailed_candidates_multi(dict, self.name(), &complete, prev_word, limit)
                {
                    if !built.iter().any(|old| old.text == item.text) {
                        built.push(item);
                        if built.len() >= limit {
                            break;
                        }
                    }
                }
            } else if let Some((prefix, tails)) = self.segmenter.tail_options(input) {
                // 尾巴上还有半截音节（`nawoxianz`）：用完整前缀 + 各种补全拼句尾
                push_sentences_with_tail(
                    &mut built,
                    dict,
                    self.name(),
                    &prefix,
                    &tails,
                    prev_word,
                    limit,
                );
            }
        }

        let has_sentence = !built.is_empty();
        // 精确整词与精确整句按统一尺度排序 → 补全词 → 简拼词（去重），避免冷门词压过高频整句，
        // 也不让简拼抢走完整拼音（ni / xian / nihao）的位置
        let mut out = whole(dict, input, exact_words, built);
        for (text, _, code) in extra_words {
            if !out.iter().any(|c| c.text == text) {
                out.push(Candidate::whole(text, input).from_dict().with_code(code));
            }
        }

        // 4. 全拼首字母简拼（nh → 你好、wsm → 为什么、zmy → 怎么样、jjfa → 解决方案）：
        //    只在「整串全拼（精确词 / 整句 / 补全词）都查不到」或「只切出单字母感叹音节组合（如 nm → n m）」
        //    时按需触发，确保正常全拼打字（zh / woz / gaiz）零简拼扫描开销，也不干扰任何正常全拼词
        let only_interjection_split = !complete.is_empty()
            && complete
                .iter()
                .all(|seq| seq.len() >= 2 && seq.iter().all(|s| s.len() == 1));
        if (out.is_empty() || only_interjection_split)
            && (2..=6).contains(&input.len())
            && input.bytes().all(|b| b.is_ascii_lowercase())
        {
            for (text, _, code) in dict.abbreviations_with_code(input, limit) {
                if !out.iter().any(|c| c.text == text) {
                    out.push(Candidate::whole(text, input).from_dict().with_code(code));
                }
            }
        }

        out.extend(prefix_candidates(
            dict,
            self.name(),
            &self.segmenter.prefix_codes(input),
            has_sentence,
            limit,
        ));
        out.truncate(limit);
        out
    }
}

// ---- 双拼 -------------------------------------------------------------------

/// 双拼键位。双拼各家的差别只在韵母摆在哪个键上，声母除了 zh/ch/sh 都还是自己
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// 韵母 → 键。按长度从长到短排好，匹配时取最长（`zhang` 要匹配 `ang` 不是 `ng`）
    pub finals: Vec<(String, char)>,
    pub zh: char,
    pub ch: char,
    pub sh: char,
}

/// 双拼是"两键一音节"，这几个感叹词音节没有第二个键可打（`嗯` 一般打 `en`）。
/// 校验自定义键位时要放过它们
pub const UNENCODABLE: &[&str] = &["m", "n", "ng", "hm", "hng", "ê"];

/// 容错解码时，通配的那个音节最多试几种读法（每种要拼一遍整句，别太多）
const LENIENT_ALTERNATIVES: usize = 4;

/// 零声母音节里"全拼正好两个字母"的那些：除了本方案自己的规则（安 = `aj`），
/// 也认全拼（安 = `an`）—— 见 [`DoublePinyin::new`] 里的说明
const ZERO_INITIAL_FULL: &[&str] = &["ai", "an", "ao", "ei", "en", "er", "ou"];

/// 自然码的韵母表（也是搜狗、QQ 拼音的默认方案）
const NATURAL_FINALS: &[(&str, char)] = &[
    ("iang", 'd'),
    ("uang", 'd'),
    ("iong", 's'),
    ("ing", 'y'),
    ("uan", 'r'),
    ("van", 'r'),
    ("iao", 'c'),
    ("ian", 'm'),
    ("ang", 'h'),
    ("eng", 'g'),
    ("ong", 's'),
    ("uai", 'y'),
    ("iu", 'q'),
    ("ia", 'w'),
    ("ua", 'w'),
    ("ve", 't'),
    ("ue", 't'),
    ("uo", 'o'),
    ("un", 'p'),
    ("vn", 'p'),
    ("en", 'f'),
    ("an", 'j'),
    ("ao", 'k'),
    ("ai", 'l'),
    ("ei", 'z'),
    ("ie", 'x'),
    ("ui", 'v'),
    ("ou", 'b'),
    ("in", 'n'),
];

/// 小鹤双拼的韵母表
const FLYPY_FINALS: &[(&str, char)] = &[
    ("iang", 'l'),
    ("uang", 'l'),
    ("iong", 's'),
    ("uai", 'k'),
    ("ing", 'k'),
    ("uan", 'r'),
    ("iao", 'n'),
    ("ian", 'm'),
    ("ang", 'h'),
    ("eng", 'g'),
    ("ong", 's'),
    ("iu", 'q'),
    ("ei", 'w'),
    ("ie", 'p'),
    ("ue", 't'),
    ("ve", 't'),
    ("uo", 'o'),
    ("un", 'y'),
    ("en", 'f'),
    ("an", 'j'),
    ("ou", 'z'),
    ("ia", 'x'),
    ("ua", 'x'),
    ("ao", 'c'),
    ("ai", 'd'),
    ("ui", 'v'),
    ("in", 'b'),
];

/// 微软双拼的韵母表（`ing` 在分号键上，所以它比别的方案多收一个键）
const MSPY_FINALS: &[(&str, char)] = &[
    ("iang", 'd'),
    ("uang", 'd'),
    ("iong", 's'),
    ("uai", 'y'),
    ("uan", 'r'),
    ("van", 'r'),
    ("iao", 'c'),
    ("ian", 'm'),
    ("ang", 'h'),
    ("eng", 'g'),
    ("ong", 's'),
    ("er", 'r'),
    ("iu", 'q'),
    ("ia", 'w'),
    ("ua", 'w'),
    ("ve", 't'),
    ("ue", 't'),
    ("uo", 'o'),
    ("un", 'p'),
    ("vn", 'p'),
    ("en", 'f'),
    ("an", 'j'),
    ("ao", 'k'),
    ("ai", 'l'),
    ("ei", 'z'),
    ("ie", 'x'),
    ("ui", 'v'),
    ("ou", 'b'),
    ("in", 'n'),
    ("ing", ';'),
    ("v", 'y'),
];

impl Layout {
    /// 按名字取预设
    pub fn preset(name: &str) -> Option<Layout> {
        let (finals, zh, ch, sh) = match name {
            "natural" | "自然码" => (NATURAL_FINALS, 'v', 'i', 'u'),
            "flypy" | "小鹤" => (FLYPY_FINALS, 'v', 'i', 'u'),
            "mspy" | "微软" => (MSPY_FINALS, 'v', 'i', 'u'),
            _ => return None,
        };
        Some(Layout::new(finals, zh, ch, sh))
    }

    /// 空键位表：配置文件里写 `layout = "none"`，全靠 `[scheme.keys]` 自己填。
    /// 声母的默认值跟自然码一样（zh/ch/sh → v/i/u），一般也要自己写
    pub fn empty() -> Layout {
        Layout {
            finals: Vec::new(),
            zh: 'v',
            ch: 'i',
            sh: 'u',
        }
    }

    fn new(finals: &[(&str, char)], zh: char, ch: char, sh: char) -> Layout {
        let mut layout = Layout {
            finals: finals
                .iter()
                .map(|(finals, key)| ((*finals).to_string(), *key))
                .collect(),
            zh,
            ch,
            sh,
        };
        layout.sort_finals();
        layout
    }

    /// 长的韵母排前面，匹配时才能"最长优先"
    fn sort_finals(&mut self) {
        self.finals
            .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.0.cmp(&b.0)));
        self.finals.dedup_by(|a, b| a.0 == b.0);
    }

    /// 在现有键位上改几个键（配置文件里的 `[scheme.keys]`）。
    /// 键名写 `zh`/`ch`/`sh` 就是改声母，别的都当韵母
    pub fn with_keys(mut self, keys: &BTreeMap<String, String>) -> Result<Layout, String> {
        for (name, value) in keys {
            let mut chars = value.chars();
            let (Some(key), None) = (chars.next(), chars.next()) else {
                return Err(format!("键位表里 {name:?} = {value:?}：值必须正好一个字符"));
            };
            if !(key.is_ascii_lowercase() || key == ';') {
                return Err(format!(
                    "键位表里 {name:?} = {value:?}：键只能是 a-z 或分号"
                ));
            }
            match name.as_str() {
                "zh" => self.zh = key,
                "ch" => self.ch = key,
                "sh" => self.sh = key,
                _ => {
                    // 同名韵母以自定义的为准
                    self.finals.retain(|(finals, _)| finals != name);
                    self.finals.push((name.clone(), key));
                }
            }
        }
        self.sort_finals();
        Ok(self)
    }

    /// 这套键位编不出两键的音节（`m`/`n`/`ng` 那几个感叹词不算）
    pub fn unencodable(&self, syllables: &[String]) -> Vec<String> {
        syllables
            .iter()
            .filter(|syllable| {
                !UNENCODABLE.contains(&syllable.as_str()) && self.encode(syllable).is_none()
            })
            .cloned()
            .collect()
    }

    /// 编不出来的音节，缺的是哪些**韵母**。
    ///
    /// 直接把 300 个音节甩给用户没用，得告诉他"你少写了 ai、ang 这几个" ——
    /// 所以把音节去掉声母，剩下的就是那个没定义的韵母（`bai` → `ai`，`zhuang` → `uang`）
    pub fn missing_finals(&self, syllables: &[String]) -> Vec<String> {
        let known = known_finals();
        let mut missing: Vec<String> = self
            .unencodable(syllables)
            .iter()
            .map(|syllable| final_of(syllable).to_string())
            // 只报**真实存在**的韵母：音节表里混进脏数据时（rime 词库里 `均订` 的码
            // 写成了 `junding`），去掉声母会算出 `unding` 这种根本不存在的韵母，
            // 报出来只会让人一头雾水，还以为自己键位配错了
            .filter(|final_| known.contains(&final_.as_str()))
            .collect();
        missing.sort();
        missing.dedup();
        missing
    }

    /// 一个完整音节 → 两个键。
    ///
    /// 规则是照 Rime 的双拼方案文件（`rime-double-pinyin`）推的：
    ///
    /// 1. 声母 `zh/ch/sh` 换成 `v/i/u`，别的声母就是自己
    /// 2. 韵母按**最长匹配**换成一个键（`zhang` 要匹配 `ang` 而不是 `ng`）
    /// 3. 零声母（a/o/e 开头）要把首字母抄一遍再压：`ai` → `aai` → `al`，
    ///    `ang` → `aang` → `ah`；抄完压不成两键的（`er`）就不抄
    pub fn encode(&self, syllable: &str) -> Option<String> {
        let mut code = syllable.to_string();

        if let Some(rest) = code.strip_prefix("zh") {
            code = format!("{}{rest}", self.zh);
        } else if let Some(rest) = code.strip_prefix("ch") {
            code = format!("{}{rest}", self.ch);
        } else if let Some(rest) = code.strip_prefix("sh") {
            code = format!("{}{rest}", self.sh);
        } else if code.starts_with(['a', 'o', 'e']) {
            // 零声母：抄一遍首字母，再走下面的韵母规则
            let doubled = format!("{}{}", &code[..1], code);
            let compressed = self.compress(&doubled);
            return match compressed {
                Some(code) => Some(code),
                // 抄了反而压不成两键（er 这种没有韵母规则的）→ 就用原样
                None => self.compress(&code),
            };
        }

        self.compress(&code)
    }

    /// 把韵母换成键，要求结果正好两键
    fn compress(&self, code: &str) -> Option<String> {
        // 最长的韵母优先：`zhang` 要匹配 `ang`，不能匹配成 `ng`
        let mut best: Option<&(String, char)> = None;
        for entry in &self.finals {
            let (finals, _) = entry;
            if code.len() > finals.len()
                && code.ends_with(finals.as_str())
                && best
                    .as_ref()
                    .is_none_or(|(best_finals, _)| finals.len() > best_finals.len())
            {
                best = Some(entry);
            }
        }
        let code = match best {
            Some((finals, key)) => format!("{}{}", &code[..code.len() - finals.len()], key),
            None => code.to_string(),
        };
        (code.chars().count() == 2).then_some(code)
    }
}

/// 从一个音节里切出韵母：`bai` → `ai`，`zhuang` → `uang`，`ai` → `ai`
fn final_of(syllable: &str) -> &str {
    for initial in ["zh", "ch", "sh"] {
        if let Some(rest) = syllable.strip_prefix(initial) {
            return rest;
        }
    }
    match syllable.chars().next() {
        Some(first) if !"aoe".contains(first) => &syllable[first.len_utf8()..],
        _ => syllable,
    }
}

/// 三套预设键位里出现过的所有韵母 —— 用来判断"这个韵母是不是真实存在"。
///
/// `final_of` 是纯字符串操作，给它一个不是音节的字符串（`junding`）它也会照切
/// （`unding`）。所以报"缺哪些韵母"之前先拿这份表对一下
fn known_finals() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = NATURAL_FINALS
        .iter()
        .chain(FLYPY_FINALS)
        .chain(MSPY_FINALS)
        .map(|(final_, _)| *final_)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// 容错解码结果：已解音节列表（通配位置为空串）、通配位置与首键、末尾半个键
struct LenientDecode {
    syllables: Vec<String>,
    slot: usize,
    first: char,
    tail: Option<char>,
}

/// 双拼：输入是一串两键一组的东西，每组解成一个音节，解出来就变成全拼
pub struct DoublePinyin {
    /// 两键码 → 音节
    by_code: HashMap<String, String>,
    /// 首键 → 以它开头的所有音节（最后一组还没打完的时候补全用）
    by_first: HashMap<char, Vec<String>>,
    /// 这套键位用到分号吗（微软双拼的 ing 在分号上）
    semicolon: bool,
    /// 要不要给"整句"候选（`nihcma` → 你好吗）
    sentence: bool,
    /// 可选自定义展示名
    label: Option<String>,
}

impl DoublePinyin {
    pub fn new(layout: Layout, syllables: &[String], sentence: bool) -> Self {
        let mut by_code = HashMap::with_capacity(syllables.len() * 2);
        let mut by_first: HashMap<char, Vec<String>> = HashMap::new();
        let mut semicolon = false;
        for syllable in syllables {
            // 感叹词音节（嗯 ng / 呣 m）要跳过：它们的码会跟正常音节撞车 ——
            // 小鹤里 `ng` 既是「嗯」也是「能」(neng)，被「嗯」占了之后打 bung 就出不来「不能」。
            // 反正双拼里也没人用两键打「嗯」（都打 en）
            if UNENCODABLE.contains(&syllable.as_str()) {
                continue;
            }
            let Some(code) = layout.encode(syllable) else {
                continue; // 这套键位没给这个音节安排位置
            };
            semicolon |= code.contains(';');
            by_first
                .entry(code.chars().next().unwrap())
                .or_default()
                .push(syllable.clone());
            by_code.insert(code, syllable.clone());
        }
        // 零声母音节：本方案自家规则是"首字母 + 韵母键"（安 = `aj`），
        // 但 Rime / fcitx5 / 搜狗那几家**同时**认全拼（安 = `an`）。
        // 两种都收 —— 按全拼打的人不用先学规则。两字母的这些不可能跟谁撞车
        //（首字母是 a/o/e，这几个不是声母），真撞了就跳过，让原来那个优先
        for syllable in ZERO_INITIAL_FULL {
            if !syllables.iter().any(|known| known == syllable) || by_code.contains_key(*syllable) {
                continue;
            }
            by_code.insert((*syllable).to_string(), (*syllable).to_string());
            by_first
                .entry(syllable.chars().next().unwrap())
                .or_default()
                .push((*syllable).to_string());
        }
        for list in by_first.values_mut() {
            list.sort();
            list.dedup();
        }
        Self {
            by_code,
            by_first,
            semicolon,
            sentence,
            label: None,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// 两键码 → 音节（`ni` → `ni`，`hc` → `hao`）
    pub fn decode_syllable(&self, code: &str) -> Option<&str> {
        self.by_code.get(code).map(String::as_str)
    }

    /// 把输入两个一组解成音节。
    ///
    /// 返回 `None` 表示这串键里有解不出音节的组（整个输入作废）；
    /// 否则是「已经解出来的音节」+「最后剩下的那半截键」
    fn decode_pairs(&self, input: &str) -> Option<(Vec<String>, Option<char>)> {
        let chars: Vec<char> = input.chars().collect();
        let mut complete: Vec<String> = Vec::new();

        // 两个一组往下解
        let mut index = 0;
        while index + 1 < chars.len() {
            let pair: String = chars[index..index + 2].iter().collect();
            let syllable = self.decode_syllable(&pair)?;
            complete.push(syllable.to_string());
            index += 2;
        }
        Some((complete, chars.get(index).copied()))
    }

    /// 容错解码：两键一组解到某一组**解不出音节**时，假设用户漏打了那个音节的第二个键
    ///（只打了声母），把那个键当成「通配音节」，接着往后解。
    ///
    /// 严格解码里，一处漏打会让后面所有两键组整体错位、整串作废 ——
    /// `n` + `hc` + `ma`（想打 ni hao ma，漏了 i）会变成 `nh` `cm` `a`，什么联想都没了。
    /// 这里只容忍**一处**：多了排列组合会爆，而且两处以上多半是乱敲。
    ///
    /// 返回 `(音节们（通配位置是空串）, 通配的位置和它的首键, 末尾剩的半个键)`
    fn decode_lenient(&self, input: &str) -> Option<LenientDecode> {
        let chars: Vec<char> = input.chars().collect();
        let mut syllables: Vec<String> = Vec::new();
        let mut wild: Option<(usize, char)> = None;
        let mut index = 0;
        while index + 1 < chars.len() {
            let pair: String = chars[index..index + 2].iter().collect();
            if let Some(syllable) = self.decode_syllable(&pair) {
                syllables.push(syllable.to_string());
                index += 2;
            } else if wild.is_none() && self.by_first.contains_key(&chars[index]) {
                // 占个位置，后面按首键枚举
                wild = Some((syllables.len(), chars[index]));
                syllables.push(String::new());
                index += 1;
            } else {
                return None;
            }
        }
        let tail = chars.get(index).copied();
        let (slot, first) = wild?;
        Some(LenientDecode {
            syllables,
            slot,
            first,
            tail,
        })
    }

    /// 容错解码出来的整句候选：把通配音节替换成最常用的几个音节，各拼一遍整句，
    /// 按整句分数混在一起排。
    fn lenient_sentences(
        &self,
        dict: &Dict,
        input: &str,
        prev_word: Option<&str>,
        limit: usize,
    ) -> Vec<sentence::SentenceCandidate> {
        let Some(LenientDecode {
            syllables,
            slot,
            first,
            tail,
        }) = self.decode_lenient(input)
        else {
            return Vec::new();
        };
        // 整句至少两个音节（含句尾半截），不然就是孤零零一个键
        if syllables.len() + usize::from(tail.is_some()) < 2 {
            return Vec::new();
        }
        let tails: Vec<String> = tail
            .map(|key| self.by_first.get(&key).cloned().unwrap_or_default())
            .unwrap_or_default();

        // 通配的音节取哪几个：按「这个音节最常用的字有多常用」排，取前几个
        let mut options: Vec<(i64, &String)> = self
            .by_first
            .get(&first)
            .into_iter()
            .flatten()
            .map(|syllable| {
                let weight = dict
                    .exact_sentence(self.name(), syllable, 1)
                    .first()
                    .map_or(0, |(_, weight)| *weight);
                (weight, syllable)
            })
            .collect();
        options.sort_by_key(|(weight, _)| std::cmp::Reverse(*weight));

        let mut out: Vec<sentence::SentenceCandidate> = Vec::new();
        for (_, syllable) in options.into_iter().take(LENIENT_ALTERNATIVES) {
            let mut seq = syllables.clone();
            seq[slot] = syllable.clone();
            let found = if tail.is_some() {
                sentence::detailed_candidates_with_tail(
                    dict,
                    self.name(),
                    &seq,
                    &tails,
                    prev_word,
                    limit,
                )
            } else {
                sentence::detailed_candidates(dict, self.name(), &seq, prev_word, limit)
            };
            out.extend(found);
        }
        out.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut seen = std::collections::HashSet::new();
        out.retain(|item| seen.insert(item.text.clone()));
        out.truncate(limit);
        out
    }

    /// 分段上屏用的前缀码：双拼两键一个音节，所以前缀只切在偶数长度上。
    /// 返回 `(码, 吃了几个字符)`，长的在前
    fn prefix_codes(&self, input: &str) -> Vec<(String, usize)> {
        let mut out = Vec::new();
        let chars = input.chars().count();
        let mut cut = chars.saturating_sub(1);
        // 一路切到 2 个键（一个音节）—— 分词最低到单字
        while cut >= 2 {
            let head: String = input.chars().take(cut).collect();
            if let Some((syllables, None)) = self.decode_pairs(&head)
                && !syllables.is_empty()
            {
                out.push((syllables.join(" "), cut));
            }
            cut -= 1;
        }
        out
    }

    /// 输入 → 要查的拼音码
    fn lookup_codes(&self, input: &str) -> Vec<String> {
        let Some((complete, tail)) = self.decode_pairs(input) else {
            return Vec::new();
        };
        let Some(first) = tail else {
            // 正好解完，不再往后联想（跟全拼一个规矩：打 ni 就只查 ni）
            return vec![complete.join(" ")];
        };

        // 剩一个键：把它当作某个音节的第一个键，枚举可能的音节
        let mut codes = Vec::new();
        for syllable in self.by_first.get(&first).into_iter().flatten() {
            let mut code = complete.join(" ");
            if !code.is_empty() {
                code.push(' ');
            }
            code.push_str(syllable);
            codes.push(code);
            if codes.len() >= crate::pinyin::MAX_CODES {
                break;
            }
        }
        codes
    }
}

impl Scheme for DoublePinyin {
    fn name(&self) -> &str {
        "pinyin"
    }

    fn label(&self) -> String {
        self.label.clone().unwrap_or_else(|| "双拼".to_string())
    }

    fn accepts(&self, ch: char) -> bool {
        ch.is_ascii_lowercase() || (self.semicolon && ch == ';')
    }

    fn looks_pinyin(&self, input: &str) -> bool {
        // 双拼两键一个音节：键正好两两解完才算"还在打中文"
        matches!(self.decode_pairs(input), Some((_, None)))
    }

    fn candidates(&self, dict: &Dict, input: &str, limit: usize) -> Vec<Candidate> {
        self.candidates_with_context(dict, input, None, limit)
    }

    fn candidates_with_context(
        &self,
        dict: &Dict,
        input: &str,
        prev_word: Option<&str>,
        limit: usize,
    ) -> Vec<Candidate> {
        let codes = self.lookup_codes(input);
        let words = merge(dict, self.name(), &codes, limit);
        // 整句候选：键正好两两解完（一组一个音节）时才有得拼，并透传上文 prev_word
        let mut built: Vec<sentence::SentenceCandidate> = Vec::new();
        if self.sentence {
            match self.decode_pairs(input) {
                Some((syllables, None)) if syllables.len() >= 2 => {
                    push_sentences(&mut built, dict, self.name(), &syllables, prev_word, limit);
                }
                // 最后还剩一个键（`nawoxmz` 的 `z`）：每种补全都当句尾拼一次
                Some((syllables, Some(first))) if !syllables.is_empty() => {
                    let tails: Vec<String> = self.by_first.get(&first).cloned().unwrap_or_default();
                    push_sentences_with_tail(
                        &mut built,
                        dict,
                        self.name(),
                        &syllables,
                        &tails,
                        prev_word,
                        limit,
                    );
                }
                // 严格解码失败（某一组解不出音节）：多半是漏打了一个键，试着容错
                None => {
                    for item in self.lenient_sentences(dict, input, prev_word, limit) {
                        if !built.iter().any(|old| old.text == item.text) {
                            built.push(item);
                        }
                    }
                }
                _ => {}
            }
        }

        let has_sentence = !built.is_empty();
        let mut out = whole(dict, input, words, built);
        // 分段匹配：双拼两键一个音节，所以前缀只切在偶数位置上
        out.extend(prefix_candidates(
            dict,
            self.name(),
            &self.prefix_codes(input),
            has_sentence,
            limit,
        ));
        out.truncate(limit);
        out
    }
}

// ---- 码表方案（五笔 / 郑码 / 仓颉 / 自定义符号与短语输入法）-------------------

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict::testing::sample_dict;

    /// 词库里的 412 个音节（测试里用一份完整的，别依赖真库）
    fn syllables() -> Vec<String> {
        crate::pinyin::SYLLABLES
            .split_whitespace()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn 自然码键位() {
        let layout = Layout::preset("natural").unwrap();
        // 零声母：抄首字母再压韵母
        for (syllable, want) in [
            ("ni", "ni"),
            ("hao", "hk"),
            ("zhang", "vh"),
            ("ang", "ah"),
            ("a", "aa"),
            ("ai", "al"),
            ("en", "ef"),
            ("xi", "xi"),
            ("xian", "xm"),
            ("zhuang", "vd"),
            ("juan", "jr"),
            ("jun", "jp"),
            ("lve", "lt"),
        ] {
            assert_eq!(layout.encode(syllable).as_deref(), Some(want), "{syllable}");
        }
    }

    #[test]
    fn 小鹤和微软的韵母键不一样() {
        // 小鹤：ao→c, ei→w, in→b；微软：ing 在分号上
        let flypy = Layout::preset("flypy").unwrap();
        let mspy = Layout::preset("mspy").unwrap();
        assert_eq!(flypy.encode("hao").as_deref(), Some("hc"));
        assert_eq!(flypy.encode("bei").as_deref(), Some("bw"));
        assert_eq!(flypy.encode("xin").as_deref(), Some("xb"));
        assert_eq!(mspy.encode("xing").as_deref(), Some("x;"));
    }

    #[test]
    fn 每个音节都能编成两键() {
        // 双拼是"两键一音节"，`m`/`n`/`ng`（呣/嗯/唔）这种单键感叹词塞不进这个模型 ——
        // 词表里有，但双拼方案一般打 `en`（恩）。除了它们，别的音节都要能编出来
        for name in ["natural", "flypy", "mspy"] {
            let layout = Layout::preset(name).unwrap();
            for syllable in syllables() {
                if let Some(code) = layout.encode(&syllable) {
                    assert_eq!(code.chars().count(), 2, "{syllable} → {code}");
                }
            }
            assert!(
                layout.unencodable(&syllables()).is_empty(),
                "{name} 漏了：{:?}",
                layout.unencodable(&syllables())
            );
        }
    }

    #[test]
    fn 双拼打你好() {
        let double = DoublePinyin::new(Layout::preset("natural").unwrap(), &syllables(), true);
        // 自然码：ni = n+i，hao = h+k
        assert_eq!(double.lookup_codes("nihk"), ["ni hao"]);
        // 小鹤：hao = h+c
        let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
        assert_eq!(flypy.lookup_codes("nihc"), ["ni hao"]);
    }

    #[test]
    fn 双拼漏打一个键后面照样联想() {
        // 想打 na wo xian zai（flypy: na wo xm zd），但 xian 只打了声母 x、漏了 m：
        // 严格解码里 `xz` 解不出音节，后面整串作废；容错解码把 x 当通配，接着往下解
        let dict = sample_dict();
        let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
        assert!(flypy.decode_pairs("nawoxzd").is_none(), "前提：严格解码失败");
        let out: Vec<String> = flypy
            .candidates(&dict, "nawoxzd", 9)
            .into_iter()
            .map(|candidate| candidate.text)
            .collect();
        assert!(out.contains(&"那我现在".to_string()), "{out:?}");
    }

    #[test]
    fn 双拼漏打两个键不乱猜() {
        // 两处都解不出来：容错只容忍一处，不去排列组合
        let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
        assert!(flypy.decode_lenient("xzxz").is_none());
    }

    #[test]
    fn 双拼半截最后音节也拼整句() {
        // 用户报的：`nawoxmz`（小鹤）只给「那我先」，
        // 最后那个 `z` 还没打 `d` 的时候也要能拼出「那我现在」
        let dict = sample_dict();
        let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
        let out: Vec<String> = flypy
            .candidates(&dict, "nawoxmz", 9)
            .into_iter()
            .map(|candidate| candidate.text)
            .collect();
        assert_eq!(out.first().map(String::as_str), Some("那我现在"), "{out:?}");
    }

    #[test]
    fn 全拼半截最后音节也拼整句() {
        // 全拼同理：`nawoxianz` 的 `z` 补成 zai 之后能拼出「那我现在」
        let dict = sample_dict();
        let full = FullPinyin::new(&syllables(), true);
        let out: Vec<String> = full
            .candidates(&dict, "nawoxianz", 9)
            .into_iter()
            .map(|candidate| candidate.text)
            .collect();
        assert_eq!(out.first().map(String::as_str), Some("那我现在"), "{out:?}");
    }

    #[test]
    fn 全拼分得清拼音和英文() {
        let full = FullPinyin::new(&syllables(), true);
        // 在打中文：切得完（nihao）或者还挂在某个音节上（sho、zho、sh）
        for input in ["nihao", "shou", "sho", "sh", "zho", "ni", "xian", "n"] {
            assert!(full.looks_pinyin(input), "{input} 该算在打中文");
        }
        // 在打英文：切不动，也不是任何音节的半截
        for input in ["hello", "hel", "config", "the", "struct", "nih"] {
            assert!(!full.looks_pinyin(input), "{input} 该算在打英文");
        }
    }

    #[test]
    fn 双拼和码表也分得清() {
        let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
        // 两键一组解完了 = 在打中文；解不完 = 不是
        assert!(flypy.looks_pinyin("nihc"), "你好");
        assert!(!flypy.looks_pinyin("nih"), "还差一个键");
        assert!(!flypy.looks_pinyin("hello"), "解不出来的键");
        // 码表：敲什么都是码，不掺英文
        assert!(CodeTable::new("wubi").looks_pinyin("hello"));
    }

    #[test]
    fn 双拼长输入的分段前缀到单音节() {
        let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
        let codes = flypy.prefix_codes("wouiyigextug");
        assert!(!codes.is_empty(), "分段前缀不该是空的");
        assert_eq!(
            codes.last().unwrap().1,
            2,
            "最短的该是两键一个音节：{codes:?}"
        );
        assert!(codes[0].1 > codes.last().unwrap().1, "{codes:?}");
    }

    #[test]
    fn 零声母音节的全拼也认() {
        // 小鹤自家的规则是「安 = aj」，但大家都习惯按全拼打 —— 两种都得认
        let flypy = DoublePinyin::new(Layout::preset("flypy").unwrap(), &syllables(), true);
        // 小鹤自家的码：安 = a+(an→j) = `aj`，爱 = a+(ai→d) = `ad`；
        // 全拼的 `an` / `ai` 现在也认（欧/恩/儿本来就是全拼，重复插入会被跳过）
        for (code, want) in [
            ("aj", "an"),
            ("an", "an"),
            ("ad", "ai"),
            ("ai", "ai"),
            ("ou", "ou"),
            ("en", "en"),
            ("er", "er"),
        ] {
            assert_eq!(
                flypy.decode_syllable(code),
                Some(want),
                "{code} 该解成 {want}"
            );
        }
        // 声母+韵母的老码一个都不能坏
        assert_eq!(flypy.decode_syllable("ni"), Some("ni"));
        assert_eq!(flypy.decode_syllable("hc"), Some("hao"));
        assert_eq!(flypy.decode_syllable("bung"), None, "这是四键，不是一组");
    }

    #[test]
    fn 每个音节的码都解回自己() {
        // 撞车的后果是"某个音节永远打不出来"：`ng` 这个码被「嗯」占了之后，
        // 小鹤用户打 bung 就再也出不来「不能」
        for name in ["natural", "flypy", "mspy"] {
            let layout = Layout::preset(name).unwrap();
            let double = DoublePinyin::new(layout.clone(), &syllables(), true);
            for syllable in syllables() {
                if UNENCODABLE.contains(&syllable.as_str()) {
                    continue; // 感叹词双拼打不出来（嗯 打 en），不算
                }
                let code = layout.encode(&syllable).unwrap();
                assert_eq!(
                    double.decode_syllable(&code),
                    Some(syllable.as_str()),
                    "{name}：码 {code:?} 解出来不是 {syllable}"
                );
            }
        }
    }

    #[test]
    fn 双拼能打出不能() {
        // 用户报的那个 bug：小鹤 bung = bu + neng = 不能
        let layout = Layout::preset("flypy").unwrap();
        let double = DoublePinyin::new(layout, &syllables(), true);
        assert_eq!(double.lookup_codes("bung"), ["bu neng"]);
        // 自然码和微软的 neng 也在 g 上
        for name in ["natural", "mspy"] {
            let double = DoublePinyin::new(Layout::preset(name).unwrap(), &syllables(), true);
            assert_eq!(double.lookup_codes("bung"), ["bu neng"], "{name}");
        }
    }

    #[test]
    fn 双拼的半截音节也补全() {
        let double = DoublePinyin::new(Layout::preset("natural").unwrap(), &syllables(), true);
        // 只打了 h：所有 h 开头的音节都该试一遍，包括 hao
        let codes = double.lookup_codes("nih");
        assert!(codes.contains(&"ni hao".to_string()), "{codes:?}");
    }

    #[test]
    fn 自定义键位能在预设上改() {
        // 就用自然码，但把 ao 从 k 挪到 c（小鹤的位置）
        let keys: BTreeMap<String, String> =
            [("ao".to_string(), "c".to_string())].into_iter().collect();
        let layout = Layout::preset("natural").unwrap().with_keys(&keys).unwrap();
        assert_eq!(layout.encode("hao").as_deref(), Some("hc"));
        // 没动过的键还按预设来
        assert_eq!(layout.encode("ni").as_deref(), Some("ni"));
        assert_eq!(layout.encode("zhang").as_deref(), Some("vh"));
    }

    #[test]
    fn 键位表可以从零写() {
        // layout = "none" + 自己填一套：这里只填几个，验证写法通了
        let keys: BTreeMap<String, String> = [("zh", "u"), ("ao", "c"), ("ang", "h"), ("an", "j")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let layout = Layout::empty().with_keys(&keys).unwrap();
        assert_eq!(layout.encode("zhang").as_deref(), Some("uh"));
        assert_eq!(layout.encode("hao").as_deref(), Some("hc"));
        // 没定义的韵母就编不出来：ai 没写，所以 bai 出不来 —— unencodable 会列出来
        let missing = layout.unencodable(&syllables());
        assert!(missing.contains(&"bai".to_string()), "{missing:?}");
        // 单字母韵母不用定义：ni 就是 n + i
        assert!(!missing.contains(&"ni".to_string()), "{missing:?}");
    }

    #[test]
    fn 键位写错了要报错() {
        // 值不是单个字符
        let keys: BTreeMap<String, String> =
            [("ao".to_string(), "kk".to_string())].into_iter().collect();
        let err = Layout::preset("natural")
            .unwrap()
            .with_keys(&keys)
            .unwrap_err();
        assert!(err.contains("一个字符"), "{err}");

        // 键不是字母
        let keys: BTreeMap<String, String> =
            [("ao".to_string(), "1".to_string())].into_iter().collect();
        assert!(Layout::preset("natural").unwrap().with_keys(&keys).is_err());
    }

    #[test]
    fn 报错要说缺的是哪个韵母() {
        let mut keys: BTreeMap<String, String> = BTreeMap::new();
        for (finals, key) in NATURAL_FINALS {
            keys.insert((*finals).to_string(), key.to_string());
        }
        keys.remove("ang");
        keys.remove("ai");
        let layout = Layout::empty().with_keys(&keys).unwrap();
        assert_eq!(layout.missing_finals(&syllables()), ["ai", "ang"]);
    }

    #[test]
    fn 音节表里的脏数据不会被当成缺韵母() {
        // rime 词库里 `均订` 的码写成了 `junding`（本该是 `jun ding`），
        // 这个词库会把 `junding` 当成一个"音节"塞进音节表。
        // 去掉声母会算出 `unding` —— 那不是韵母，不能报给用户
        let mut keys: BTreeMap<String, String> = BTreeMap::new();
        for (finals, key) in NATURAL_FINALS {
            keys.insert((*finals).to_string(), key.to_string());
        }
        let layout = Layout::empty().with_keys(&keys).unwrap();
        assert!(
            layout.missing_finals(&["junding".to_string()]).is_empty(),
            "脏音节不该报成缺韵母"
        );
        // 真实存在但没配键位的韵母照样要报
        keys.remove("ang");
        let layout = Layout::empty().with_keys(&keys).unwrap();
        let mut words = syllables();
        words.push("junding".to_string());
        assert_eq!(layout.missing_finals(&words), ["ang"]);
    }

    #[test]
    fn 漏写韵母会被查出来() {
        // 故意把自然码的 ang 删掉（拿一个不存在的键名去覆盖不会删掉原来的，
        // 这里直接用空表 + 少一个韵母的写法）
        let mut keys: BTreeMap<String, String> = BTreeMap::new();
        for (finals, key) in NATURAL_FINALS {
            keys.insert((*finals).to_string(), key.to_string());
        }
        keys.remove("ang");
        let layout = Layout::empty().with_keys(&keys).unwrap();
        let missing = layout.unencodable(&syllables());
        assert!(missing.contains(&"ang".to_string()), "{missing:?}");
        assert!(missing.contains(&"zhang".to_string()), "{missing:?}");
        // 感叹词不算"漏"（双拼本来就没法打）
        assert!(!missing.contains(&"ng".to_string()));
    }

    #[test]
    fn 微软双拼收分号() {
        let mspy = DoublePinyin::new(Layout::preset("mspy").unwrap(), &syllables(), true);
        assert!(mspy.accepts(';'));
        assert!(mspy.accepts('z'));
        let natural = DoublePinyin::new(Layout::preset("natural").unwrap(), &syllables(), true);
        assert!(!natural.accepts(';'));
    }

    #[test]
    fn 全拼模糊音双向互通() {
        let dict = sample_dict();
        let rules = FuzzyRules::parse(&["sh=s".into(), "in=ing".into()]).unwrap();
        let fuzzy = FullPinyin::new(&syllables(), true).with_fuzzy(rules);
        // sample_dict 里有 shi jian -> 时间；打 sijian 也能通过 sh=s 命中「时间」
        let out: Vec<String> = fuzzy
            .candidates(&dict, "sijian", 9)
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert!(out.contains(&"时间".to_string()), "{out:?}");
    }

    #[test]
    fn 自定义内存码表支持自定义字符集与前缀开关() {
        let dict = sample_dict();
        let table = CodeTable::with_options(
            "latex",
            TableOptions {
                label: Some("LaTeX".into()),
                alphabet: Some("abcdefghijklmnopqrstuvwxyz\\".into()),
                prefix_match: true,
                max_code_len: Some(4),
                auto_commit: true,
                allow_english: false,
                memory_entries: vec![
                    ("\\alp".into(), "α".into(), 100),
                    ("\\bet".into(), "β".into(), 100),
                ],
            },
        );
        assert!(table.accepts('\\'));
        assert_eq!(table.auto_commit_len(), Some(4));
        let out: Vec<String> = table
            .candidates(&dict, "\\al", 5)
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(out, vec!["α"]);
    }
}
