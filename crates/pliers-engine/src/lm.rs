//! 内置静态中文二元语言模型（Bigram LM）。
//!
//! 为什么需要静态语言模型：
//! 仅靠词频（Unigram）和长词奖励，在冷启动（`user_bigram` 还是空的时候）无法区分同音字词：
//!
//! * `wozailai` → 单字「在」词频远高于「再」，没有二元搭配就会拼成「我在来」而不是「我再来」
//! * `gaizhege` → 「该」词频高于「改」，会拼成「该这个」而不是「改这个」
//! * `manmandi` → 「的」词频远高于「地」，会拼成「慢慢的」而不是「慢慢地」
//! * `zuodehenhao` → 「的」压过「得」，会拼成「做的很好」而不是「做得很好」
//!
//! 做法：将高频中文二元搭配表独立存放在 `data/bigram.toml`，通过 `include_str!` 编进二进制
//! （零外部文件依赖、零 SQL 延迟）：
//!
//! 1. **整句 Viterbi**：查 `(prev, next)` 加分，与个人 `user_bigram` 结合，在冷启动时也能
//!    选出自然的同音字和切词路径；加分幅度控制在 `1.5..=4.5`，绝不会拆碎正常多字词
//!    （`CHAR_BONUS = 22.0`），也容易被个人习惯覆盖。
//! 2. **上下文重排**：把上一个上屏词 `prev_word` 透传到下一轮 Viterbi 起点与单字/整词排序中。
//! 3. **冷启动上屏联想**：`predict = true` 时，如果个人 `user_bigram` 还没攒够，
//!    用这份静态搭配兜底，开箱即用。

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

const BIGRAM_TOML: &str = include_str!("../data/bigram.toml");

#[derive(Deserialize)]
struct BigramFile {
    groups: HashMap<String, Vec<(String, f32)>>,
}

struct StaticLm {
    scores: HashMap<String, HashMap<String, f32>>,
    nexts: HashMap<String, Vec<String>>,
}

fn lm() -> &'static StaticLm {
    static LM: OnceLock<StaticLm> = OnceLock::new();
    LM.get_or_init(|| {
        let file: BigramFile = toml::from_str(BIGRAM_TOML).expect("内置 data/bigram.toml 格式有效");
        let mut scores: HashMap<String, HashMap<String, f32>> =
            HashMap::with_capacity(file.groups.len());
        let mut nexts: HashMap<String, Vec<String>> = HashMap::with_capacity(file.groups.len());
        for (prev, entries) in file.groups {
            let mut next_scores: HashMap<String, f32> = HashMap::with_capacity(entries.len());
            let mut list: Vec<String> = Vec::with_capacity(entries.len());
            for (next, score) in entries {
                next_scores
                    .entry(next.clone())
                    .and_modify(|old| *old = old.max(score))
                    .or_insert(score);
                if !list.contains(&next) {
                    list.push(next);
                }
            }
            scores.insert(prev.clone(), next_scores);
            nexts.insert(prev, list);
        }
        StaticLm { scores, nexts }
    })
}

/// 查静态二元搭配加分（自然对数单位）。没有记录返回 `0.0`。
pub fn bigram_bonus(prev: &str, next: &str) -> f64 {
    lm().scores
        .get(prev)
        .and_then(|map| map.get(next))
        .copied()
        .map(f64::from)
        .unwrap_or(0.0)
}

/// 冷启动上屏后联想：给定上一个词 `prev`，返回最多 `limit` 个常见后续词。
pub fn predictions(prev: &str, limit: usize) -> Vec<String> {
    if prev.is_empty() || limit == 0 {
        return Vec::new();
    }
    lm().nexts
        .get(prev)
        .map(|list| list.iter().take(limit).cloned().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 常见同音消歧搭配有明显加分() {
        assert!(bigram_bonus("再", "来") > 3.0);
        assert!(bigram_bonus("改", "这个") > 3.0);
        assert!(bigram_bonus("帮我", "改") > 3.0);
        assert!(bigram_bonus("慢慢", "地") > 3.5);
        assert!(bigram_bonus("做", "得") > 3.5);
        assert!(bigram_bonus("得", "很") > 3.0);
        assert!(bigram_bonus("写", "代码") > 3.5);
        assert!(bigram_bonus("该", "怎么") > 3.5);
        assert!(bigram_bonus("收到", "消息") > 4.0);
        assert!(bigram_bonus("重试", "一下") > 4.0);
        assert!(bigram_bonus("事先", "制定") > 4.0);
        assert!(bigram_bonus("反映", "问题") > 4.0);
        assert_eq!(bigram_bonus("不存在的前词", "后词"), 0.0);
    }

    #[test]
    fn 冷启动联想能给出高频后继词() {
        let next = predictions("帮我", 5);
        assert!(!next.is_empty());
        assert!(next.contains(&"改".to_string()), "{next:?}");
        assert!(predictions("不存在", 5).is_empty());
    }

    #[test]
    fn 静态加分封顶且远低于长词奖励() {
        let data = lm();
        assert!(data.scores.len() >= 280);
        // 确保不会因为静态 bigram 分过高而把多字词拆碎
        for (prev, entries) in &data.scores {
            assert!(!prev.is_empty());
            for (next, &score) in entries {
                assert!(!next.is_empty());
                assert!(
                    score > 0.0 && score <= 4.5,
                    "({prev:?}, {next:?}) 分数 {score} 越界"
                );
            }
        }
    }
}
