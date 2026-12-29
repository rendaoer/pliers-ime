//! 双拼方案（自然码 / 小鹤 / 微软双拼及自定义键位）。

use std::collections::{BTreeMap, HashMap};

use super::{
    Scheme, merge, prefix_candidates, push_sentences, push_sentences_with_tail, whole,
};
use crate::Candidate;
use crate::dict::Dict;
use crate::sentence;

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
pub(super) const NATURAL_FINALS: &[(&str, char)] = &[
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
                out.push((syllables.join(" "), cut));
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
