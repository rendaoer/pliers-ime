//! 双拼方案解码与候选词生成（支持模糊音、漏键容错、相邻键颠倒纠错与音节分隔展示）。

use std::collections::{HashMap, HashSet};

use super::fuzzy::FuzzyRules;
use super::layout::{LENIENT_ALTERNATIVES, Layout, UNENCODABLE, ZERO_INITIAL_FULL};
use super::{Scheme, merge, prefix_candidates, push_sentences, push_sentences_with_tail, whole};
use crate::Candidate;
use crate::dict::Dict;
use crate::sentence;

/// 容错解码结果：已解音节列表（通配位置为空串）、通配位置与首键、末尾半个键
pub(super) struct LenientDecode {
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
    /// 词库内全部合法音节（模糊音展开时过滤非法音节用）
    valid_syllables: HashSet<String>,
    /// 可选模糊音规则（双向互通，如 `zh=z`、`in=ing`）
    fuzzy: FuzzyRules,
    /// 这套键位用到分号吗（微软双拼的 ing 在分号上）
    semicolon: bool,
    /// 要不要给"整句"候选（`nihcma` → 你好吗）
    sentence: bool,
    /// 是否启用双拼相邻键误颠倒纠错（如小鹤 `nich` → `nihc` → 你好）
    typo_correct: bool,
    /// 可选自定义展示名
    label: Option<String>,
}

impl DoublePinyin {
    pub fn new(layout: Layout, syllables: &[String], sentence: bool) -> Self {
        let mut by_code = HashMap::with_capacity(syllables.len() * 2);
        let mut by_first: HashMap<char, Vec<String>> = HashMap::new();
        let valid_syllables: HashSet<String> = syllables.iter().cloned().collect();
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
            valid_syllables,
            fuzzy: FuzzyRules::default(),
            semicolon,
            sentence,
            typo_correct: true,
            label: None,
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

    /// 两键码 → 音节（`ni` → `ni`，`hc` → `hao`）
    pub fn decode_syllable(&self, code: &str) -> Option<&str> {
        self.by_code.get(code).map(String::as_str)
    }

    /// 按模糊音展开完整音节序列（无模糊音时原样返回单元素 Vec）
    fn expand_fuzzy(&self, seq: &[String], max_out: usize) -> Vec<Vec<String>> {
        if self.fuzzy.is_empty() || seq.is_empty() {
            return vec![seq.to_vec()];
        }
        self.fuzzy
            .expand_sequence(seq, &self.valid_syllables, max_out)
    }

    /// 按模糊音展开单音节候选列表（供尾键补全用）
    fn expand_tails(&self, tails: &[String]) -> Vec<String> {
        if self.fuzzy.is_empty() {
            return tails.to_vec();
        }
        let mut out = Vec::with_capacity(tails.len());
        for syl in tails {
            for variant in
                self.fuzzy
                    .expand_sequence(std::slice::from_ref(syl), &self.valid_syllables, 6)
            {
                if let Some(first) = variant.into_iter().next()
                    && !out.contains(&first)
                {
                    out.push(first);
                }
            }
        }
        out
    }

    /// 把输入两个一组解成音节。
    ///
    /// 返回 `None` 表示这串键里有解不出音节的组（整个输入作废）；
    /// 否则是「已经解出来的音节」+「最后剩下的那半截键」
    pub(super) fn decode_pairs(&self, input: &str) -> Option<(Vec<String>, Option<char>)> {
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

    /// 双拼单次相邻键颠倒纠错：仅在严格解码失败时调用。
    /// 尝试交换相邻两个字符（例如小鹤 `ch` → `hc` [hao]、`nich` → `nihc` [ni hao]、
    /// `nhic` → `nihc` [ni hao]），返回所有能被完整解出成对音节的切分序列。
    fn decode_transposed(&self, input: &str, max_out: usize) -> Vec<Vec<String>> {
        let chars: Vec<char> = input.chars().collect();
        if !self.typo_correct
            || chars.len() < 2
            || !chars.len().is_multiple_of(2)
            || chars.len() > 16
        {
            return Vec::new();
        }
        let mut out: Vec<Vec<String>> = Vec::new();
        for i in 0..chars.len() - 1 {
            if chars[i] == chars[i + 1] {
                continue;
            }
            let mut swapped = chars.clone();
            swapped.swap(i, i + 1);
            let candidate: String = swapped.into_iter().collect();
            if let Some((syllables, None)) = self.decode_pairs(&candidate)
                && !syllables.is_empty()
            {
                for seq in self.expand_fuzzy(&syllables, 4) {
                    if !out.contains(&seq) {
                        out.push(seq);
                        if out.len() >= max_out {
                            return out;
                        }
                    }
                }
            }
        }
        out
    }

    /// 容错解码：两键一组解到某一组**解不出音节**时，假设用户漏打了那个音节的第二个键
    ///（只打了声母），把那个键当成「通配音节」，接着往后解。
    ///
    /// 严格解码里，一处漏打会让后面所有两键组整体错位、整串作废 ——
    /// `n` + `hc` + `ma`（想打 ni hao ma，漏了 i）会变成 `nh` `cm` `a`，什么联想都没了。
    /// 这里只容忍**一处**：多了排列组合会爆，而且两处以上多半是乱敲。
    ///
    /// 返回 `(音节们（通配位置是空串）, 通配的位置和它的首键, 末尾剩的半个键)`
    pub(super) fn decode_lenient(&self, input: &str) -> Option<LenientDecode> {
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
            .map(|key| {
                let raw = self.by_first.get(&key).cloned().unwrap_or_default();
                self.expand_tails(&raw)
            })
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
        let mut seen = HashSet::new();
        out.retain(|item| seen.insert(item.text.clone()));
        out.truncate(limit);
        out
    }

    /// 分段上屏用的前缀码：双拼两键一个音节，所以前缀只切在偶数长度上。
    /// 返回 `(码, 吃了几个字符)`，长的在前
    pub(super) fn prefix_codes(&self, input: &str) -> Vec<(String, usize)> {
        let mut out = Vec::new();
        let chars = input.chars().count();
        let mut cut = chars.saturating_sub(1);
        // 一路切到 2 个键（一个音节）—— 分词最低到单字
        while cut >= 2 {
            let head: String = input.chars().take(cut).collect();
            if let Some((syllables, None)) = self.decode_pairs(&head)
                && !syllables.is_empty()
            {
                for seq in self.expand_fuzzy(&syllables, 4) {
                    let code = seq.join(" ");
                    if !out.iter().any(|(old, c)| old == &code && *c == cut) {
                        out.push((code, cut));
                    }
                }
            }
            cut -= 1;
        }
        out
    }

    /// 输入 → 要查的拼音码
    pub(super) fn lookup_codes(&self, input: &str) -> Vec<String> {
        let Some((complete, tail)) = self.decode_pairs(input) else {
            return Vec::new();
        };
        let expanded_prefixes = if complete.is_empty() {
            vec![Vec::new()]
        } else {
            self.expand_fuzzy(&complete, 8)
        };
        let Some(first) = tail else {
            // 正好解完，不再往后联想（跟全拼一个规矩：打 ni 就只查 ni）
            return expanded_prefixes
                .into_iter()
                .map(|seq| seq.join(" "))
                .collect();
        };

        // 剩一个键：把它当作某个音节的第一个键，枚举可能的音节
        let raw_tails: Vec<String> = self.by_first.get(&first).cloned().unwrap_or_default();
        let tails = self.expand_tails(&raw_tails);
        let mut codes = Vec::new();
        'outer: for prefix in &expanded_prefixes {
            let head = prefix.join(" ");
            for syllable in &tails {
                let code = if head.is_empty() {
                    syllable.clone()
                } else {
                    format!("{head} {syllable}")
                };
                if !codes.contains(&code) {
                    codes.push(code);
                    if codes.len() >= crate::pinyin::MAX_CODES {
                        break 'outer;
                    }
                }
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
        // 双拼两键一个音节：
        // 1) 正好两两解完（偶数键，如 `nihc`）→ 正在打中文；
        // 2) 前面成对音节全合法，且末尾奇数键是辅音声母（如打“我们” `womf` 敲到 `wom`、
        //    打“可以” `keyi` 敲到 `key`、打“这个” `vege` 敲到 `veg`）→ 仍在打中文，
        //    不让英文补全在奇数键时闪跳抢首位；
        // 3) 末尾为元音零声母（如小鹤 `hello` = `he`+`liang`+`o`）或含非法键组（如 `rust`/`nixos`）
        //    返回 false，正常放行英文补全。
        match self.decode_pairs(input) {
            Some((_, None)) => true,
            Some((complete, Some(tail))) => {
                !complete.is_empty()
                    && self.by_first.contains_key(&tail)
                    && !matches!(tail, 'a' | 'e' | 'o')
            }
            None => false,
        }
    }

    fn format_preedit(&self, input: &str, cursor_char: usize) -> Option<(String, usize)> {
        let chars: Vec<char> = input.chars().collect();
        if chars.len() <= 2 {
            return None;
        }
        let clamped_cursor = cursor_char.min(chars.len());
        let mut out = String::with_capacity(input.len() + chars.len() / 2);
        let mut mapped_cursor = 0usize;
        for (i, &ch) in chars.iter().enumerate() {
            if i == clamped_cursor {
                mapped_cursor = out.len();
            }
            if i > 0 && i % 2 == 0 {
                out.push(' ');
            }
            out.push(ch);
        }
        if clamped_cursor == chars.len() {
            mapped_cursor = out.len();
        }
        Some((out, mapped_cursor))
    }

    fn pinyin_hint(&self, input: &str) -> Option<String> {
        let (complete, tail) = self.decode_pairs(input)?;
        if complete.is_empty() {
            return None;
        }
        let mut hint = complete.join(" ");
        if let Some(ch) = tail {
            hint.push(' ');
            hint.push(ch);
        }
        // 与分组原文完全一致时（如纯 `ni`）无需重复提示
        let grouped = self
            .format_preedit(input, 0)
            .map(|(s, _)| s)
            .unwrap_or_else(|| input.to_string());
        (hint != grouped).then_some(hint)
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
        let mut words = merge(dict, self.name(), &codes, limit);
        // 整句候选：键正好两两解完（一组一个音节）时才有得拼，并透传上文 prev_word
        let mut built: Vec<sentence::SentenceCandidate> = Vec::new();
        match self.decode_pairs(input) {
            Some((syllables, None)) if self.sentence && syllables.len() >= 2 => {
                let expanded = self.expand_fuzzy(&syllables, 8);
                if expanded.len() <= 1 {
                    push_sentences(&mut built, dict, self.name(), &syllables, prev_word, limit);
                } else {
                    for item in sentence::detailed_candidates_multi(
                        dict,
                        self.name(),
                        &expanded,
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
                }
            }
            // 最后还剩一个键（`nawoxmz` 的 `z`）：每种补全都当句尾拼一次
            Some((syllables, Some(first))) if self.sentence && !syllables.is_empty() => {
                let raw_tails: Vec<String> = self.by_first.get(&first).cloned().unwrap_or_default();
                let tails = self.expand_tails(&raw_tails);
                for prefix in self.expand_fuzzy(&syllables, 4) {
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
            // 严格解码失败（某一组解不出音节）：先试单次相邻键颠倒纠错（如 `nich`→`nihc`），
            // 再合并漏键容错整句（如 `nawoxzd`→`那我现在`）
            None => {
                let transposed = self.decode_transposed(input, 4);
                if !transposed.is_empty() {
                    let corr_codes: Vec<String> = transposed.iter().map(|s| s.join(" ")).collect();
                    words = merge(dict, self.name(), &corr_codes, limit);
                    if self.sentence {
                        let multi_syl: Vec<Vec<String>> =
                            transposed.into_iter().filter(|s| s.len() >= 2).collect();
                        if !multi_syl.is_empty() {
                            for item in sentence::detailed_candidates_multi(
                                dict,
                                self.name(),
                                &multi_syl,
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
                        }
                    }
                }
                if self.sentence {
                    for item in self.lenient_sentences(dict, input, prev_word, limit) {
                        if !built.iter().any(|old| old.text == item.text) {
                            built.push(item);
                        }
                    }
                }
            }
            _ => {}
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
