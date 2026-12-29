//! 整句候选：把一串音节切成词，拼出一句话。
//!
//! 为什么需要它：词库里存的是**词**。`nihaoma` 这种连着打好几个音节的情况，
//! 库里没有「你好吗」这个词就一个候选都出不来 —— 用户只能打一个词、上屏、再打下一个。
//! 正经输入法这里给的是"整句"候选：把音节切成词，挑最像的一种切法拼起来。
//!
//! 做法是最短路径（Viterbi）：音节序列上从位置 `i` 往后枚举 1..=[`MAX_WORD_SYLLABLES`]
//! 个音节的词，每个查一次库（精确命中，跟别的查询一样快），边权
//! `ln(词权重) + 长词奖励 ×(字数-1)`，最后取总分最高的一条路。
//!
//! 长词奖励不是装饰：单字的词频天生比词高（打 `shijian` 时「是」+「见」两个单字的
//! 权重加起来能压过「时间」），没有奖励就会切成"一个字一个字"的傻句子。

use std::collections::HashSet;

use crate::dict::Dict;

/// 一个词最多几个音节。词库里有 9 个音节的词（「巴布亚长斑裳凤蝶」），
/// 但那些纯属巧合，够到 6 个就覆盖了日常词汇
const MAX_WORD_SYLLABLES: usize = 6;

/// 长词每多一个字加多少分（自然对数单位）：e^18 ≈ 6500 万。
/// 这个数要够大，让「时间」压过「是」+「见」；又不能太大，免得一个生僻长词
/// 把正常的"两字词 + 两字词"挤掉。数字是拿真词库试出来的：
/// ln(是 7969910) + ln(见 589650) = 29.18，ln(时间 332880) = 12.72，
/// 差额 16.46 —— 所以 18 够用还留了点余量
const CHAR_BONUS: f64 = 22.0;

/// 每个位置最多留几条路（k-best 的束宽）。留几条最后就能给几个整句候选
const BEAM: usize = 8;

/// 半截音节补全出来的整句，比最好的低多少分就不要了（自然对数单位）。
/// e^5 ≈ 148：补成 `zai` 能拼出「那我现在」，补成 `zuo` 只能拼出
/// 「那我先做」—— 后者比前者低十几分，是上千倍的差距，列出来只是噪音
const TAIL_MARGIN: f64 = 5.0;

/// 整句候选比最好的低多少分就不要了（自然对数单位）：e^4 ≈ 55 倍的频率差距
const SENTENCE_MARGIN: f64 = 4.0;

/// 同音次选词允许进入束搜索的分数差距（自然对数单位）：e^2.2 ≈ 9 倍词频差。
/// 这样「在/再」「该/改」「他/她/它」「的/得/地」等相近高频词即使冷启动没有个人 bigram，
/// 也能进入束搜索接受静态与上下文二元模型打分，同时避免冷门生僻字挤进候选
const ALT_WORD_MARGIN: f64 = 2.2;

/// 个人 bigram 搭配加分（count=1 起步 2.6，随次数对数增长，封顶 4.5）：
/// 足够翻动同档次的切法/同音词（如「你+号码」vs「你好+吗」、「是+号」vs「是+好」），
/// 又不会因单字搭配次数累积过高把真实多字词（如「时候」「时间」）拆碎成两个高频单字
const BIGRAM_BASE: f64 = 2.6;
const BIGRAM_STEP: f64 = 1.1;
const BIGRAM_MAX: f64 = 4.5;

/// 整句候选按纯语料先验换算的等效权重上限：
/// 避免两个超高频单字凑出的非词组合在等效权重上压过高频词库词，
/// 同时确保用户选词后的 `user_word` 调频能公平翻盘
const MAX_SENTENCE_BASE_WEIGHT: i64 = 250_000;

/// 每条边最多看几个同音词（第 1 个永远保留，第 2..=5 个在分数接近第 1 名或命中 bigram 时放行）
const EDGE_WORDS: usize = 5;

/// 整句候选（附带切出来的词段、完整拼音码、完整 Viterbi 分与纯语料基线分）
#[derive(Debug, Clone)]
pub struct SentenceCandidate {
    pub text: String,
    pub code: String,
    pub segments: Vec<String>,
    /// 完整 Viterbi 得分（含个人词频、个人 bigram、静态语言模型与上文穿透）
    pub score: f64,
    /// 纯语料基线得分（仅词库原始权重 + 长词奖励 + 句内静态二元模型，不含个人调频/个人 bigram），
    /// 供 [`equivalent_weight`] 在与词库整词同尺度排序时使用，避免个人数据经 `exp()` 指数爆炸
    pub base_score: f64,
}

/// 将整句纯语料基线得分 `base_score` 换算为与词库 `word.weight` 同尺度的等效权重，
/// 供非词库整句与词库整词在同一尺度下公平排序（再各自叠加一次 `user_word` 调频分）。
pub(crate) fn equivalent_weight(text: &str, base_score: f64) -> i64 {
    let chars = text.chars().count();
    let adjusted = base_score - CHAR_BONUS * (chars.saturating_sub(1) as f64);
    if adjusted <= 0.0 {
        return 1;
    }
    (adjusted.exp().round() as i64).clamp(1, MAX_SENTENCE_BASE_WEIGHT)
}

/// 一条路：完整分数 + 纯语料基线分 + 已经拼出来的词
struct Path {
    score: f64,
    base_score: f64,
    words: Vec<String>,
}

impl Path {
    fn text(&self) -> String {
        self.words.concat()
    }
}

/// 二元搭配加分：返回 `(完整加分, 静态语言模型加分)`。
/// 完整加分融合个人 `user_bigram`（有上限，防止拆碎真实词）与内置静态语言模型；
/// 两者都命中时以个人习惯为主、温和叠加静态分；都没命中返回 `(0.0, 0.0)`
fn bigram_bonus(dict: &Dict, prev: Option<&str>, next: &str) -> (f64, f64) {
    let Some(prev) = prev else {
        return (0.0, 0.0);
    };
    let count = dict
        .bigram_count(prev, next)
        .min(crate::dict::USER_BOOST_CAP);
    let personal = if count > 0 {
        (BIGRAM_BASE + BIGRAM_STEP * (count as f64).ln()).min(BIGRAM_MAX)
    } else {
        0.0
    };
    let static_bonus = crate::lm::bigram_bonus(prev, next);
    let total = if personal > 0.0 {
        personal + static_bonus * 0.25
    } else {
        static_bonus
    };
    (total, static_bonus)
}

/// 计算单条词边的 `(完整增益, 纯语料基线增益)`。
///
/// * 多字词达到 `SENTENCE_BOOST_AFTER` 门槛后，沿用原有线性调频对数增益；
/// * 单字达到门槛后仅施加温和有界的对数增益（封顶 ~1.36），避免日常高频单字（是/的/吗/了）
///   在 Viterbi 里膨胀把真实多字词拆成两个单字。
fn edge_gains(word: &str, base_weight: i64, user_count: i64) -> (f64, f64) {
    let chars = word.chars().count();
    let base_w = base_weight.max(1);
    let base_gain = (base_w as f64).ln() + CHAR_BONUS * (chars.saturating_sub(1) as f64);
    let excess =
        (user_count.min(crate::dict::USER_BOOST_CAP) - crate::dict::SENTENCE_BOOST_AFTER).max(0);
    let user_gain = if excess == 0 {
        0.0
    } else if chars == 1 {
        0.35 * (excess as f64).ln_1p()
    } else {
        let boosted = base_w.saturating_add(excess.saturating_mul(crate::dict::USER_BOOST));
        (boosted as f64).ln() - (base_w as f64).ln()
    };
    (base_gain + user_gain, base_gain)
}

/// 从 `start` 往后吃 `len` 个音节，查词并算这条边的 `(词, 完整增益, 纯语料基线增益)`。
/// 取前 [`EDGE_WORDS`] 个同音词：第 1 个永远放行，第 2.. 个只在分数接近第 1 名或命中 bigram 时进入束搜索
fn edges(
    dict: &Dict,
    scheme: &str,
    syllables: &[String],
    start: usize,
    len: usize,
) -> Vec<(String, f64, f64)> {
    let code = syllables[start..start + len].join(" ");
    dict.exact_sentence_parts(scheme, &code, EDGE_WORDS)
        .into_iter()
        .map(|(word, base_weight, user_count)| {
            let (gain, base_gain) = edge_gains(&word, base_weight, user_count);
            (word, gain, base_gain)
        })
        .collect()
}

/// 把 `word` 接到 `paths[start]` 的每条路上，落到 `paths[start + len]`。
/// `always` 为 false 时（第 2.. 个同音词）只接命中了 bigram（个人或静态）的前驱，避免路数爆炸
#[allow(clippy::too_many_arguments)]
fn advance(
    dict: &Dict,
    paths: &mut [Vec<Path>],
    start: usize,
    len: usize,
    word: &str,
    gain: f64,
    base_gain: f64,
    always: bool,
    prev_word: Option<&str>,
) {
    let mut extended = Vec::with_capacity(paths[start].len());
    for path in &paths[start] {
        let internal_prev = path.words.last().map(String::as_str);
        let prev = internal_prev.or(prev_word);
        let (bonus, static_bonus) = bigram_bonus(dict, prev, word);
        if !always && bonus == 0.0 {
            continue;
        }
        // 纯语料基线分仅累计句内静态搭配（不把跨句上文带入等效词频）
        let internal_static = if internal_prev.is_some() {
            static_bonus
        } else {
            0.0
        };
        let mut words = path.words.clone();
        words.push(word.to_string());
        extended.push(Path {
            score: path.score + gain + bonus,
            base_score: path.base_score + base_gain + internal_static,
            words,
        });
    }
    if extended.is_empty() {
        return;
    }
    let target = &mut paths[start + len];
    target.extend(extended);
    target.sort_by(|a, b| b.score.total_cmp(&a.score));
    // 同一个句子可能有好几种切法，留分数最高的那种就够了；
    // 不然前 3 条全是「那我现在」，把「那我先在」这种真正不同的候选挤掉
    let mut seen = HashSet::new();
    target.retain(|path| seen.insert(path.text()));
    target.truncate(BEAM);
}

/// Viterbi 前半截：算出盖住每个前缀位置的最好几条路。
/// `prev_word` 是上一次上屏的词，会参与句首第一个词的二元搭配打分。
fn build_paths(
    dict: &Dict,
    scheme: &str,
    syllables: &[String],
    prev_word: Option<&str>,
) -> Vec<Vec<Path>> {
    let count = syllables.len();
    // paths[i]：盖住前 i 个音节的最好的几条路
    let mut paths: Vec<Vec<Path>> = Vec::with_capacity(count + 1);
    paths.resize_with(count + 1, Vec::new);
    paths[0].push(Path {
        score: 0.0,
        base_score: 0.0,
        words: Vec::new(),
    });

    for start in 0..count {
        if paths[start].is_empty() {
            continue; // 这个位置前面已经走不通了
        }
        for len in 1..=MAX_WORD_SYLLABLES.min(count - start) {
            let candidates = edges(dict, scheme, syllables, start, len);
            let top_gain = candidates
                .first()
                .map(|(_, gain, _)| *gain)
                .unwrap_or(f64::NEG_INFINITY);
            for (rank, (word, gain, base_gain)) in candidates.into_iter().enumerate() {
                let always = rank == 0 || gain >= top_gain - ALT_WORD_MARGIN;
                advance(
                    dict, &mut paths, start, len, &word, gain, base_gain, always, prev_word,
                );
            }
        }
    }
    paths
}

/// 收尾：按分数从高到低、按文字去重、最多 `limit` 条。
fn finish_detailed(mut best: Vec<(Path, String)>, limit: usize) -> Vec<SentenceCandidate> {
    best.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
    let mut out: Vec<SentenceCandidate> = Vec::with_capacity(limit);
    for (path, code) in best {
        let text = path.text();
        if !text.is_empty() && !out.iter().any(|old| old.text == text) {
            out.push(SentenceCandidate {
                text,
                code,
                segments: path.words,
                score: path.score,
                base_score: path.base_score,
            });
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

/// 音节序列 → 整句候选（分数从高到低，去重后最多 `limit` 条）。
///
/// 只处理**两个音节以上**的输入：一个音节交给"精确查词"那条路，
/// 在这儿拼也拼不出花样（反而会给单字加上长词奖励，把候选搞乱）
#[cfg(test)]
pub fn candidates(dict: &Dict, scheme: &str, syllables: &[String], limit: usize) -> Vec<String> {
    scored_candidates(dict, scheme, syllables, limit)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// 跟 [`candidates`] 一样，但把分数一起带出来。
#[cfg(test)]
pub fn scored_candidates(
    dict: &Dict,
    scheme: &str,
    syllables: &[String],
    limit: usize,
) -> Vec<(String, f64)> {
    detailed_candidates(dict, scheme, syllables, None, limit)
        .into_iter()
        .map(|item| (item.text, item.score))
        .collect()
}

/// 带上下文的整句候选：附带切分出的词段与总分。
pub fn detailed_candidates(
    dict: &Dict,
    scheme: &str,
    syllables: &[String],
    prev_word: Option<&str>,
    limit: usize,
) -> Vec<SentenceCandidate> {
    if syllables.len() < 2 || limit == 0 {
        return Vec::new();
    }
    let full_code = syllables.join(" ");
    let mut paths = build_paths(dict, scheme, syllables, prev_word);
    let tagged: Vec<(Path, String)> = std::mem::take(&mut paths[syllables.len()])
        .into_iter()
        .map(|p| (p, full_code.clone()))
        .collect();
    let mut out = finish_detailed(tagged, limit);
    // 比第一名低太多的整句，多半是某个词被拆成两个高频单字凑出来的
    //（天气 → 天+其），列出来只会把有用的候选挤下去
    if let Some(best) = out.first().map(|item| item.score) {
        out.retain(|item| item.score >= best - SENTENCE_MARGIN);
    }
    out
}

/// 同时评估多种音节切分（例如全拼里 `fang an` vs `fan gan`），
/// 只比较音节数最少的切分 —— 多拆出一个音节会白赚一份单字权重（比如
/// 把 `jin tian` 拆成 `jin ti an` =「进提案」），不同音节数的得分不可直接比。
/// 按总分合并去重后返回。
#[cfg(test)]
pub fn scored_candidates_multi(
    dict: &Dict,
    scheme: &str,
    segmentations: &[Vec<String>],
    limit: usize,
) -> Vec<(String, f64)> {
    detailed_candidates_multi(dict, scheme, segmentations, None, limit)
        .into_iter()
        .map(|item| (item.text, item.score))
        .collect()
}

/// 带上下文的多切分整句候选（附带词段与总分）。
pub fn detailed_candidates_multi(
    dict: &Dict,
    scheme: &str,
    segmentations: &[Vec<String>],
    prev_word: Option<&str>,
    limit: usize,
) -> Vec<SentenceCandidate> {
    if limit == 0 || segmentations.is_empty() {
        return Vec::new();
    }
    let min_len = segmentations.iter().map(Vec::len).min().unwrap_or(0);
    let mut all: Vec<SentenceCandidate> = Vec::new();
    for syllables in segmentations.iter().filter(|s| s.len() == min_len) {
        all.extend(detailed_candidates(
            dict, scheme, syllables, prev_word, limit,
        ));
    }
    all.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut out: Vec<SentenceCandidate> = Vec::with_capacity(limit);
    for item in all {
        if !out.iter().any(|old| old.text == item.text) {
            out.push(item);
            if out.len() >= limit {
                break;
            }
        }
    }
    if let Some(best) = out.first().map(|item| item.score) {
        out.retain(|item| item.score >= best - SENTENCE_MARGIN);
    }
    out
}

/// 句尾只打了半截时拼整句：`prefix` 是已经解出来的完整音节，`tails` 是
/// 最后一个键可能补成的所有音节（`z` → zai/zan/za…）。
///
/// 跟「每个补全各跑一遍完整 Viterbi」相比，前缀那半截的 DP 只算一次，
/// 每个补全只补最后的边 —— `nawoxmz` 有二十来种补全，这样才不至于
/// 每次按键多花十几毫秒。
#[cfg(test)]
pub fn candidates_with_tail(
    dict: &Dict,
    scheme: &str,
    prefix: &[String],
    tails: &[String],
    limit: usize,
) -> Vec<String> {
    scored_candidates_with_tail(dict, scheme, prefix, tails, limit)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// 跟 [`candidates_with_tail`] 一样，但把分数一起带出来（容错解码要拿它比较不同方案）。
#[cfg(test)]
pub fn scored_candidates_with_tail(
    dict: &Dict,
    scheme: &str,
    prefix: &[String],
    tails: &[String],
    limit: usize,
) -> Vec<(String, f64)> {
    detailed_candidates_with_tail(dict, scheme, prefix, tails, None, limit)
        .into_iter()
        .map(|item| (item.text, item.score))
        .collect()
}

/// 带上下文的半截句尾整句候选（附带词段与总分）。
pub fn detailed_candidates_with_tail(
    dict: &Dict,
    scheme: &str,
    prefix: &[String],
    tails: &[String],
    prev_word: Option<&str>,
    limit: usize,
) -> Vec<SentenceCandidate> {
    let count = prefix.len();
    if count == 0 || tails.is_empty() || limit == 0 {
        return Vec::new();
    }

    let paths = build_paths(dict, scheme, prefix, prev_word);
    let prefix_joined = prefix.join(" ");
    let mut finals: Vec<(Path, String)> = Vec::new();
    for tail in tails {
        let full_code = format!("{prefix_joined} {tail}");
        // 句尾那个词必须含 tail，所以从 start 到句尾正好是「剩下几个前缀音节 + tail」
        for start in 0..=count {
            let len = count + 1 - start;
            if len > MAX_WORD_SYLLABLES {
                continue;
            }
            let mut parts: Vec<&str> = prefix[start..].iter().map(String::as_str).collect();
            parts.push(tail);
            let code = parts.join(" ");
            let raw = dict.exact_sentence_parts(scheme, &code, EDGE_WORDS);
            let mut scored_edges: Vec<(String, f64, f64)> = raw
                .into_iter()
                .map(|(word, base_weight, user_count)| {
                    let (gain, base_gain) = edge_gains(&word, base_weight, user_count);
                    (word, gain, base_gain)
                })
                .collect();
            let top_gain = scored_edges
                .first()
                .map(|(_, gain, _)| *gain)
                .unwrap_or(f64::NEG_INFINITY);
            for (rank, (word, gain, base_gain)) in scored_edges.drain(..).enumerate() {
                let always = rank == 0 || gain >= top_gain - ALT_WORD_MARGIN;
                for path in &paths[start] {
                    let internal_prev = path.words.last().map(String::as_str);
                    let prev = internal_prev.or(prev_word);
                    let (bonus, static_bonus) = bigram_bonus(dict, prev, &word);
                    if !always && bonus == 0.0 {
                        continue;
                    }
                    let internal_static = if internal_prev.is_some() {
                        static_bonus
                    } else {
                        0.0
                    };
                    let mut words = path.words.clone();
                    words.push(word.clone());
                    finals.push((
                        Path {
                            score: path.score + gain + bonus,
                            base_score: path.base_score + base_gain + internal_static,
                            words,
                        },
                        full_code.clone(),
                    ));
                }
            }
        }
    }

    let out = finish_detailed(finals, limit);
    // 明显不如第一名的补全就不列了：`nawoxmz` 该给「那我现在」，
    // 不是「那我先做」「那我先最」这种句尾随便补一个字的噪音
    let best = out
        .first()
        .map(|item| item.score)
        .unwrap_or(f64::NEG_INFINITY);
    out.into_iter()
        .take_while(|item| item.score >= best - TAIL_MARGIN)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict::testing::sample_dict;

    fn syllables(input: &[&str]) -> Vec<String> {
        input.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn 库里没有整词也能拼出句子() {
        // 「你好吗」不在词库里：你好 + 吗 拼出来
        let dict = sample_dict();
        let out = candidates(&dict, "pinyin", &syllables(&["ni", "hao", "ma"]), 3);
        assert_eq!(out[0], "你好吗", "{out:?}");
    }

    #[test]
    fn 优先用长词而不是一个字一个字() {
        // shi + jian：单字「是」「见」的权重加起来比「时间」高，
        // 靠长词奖励才能选对
        let dict = sample_dict();
        let out = candidates(&dict, "pinyin", &syllables(&["shi", "jian"]), 3);
        assert_eq!(out[0], "时间", "{out:?}");
    }

    #[test]
    fn 一元词频模型分不清你号码和你好吗() {
        // 诚实记一笔：`nihaoma` 的两个切法「你好|吗」和「你|号码」在词频模型里
        // 是同一档次（都是 2 个词、3 个字），谁在前面全看库里那两个词的权重谁高，
        // 所以词库里没有整词时可能先给一个不太对的切法。用户选过一次「你好」之后
        // （user_word 加权重），「你好吗」就会翻上来 —— 见 engine 的测试
        let dict = sample_dict();
        let out = candidates(&dict, "pinyin", &syllables(&["ni", "hao", "ma"]), 3);
        assert!(out.contains(&"你好吗".to_string()), "{out:?}");
    }

    #[test]
    fn 两字词加单字也能拼() {
        let dict = sample_dict();
        let out = candidates(&dict, "pinyin", &syllables(&["ni", "hao", "bu"]), 3);
        assert_eq!(out[0], "你好不", "{out:?}");
    }

    #[test]
    fn 一个音节不拼句() {
        let dict = sample_dict();
        assert!(candidates(&dict, "pinyin", &syllables(&["ni"]), 3).is_empty());
    }

    #[test]
    fn 查不到的读音就拼不出来() {
        let dict = sample_dict();
        // 词库里没有任何 qq 相关的词
        assert!(candidates(&dict, "pinyin", &syllables(&["qq", "qq"]), 3).is_empty());
    }

    #[test]
    fn 候选不会重复() {
        let dict = sample_dict();
        let out = candidates(&dict, "pinyin", &syllables(&["ni", "hao"]), 3);
        let mut sorted = out.clone();
        sorted.dedup();
        assert_eq!(sorted, out, "同一个句子不该出现两次：{out:?}");
    }

    #[test]
    fn 半截句尾补全后拼整句() {
        let dict = sample_dict();
        // na wo xian + z：补成 zai 才是「那我现在」，补成 zuo 只是「那我先做」
        let out = candidates_with_tail(
            &dict,
            "pinyin",
            &syllables(&["na", "wo", "xian"]),
            &syllables(&["zuo", "zai"]),
            5,
        );
        assert_eq!(out.first().map(String::as_str), Some("那我现在"), "{out:?}");
        assert!(
            !out.iter().any(|text| text == "那我先做"),
            "差一百多倍的补全不该列出来：{out:?}"
        );
    }

    #[test]
    fn 误选一两次不带偏整句切法() {
        let dict = sample_dict();
        // 用户顺手点过两次「那我先」：单字候选里它该往前挪，
        // 但整句不该因此把「那我现在」挤掉
        dict.note_used("那我先").unwrap();
        dict.note_used("那我先").unwrap();
        let out = candidates_with_tail(
            &dict,
            "pinyin",
            &syllables(&["na", "wo", "xian"]),
            &syllables(&["zai"]),
            5,
        );
        assert_eq!(out.first().map(String::as_str), Some("那我现在"), "{out:?}");

        // 选到第三次，说明是真习惯，整句也跟着调
        dict.note_used("那我先").unwrap();
        let out = candidates_with_tail(
            &dict,
            "pinyin",
            &syllables(&["na", "wo", "xian"]),
            &syllables(&["zai"]),
            5,
        );
        assert_eq!(out.first().map(String::as_str), Some("那我先在"), "{out:?}");
    }

    #[test]
    fn 一个音节加半截也拼句() {
        let dict = sample_dict();
        // 只有一个完整音节时也要能拼：na + 半截 z
        let out = candidates_with_tail(
            &dict,
            "pinyin",
            &syllables(&["na"]),
            &syllables(&["zai", "zuo"]),
            5,
        );
        assert_eq!(out.first().map(String::as_str), Some("那在"), "{out:?}");
    }

    #[test]
    fn 个人bigram让常见搭配胜出() {
        let dict = sample_dict();
        let seq = syllables(&["ni", "hao", "ma"]);
        assert_eq!(candidates(&dict, "pinyin", &seq, 3)[0], "你好吗");
        dict.note_bigram("你", "号码").unwrap();
        dict.note_bigram("你", "号码").unwrap();
        let out = candidates(&dict, "pinyin", &seq, 3);
        assert_eq!(out[0], "你号码", "{out:?}");
    }

    #[test]
    fn 个人bigram能把同音次选词拉进整句() {
        let dict = sample_dict();
        let seq = syllables(&["shi", "hao"]);
        assert_eq!(candidates(&dict, "pinyin", &seq, 3)[0], "是好");
        dict.note_bigram("是", "号").unwrap();
        let out = candidates(&dict, "pinyin", &seq, 3);
        assert_eq!(out[0], "是号", "{out:?}");
    }

    #[test]
    fn 多切分只比较音节数最少的切法() {
        let dict = sample_dict();
        // 2 个音节的 ["ni", "hao"] 不该被更碎的 3 音节切法压过
        let segs = vec![syllables(&["ni", "hao"]), syllables(&["ni", "hao", "ma"])];
        let out = scored_candidates_multi(&dict, "pinyin", &segs, 5);
        assert_eq!(
            out.first().map(|(t, _)| t.as_str()),
            Some("你好"),
            "{out:?}"
        );
    }

    #[test]
    fn 静态二元模型与上文穿透解决同音消歧() {
        let dir = std::env::temp_dir().join(format!("pliers-sent-lm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::dict::testing::keep_dir(dir.clone());
        let path = dir.join("pinyin.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            crate::dict::create_schema(&conn).unwrap();
            // 模拟真实词库里的词频悬殊：在 >> 再，该 >> 改，的 >> 地
            for (code, text, weight) in [
                ("wo", "我", 8_000_000_i64),
                ("zai", "在", 20_000_000),
                ("zai", "再", 2_000_000),
                ("lai", "来", 5_000_000),
                ("gai", "该", 5_000_000),
                ("gai", "改", 1_200_000),
                ("zhe ge", "这个", 3_000_000),
                ("man man", "慢慢", 200_000),
                ("di", "的", 60_000_000),
                ("di", "地", 3_500_000),
            ] {
                conn.execute(
                    "INSERT INTO word (scheme, code, text, weight) VALUES ('pinyin', ?1, ?2, ?3)",
                    rusqlite::params![code, text, weight],
                )
                .unwrap();
            }
            for syl in crate::pinyin::SYLLABLES.split_whitespace() {
                conn.execute(
                    "INSERT INTO syllable (syl) VALUES (?1)",
                    rusqlite::params![syl],
                )
                .unwrap();
            }
        }
        let dict = Dict::open(&path, &dir.join("user.db")).unwrap();

        // 1) 冷启动：我再来 压过 我在来
        let out = detailed_candidates(&dict, "pinyin", &syllables(&["wo", "zai", "lai"]), None, 5);
        assert_eq!(out[0].text, "我再来", "{out:?}");
        assert_eq!(out[0].segments, ["我", "再", "来"]);

        // 2) 冷启动 + 上文穿透：帮我 + 改这个 压过 该这个
        let out = detailed_candidates(
            &dict,
            "pinyin",
            &syllables(&["gai", "zhe", "ge"]),
            Some("帮我"),
            5,
        );
        assert_eq!(out[0].text, "改这个", "{out:?}");
        assert_eq!(out[0].segments, ["改", "这个"]);

        // 3) 冷启动：慢慢地 压过 慢慢的
        let out = detailed_candidates(&dict, "pinyin", &syllables(&["man", "man", "di"]), None, 5);
        assert_eq!(out[0].text, "慢慢地", "{out:?}");
    }
}
