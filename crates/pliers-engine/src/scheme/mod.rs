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

use crate::Candidate;
use crate::dict::Dict;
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

    /// 供候选框顶部编码栏展示的格式化预编辑串及映射后的光标字节位置
    ///（例如双拼按两键一组用空格分隔 `ni hc ma`，方便在长句中定位音节边界）。
    /// 返回 `None` 表示直接展示原始编码串。
    fn format_preedit(&self, _input: &str, _cursor_char: usize) -> Option<(String, usize)> {
        None
    }

    /// 供候选框编码栏可选展示的解码拼音提示（如双拼 `nihc` → `"ni hao"`）。
    /// 返回 `None` 表示无需额外提示。
    fn pinyin_hint(&self, _input: &str) -> Option<String> {
        None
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
    for item in
        sentence::detailed_candidates_with_tail(dict, scheme, prefix, tails, prev_word, limit)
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

mod code_table;
mod double_pinyin;
mod full_pinyin;
mod fuzzy;
mod layout;
mod typo;

pub use code_table::{CodeTable, TableOptions};
pub use double_pinyin::DoublePinyin;
pub use full_pinyin::FullPinyin;
pub use fuzzy::FuzzyRules;
pub use layout::Layout;

#[cfg(test)]
mod tests;
