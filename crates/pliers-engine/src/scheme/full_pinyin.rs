//! 全拼方案：`nihao` → 切词 → 查 `ni hao`（支持模糊音扩展与整句候选）。

use super::{FuzzyRules, Scheme, merge, prefix_candidates, push_sentences_with_tail, typo, whole};
use crate::Candidate;
use crate::dict::Dict;
use crate::pinyin::Segmenter;
use crate::sentence;

/// 全拼：`nihao` → 切词 → 查 `ni hao`（可选模糊音扩展与拼写纠错）
pub struct FullPinyin {
    segmenter: Segmenter,
    valid_syllables: std::collections::HashSet<String>,
    fuzzy: FuzzyRules,
    label: Option<String>,
    /// 要不要给"整句"候选（`nihaoma` → 你好吗）
    sentence: bool,
    /// 要不要启用常见拼音误拼自动纠错（如 `gn→ng`、`nihoa→nihao`）
    typo_correct: bool,
}

impl FullPinyin {
    pub fn new(syllables: &[String], sentence: bool) -> Self {
        Self {
            segmenter: Segmenter::new(syllables),
            valid_syllables: syllables.iter().cloned().collect(),
            fuzzy: FuzzyRules::default(),
            label: None,
            sentence,
            typo_correct: true,
        }
    }

    pub fn with_fuzzy(mut self, fuzzy: FuzzyRules) -> Self {
        self.fuzzy = fuzzy;
        self
    }

    pub fn with_typo_correct(mut self, typo_correct: bool) -> Self {
        self.typo_correct = typo_correct;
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
        self.label.clone().unwrap_or_else(|| "全拼".to_string())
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
                for item in sentence::detailed_candidates_multi(
                    dict,
                    self.name(),
                    &complete,
                    prev_word,
                    limit,
                ) {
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

        // 4. 拼写纠错：仅当原始输入无法完整切分出正常音节（且未命中精确整词/整句）时触发，
        //    支持常见误拼（gn→ng / mg→ng / iou→iu / uei→ui / uen→un）与单次相邻字母颠倒（nihoa→nihao）。
        //    正常拼对的候选永远排在前面，纠错结果作为无命中兜底直接顶上。
        let only_interjection_split = !complete.is_empty()
            && complete
                .iter()
                .all(|seq| seq.len() >= 2 && seq.iter().all(|s| s.len() == 1));
        if self.typo_correct && (complete.is_empty() || only_interjection_split) && out.is_empty() {
            let mut corrected = typo::correct_segmentations(input, &self.segmenter, 4);
            if !self.fuzzy.is_empty() && !corrected.is_empty() {
                let mut expanded = Vec::new();
                for seq in &corrected {
                    for variant in self.fuzzy.expand_sequence(seq, &self.valid_syllables, 4) {
                        if !expanded.contains(&variant) {
                            expanded.push(variant);
                            if expanded.len() >= 8 {
                                break;
                            }
                        }
                    }
                }
                corrected = expanded;
            }
            if !corrected.is_empty() {
                let corr_codes: Vec<String> = corrected.iter().map(|s| s.join(" ")).collect();
                let corr_words = merge(dict, self.name(), &corr_codes, limit);
                let mut corr_built: Vec<sentence::SentenceCandidate> = Vec::new();
                if self.sentence {
                    for item in sentence::detailed_candidates_multi(
                        dict,
                        self.name(),
                        &corrected,
                        prev_word,
                        limit,
                    ) {
                        if !corr_built.iter().any(|old| old.text == item.text) {
                            corr_built.push(item);
                            if corr_built.len() >= limit {
                                break;
                            }
                        }
                    }
                }
                for cand in whole(dict, input, corr_words, corr_built) {
                    if !out.iter().any(|c| c.text == cand.text) {
                        out.push(cand);
                    }
                }
            }
        }

        // 5. 全拼首字母简拼（nh → 你好、wsm → 为什么、zmy → 怎么样、jjfa → 解决方案）：
        //    只在「整串全拼（精确词 / 整句 / 补全词 / 纠错词）都查不到」或「只切出单字母感叹音节组合（如 nm → n m）」
        //    时按需触发，确保正常全拼打字（zh / woz / gaiz）零简拼扫描开销，也不干扰任何正常全拼词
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
