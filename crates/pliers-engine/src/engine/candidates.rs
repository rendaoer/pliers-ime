//! 候选池生成：融合输入方案查词、英文补全、自定义短语、动态日期时间、计算器与符号模式。

use super::Engine;
use crate::{Candidate, calc, dict, snippets, symbols};

/// 英文补全和中文候选交错着排：英文第一个打头（这串字母都不像拼音了，
/// 英文最可能是想要的），之后中文、英文轮流 —— `hel` 排成
/// help 合理 hello 荷兰 hell …，而不是五个英文一排、中文全挤在后面。
///
/// 两边各自的内部顺序不变；一边排空了，另一边接着往下排
pub(super) fn mix(english: Vec<Candidate>, chinese: Vec<Candidate>) -> Vec<Candidate> {
    let mut out = Vec::with_capacity(english.len() + chinese.len());
    let mut english = english.into_iter();
    let mut chinese = chinese.into_iter();
    out.extend(english.next());
    loop {
        let c = chinese.next();
        let e = english.next();
        if c.is_none() && e.is_none() {
            break;
        }
        out.extend(c);
        out.extend(e);
    }
    out
}

impl Engine {
    /// 问方案要候选。查一次库，把候选池灌满（只在输入变了的时候调 ——
    /// 翻页/换选中都只是挪游标，不重新查）。
    ///
    /// 一个都查不到时**不会让候选池空着**：把原文当成一个候选贴出来（[`Candidate::raw`]）。
    /// 这样候选框始终有东西显示 —— 在终端这类不画预编辑的应用里，
    /// 空候选框看起来就像"输入法没反应"；空格照样把原文交出去
    pub(super) fn refresh_pool(&mut self) {
        if self.buffer.is_empty() {
            self.pool.clear();
            return;
        }
        if self.in_calc_mode() {
            self.pool = calc::candidates(&self.buffer)
                .into_iter()
                .map(|text| Candidate::whole(text, &self.buffer).as_raw())
                .collect();
            self.pool.truncate(self.pool_size);
            return;
        }
        if self.in_symbol_mode() {
            self.pool = self.symbol_candidates();
            self.pool.truncate(self.pool_size);
            return;
        }
        if self.literal() {
            // 带大写的串（`nN`、`heL`、`nixOS`）不再匹配中文拼音，
            // 但保留原文在选词框首位（并附带大小写感知的英文补全），不让选词框消失
            self.pool = self.literal_candidates();
            self.inject_dynamic_datetime();
            self.inject_snippets();
            self.pool.truncate(self.pool_size);
            return;
        }
        // 若含反引号 `` ` `` 辅助码后缀（如 `ni`r`），拆出主编码与形码过滤串
        let aux_split: Option<(String, String)> = self
            .split_aux_buffer()
            .map(|(m, a)| (m.to_string(), a.to_string()));
        let query_buf: String = aux_split
            .as_ref()
            .map_or_else(|| self.buffer.clone(), |(m, _)| m.clone());
        let query_limit = if aux_split.is_some() {
            self.pool_size.max(120)
        } else {
            self.pool_size
        };

        // 1) 用户自己拼过的整串（分段挑出来的句子）：这是他自己的选择，排最前
        self.pool = self
            .dict
            .phrases(&query_buf, self.limit)
            .into_iter()
            .map(|text| Candidate::whole(text, &query_buf).learned())
            .collect();
        // 2) 英文补全：只有这串字母**不像拼音**的时候才给（`shou` 不该冒出 `should`）。
        //    辅助码模式下跳过英文补全，专注过滤中文重码字
        let english = if aux_split.is_some() {
            Vec::new()
        } else {
            self.english_candidates()
        };
        // 3) 方案给的：整词、整句、以及"只匹配前面一段"的候选（带 consumed），并透传上文词
        let mut chinese = self.scheme.candidates_with_context(
            &self.dict,
            &query_buf,
            self.prev_word.as_deref(),
            query_limit,
        );
        // 有上文时，按「个人整词 bigram 优先 + 强静态二元搭配」把匹配上文的整串候选往前挪
        //（绝不把分段候选顶到整词前面；也不按整句首字 `segments[0]` 抢位，避免「的 → 是」
        // 把单字拆出的「是后/是见」顶到「时候/时间」前面 —— 整句首词衔接已由 Viterbi 内部处理）
        if let Some(prev) = self.prev_word.as_deref() {
            let buffer_chars = query_buf.chars().count();
            let whole_end = chinese
                .iter()
                .take_while(|c| c.consumed >= buffer_chars)
                .count();
            // 先判定是否有搭配加分。绝大部分候选没有加分，无需逐个查基础权重。
            // 将排序键预计算一次，保持同分候选原有顺序。
            let top = chinese.first().and_then(|c| {
                c.code
                    .as_deref()
                    .map(|code| (code.to_owned(), c.text.clone()))
            });
            let top_base = std::cell::OnceCell::new();
            chinese[..whole_end].sort_by_cached_key(|c| {
                let whole_cnt = self.dict.bigram_count(prev, &c.text);
                let score = if whole_cnt > 0 {
                    10_000 + whole_cnt.min(dict::USER_BOOST_CAP) * 100
                } else {
                    let static_b = self.dict.static_bigram_bonus(prev, &c.text);
                    if static_b >= 2.8 {
                        (static_b * 100.0) as i64
                    } else {
                        0
                    }
                };
                if score == 0 {
                    return std::cmp::Reverse(0);
                }
                // 单字多音字保护：若该字从未在当前读音下被选过，且要么只在别的读音下用过
                //（如 `ne`→呢 不该在「的 + ni」时顶掉「你」），要么当前读音基础权重极冷门
                //（< 首位权重的 1/20），则不允许上文 bigram 把它跨读音提权到首位
                if c.text.chars().count() == 1
                    && let Some(code) = c.code.as_deref()
                {
                    if self.dict.has_only_other_code_usage(code, &c.text) {
                        return std::cmp::Reverse(0);
                    }
                    let top_base = *top_base.get_or_init(|| {
                        top.as_ref()
                            .and_then(|(key, text)| {
                                self.dict.base_weight(self.scheme.name(), key, text)
                            })
                            .unwrap_or(0)
                    });
                    if top_base > 0
                        && self.dict.boost_count_for(code, &c.text) == 0
                        && self
                            .dict
                            .base_weight(self.scheme.name(), code, &c.text)
                            .is_some_and(|w| w.saturating_mul(20) < top_base)
                    {
                        return std::cmp::Reverse(0);
                    }
                }
                std::cmp::Reverse(score)
            });
        }
        for candidate in mix(english, chinese) {
            if !self.pool.iter().any(|old| old.text == candidate.text) {
                self.pool.push(candidate);
            }
        }
        // 辅助码后缀过滤：把命中形码的候选置顶，并把所有整串候选的 consumed 对齐整条 buffer
        //（确保选词上屏时连同 `` `r `` 一并吃掉）
        if let Some((_, aux_filter)) = aux_split.as_ref() {
            let full_len = self.buffer.chars().count();
            let main_len = query_buf.chars().count();
            for cand in &mut self.pool {
                if cand.consumed >= main_len {
                    cand.consumed = full_len;
                }
            }
            if !aux_filter.is_empty() && !self.aux_table.is_empty() {
                let mut matched: Vec<Candidate> = Vec::new();
                let mut rest: Vec<Candidate> = Vec::new();
                for cand in self.pool.drain(..) {
                    if !cand.raw
                        && !cand.english
                        && self.aux_table.matches_word(&cand.text, aux_filter)
                    {
                        matched.push(cand);
                    } else {
                        rest.push(cand);
                    }
                }
                if !matched.is_empty() {
                    self.pool = matched;
                } else {
                    // 没筛出任何字时保留原候选列表，避免候选框发空
                    self.pool = rest;
                }
            }
        }
        // 用户按 Del 删过的：这串键上不再出现。
        // 但**词库里本来就有**的候选不受影响 —— 那些删不掉（早先版本误删留下的黑名单
        // 也就自动失效了，不用手工清库）
        let hidden = self.dict.hidden(&query_buf);
        if !hidden.is_empty() {
            self.pool
                .retain(|candidate| candidate.from_dict || !hidden.contains(&candidate.text));
        }
        // 过滤当前系统字体完全渲染不出来的极生僻字（避免候选框出现「口中间一个叉」豆腐块）；
        // 始终保留原文、英文词与用户自造词，且若全都被滤空则退回保留原候选列表。
        if let Some(can_render) = self.glyph_filter.as_deref() {
            let has_renderable = self
                .pool
                .iter()
                .any(|c| c.raw || c.english || c.learned || can_render(&c.text));
            if has_renderable {
                self.pool
                    .retain(|c| c.raw || c.english || c.learned || can_render(&c.text));
            }
        }
        self.pool.truncate(self.pool_size);
        // 一个候选都没有：把原文贴出来（见函数头的说明）。注意不能在这里
        // 借 `self.buffer` 的同时改 `self.pool`，先克隆一份
        if self.pool.is_empty() {
            let text = self.buffer.clone();
            self.pool
                .push(Candidate::whole(text.clone(), &text).as_raw());
        }
        // 命中时间/日期/星期/uuid/iso 等内置动态触发词与用户自定义短语时，
        // 注入实时结果（不写入 user.db）；辅助码精确筛字时跳过注入，避免干扰单字筛选
        if aux_split.is_none() {
            self.inject_dynamic_datetime();
            self.inject_snippets();
            self.pool.truncate(self.pool_size);
        }
    }

    /// 注入自定义短语（匹配当前输入串或首位候选词）：
    /// - 若当前仅有原文兜底（如 `shrug`、`myaddr`），短语排第 1 位，空格直接上屏；
    /// - 若已有正常中/英文词（如 `mail`、`邮箱`），短语排第 2 位，不抢占常规选词。
    fn inject_snippets(&mut self) {
        if self.snippets.is_empty() {
            return;
        }
        let buffer_chars = self.buffer.chars().count();
        let top = self
            .pool
            .first()
            .filter(|c| c.consumed >= buffer_chars)
            .map(|c| c.text.as_str());
        let dt = self.dict.local_datetime(0);
        let hits = self.snippets.lookup(&self.buffer, top, dt);
        if hits.is_empty() {
            return;
        }
        let only_raw = self.pool.len() == 1 && self.pool[0].raw;
        let mut insert_at = if only_raw { 0 } else { 1.min(self.pool.len()) };
        for text in hits {
            if !self.pool.iter().any(|old| old.text == text) {
                self.pool
                    .insert(insert_at, Candidate::whole(text, &self.buffer).as_raw());
                insert_at += 1;
            }
        }
    }

    /// 动态时间/日期/开发者模板候选：输入「时间/日期/今天/明天/昨天/现在/星期/周几/时间戳」或英文
    /// `time`/`date`/`today`/`tomorrow`/`yesterday`/`now`/`datetime`/`week`/`timestamp`/`iso`/`uuid`
    /// （不区分大小写）时，在次位（第 2 位起）插入实时生成的结果，不抢占第 1 位，也不记入用户词频。
    fn inject_dynamic_datetime(&mut self) {
        let Some(first) = self.pool.first() else {
            return;
        };
        let buffer_chars = self.buffer.chars().count();
        if first.consumed < buffer_chars {
            return;
        }
        let top = first.text.as_str();
        let lower_buf = self.buffer.to_ascii_lowercase();
        let kind = match (top, lower_buf.as_str()) {
            ("时间", _) | (_, "time") => Some(DateTimeKind::Time),
            ("现在", _) | (_, "now" | "datetime") => Some(DateTimeKind::DateTime),
            ("日期" | "今天", _) | (_, "date" | "today") => Some(DateTimeKind::Date(0)),
            ("明天", _) | (_, "tomorrow") => Some(DateTimeKind::Date(1)),
            ("昨天", _) | (_, "yesterday") => Some(DateTimeKind::Date(-1)),
            ("星期" | "周几" | "星期几", _) | (_, "week" | "weekday") => {
                Some(DateTimeKind::Weekday)
            }
            ("时间戳", _) | (_, "timestamp") => Some(DateTimeKind::Timestamp),
            (_, "iso") => Some(DateTimeKind::Iso),
            (_, "uuid") => Some(DateTimeKind::Uuid),
            _ => None,
        };
        let Some(kind) = kind else {
            return;
        };
        let formatted = match kind {
            DateTimeKind::Uuid => vec![snippets::generate_uuid_v4()],
            _ => {
                let offset = match kind {
                    DateTimeKind::Date(d) => d,
                    _ => 0,
                };
                let Some(dt) = self.dict.local_datetime(offset) else {
                    return;
                };
                format_dynamic_datetime(kind, dt)
            }
        };
        let mut insert_at = 1usize;
        for text in formatted {
            if !self.pool.iter().any(|old| old.text == text) {
                self.pool
                    .insert(insert_at, Candidate::whole(text, &self.buffer).as_raw());
                insert_at += 1;
            }
        }
    }

    /// `/` 快捷符号、动态命令与 `/单词` 补全候选生成。
    fn symbol_candidates(&mut self) -> Vec<Candidate> {
        let rest = self.buffer.strip_prefix('/').unwrap_or("");
        let lower_rest = rest.to_ascii_lowercase();

        // 英文词库前缀补全（供 `/单词` 补全使用，如 `/comp` → `/compact`、`/compile`）
        let english_completions: Vec<String> = if lower_rest.len() >= 2
            && !symbols::is_path_like(&self.buffer)
            && lower_rest.bytes().all(|b| b.is_ascii_alphabetic())
        {
            self.english
                .as_ref()
                .map(|words| words.candidates(&lower_rest, 24))
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        // 查用户历史上选过的 `/命令` 频率，让常用命令自动浮到最前面
        let command_boosts = if !lower_rest.is_empty() && !symbols::is_path_like(&self.buffer) {
            let mut keys: Vec<String> = Vec::new();
            for &cmd in symbols::slash_commands() {
                if cmd.starts_with(&lower_rest) {
                    keys.push(format!("/{cmd}"));
                }
            }
            for word in &english_completions {
                let cmd = format!("/{}", word.to_ascii_lowercase());
                if !keys.contains(&cmd) {
                    keys.push(cmd);
                }
            }
            if keys.is_empty() {
                std::collections::HashMap::new()
            } else {
                self.dict.boosts(&keys)
            }
        } else {
            std::collections::HashMap::new()
        };

        let mut items: Vec<Candidate> = Vec::new();

        // 精确命中动态命令（`/time`、`/date`、`/week`、`/ts`、`/iso`、`/uuid`）时，把实时值放最前
        if let Some(dyn_kind) = symbols::match_dynamic(&self.buffer) {
            let dt_kind = match dyn_kind {
                symbols::SlashDynamic::Time => DateTimeKind::Time,
                symbols::SlashDynamic::Date => DateTimeKind::Date(0),
                symbols::SlashDynamic::Week => DateTimeKind::Weekday,
                symbols::SlashDynamic::Timestamp => DateTimeKind::Timestamp,
                symbols::SlashDynamic::Iso => DateTimeKind::Iso,
                symbols::SlashDynamic::Uuid => DateTimeKind::Uuid,
            };
            let formatted = match dt_kind {
                DateTimeKind::Uuid => vec![snippets::generate_uuid_v4()],
                _ => self
                    .dict
                    .local_datetime(0)
                    .map(|dt| format_dynamic_datetime(dt_kind, dt))
                    .unwrap_or_default(),
            };
            for val in formatted {
                items.push(Candidate::whole(val, &self.buffer).as_raw());
            }
        }

        let entries = symbols::resolve(&self.buffer, &english_completions, &command_boosts);
        for entry in entries {
            let cand = match entry {
                symbols::SlashEntry::Text(text) => Candidate::whole(text, &self.buffer).as_raw(),
                symbols::SlashEntry::Command(cmd) => Candidate::whole(cmd, &self.buffer).english(),
                symbols::SlashEntry::Category { label, expand_to } => {
                    Candidate::whole(label, &self.buffer).with_expand(expand_to)
                }
            };
            if !items.iter().any(|old| old.text == cand.text) {
                items.push(cand);
            }
        }

        if let Some(can_render) = self.glyph_filter.as_deref() {
            let raw_buf = self.buffer.as_str();
            let has_any = items.iter().any(|c| {
                c.text == raw_buf || c.expand_buffer.is_some() || c.english || can_render(&c.text)
            });
            if has_any {
                items.retain(|c| {
                    c.text == raw_buf
                        || c.expand_buffer.is_some()
                        || c.english
                        || can_render(&c.text)
                });
            }
        }
        items
    }

    /// 英文补全候选，接进候选池（在"用户自己拼的句子"之后、方案的中文候选之前）。
    ///
    /// 三个前提，缺一不可：
    ///
    /// 1. `[english] enabled = true`（关掉就一个都不出）；
    /// 2. 这串字母**不像拼音**（[`Scheme::looks_pinyin`]）—— 打 `shou` 是在打「手」，
    ///    不该冒出 `should`；打 `hello` 切不出音节，才轮到英文；
    /// 3. 至少两个字母（一个字母永远是拼音的"首字母联想"：`n` 要出你/那/年）；
    ///    两个字母时还至少要有一个元音/半元音 —— `nh`、`wm`、`bj` 这种纯辅音串
    ///    多半是在打简拼或者打错了，拿 `nhs`、`bjorn` 来补全是帮倒忙；
    ///    `go`、`my` 这种照常给
    ///
    /// 排序：用户选过的排前面（跟中文共用 `user_word` 那张表），其余按词频 ——
    /// 词表本身就是按词频排的，所以只要稳定地按"用过没有/用过几次"排一遍就够了
    fn english_candidates(&mut self) -> Vec<Candidate> {
        let Some(words) = &self.english else {
            return Vec::new();
        };
        let letters = self.buffer.chars().count();
        let vowel = self
            .buffer
            .chars()
            .any(|c| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y'));
        if letters < 2 || self.scheme.looks_pinyin(&self.buffer) || (letters == 2 && !vowel) {
            return Vec::new();
        }
        // 用户按 Del 删过的英文词（黑名单按小写归一化记，不管当前打的是 `con`/`Con`/`ios`/`iOS`）
        let hidden = self.dict.hidden(dict::ENGLISH_HIDE_KEY);
        let mut hits: Vec<(String, i64)> = words
            .candidates(&self.buffer, self.english_limit + hidden.len())
            .into_iter()
            .filter(|word| !hidden.contains(&word.to_ascii_lowercase()))
            .map(|word| (word, 0))
            .collect();
        hits.truncate(self.english_limit);
        if hits.is_empty() {
            return Vec::new();
        }
        let mut keys: Vec<String> = Vec::with_capacity(hits.len() * 2);
        for (word, _) in &hits {
            keys.push(word.clone());
            let lower = word.to_ascii_lowercase();
            if lower != *word {
                keys.push(lower);
            }
        }
        let boosts = self.dict.boosts(&keys);
        for (word, count) in &mut hits {
            let exact = boosts.get(word).copied().unwrap_or(0);
            let lower = boosts.get(&word.to_ascii_lowercase()).copied().unwrap_or(0);
            *count = exact.max(lower);
        }
        // 精确匹配最优先（如打 `nix` 时 `nix` 始终排在 `NixOS` 前面，即使之前选过多次 `NixOS`）；
        // 其余前缀补全按用户使用次数优先，同次数保持词频顺序
        hits.sort_by_key(|(word, count)| {
            (
                !word.eq_ignore_ascii_case(&self.buffer),
                std::cmp::Reverse(*count),
            )
        });
        let mut out: Vec<Candidate> = hits
            .into_iter()
            .map(|(word, _)| Candidate::whole(word, &self.buffer).english())
            .collect();
        // 英文精确词对应的 Emoji（来自 `cn-emoji` 词包的 `scheme = 'english'` 条目）：
        // 排在首位精确英文词之后，不抢占英文第 1 候选
        let lower = self.buffer.to_ascii_lowercase();
        let emojis = self.dict.exact("english", &lower, 3);
        if !emojis.is_empty() {
            let insert_at = usize::from(!out.is_empty());
            for (offset, (emoji, _)) in emojis.into_iter().enumerate() {
                if !out.iter().any(|old| old.text == emoji) {
                    out.insert(
                        insert_at + offset,
                        Candidate::whole(emoji, &self.buffer)
                            .from_dict()
                            .with_code(lower.clone()),
                    );
                }
            }
        }
        out
    }

    /// 大小写混合串的选词框候选：原文稳居第 1 项（空格直接原样上屏），
    /// 若为纯字母且开启英文补全，附加大小写感知的英文词表补全。
    fn literal_candidates(&mut self) -> Vec<Candidate> {
        let mut out = vec![Candidate::whole(self.buffer.clone(), &self.buffer).as_raw()];
        if self.buffer.len() < 2 || !self.buffer.bytes().all(|b| b.is_ascii_alphabetic()) {
            return out;
        }
        let Some(words) = &self.english else {
            return out;
        };
        let lower = self.buffer.to_ascii_lowercase();
        let hidden = self.dict.hidden(dict::ENGLISH_HIDE_KEY);
        let mut hits: Vec<(String, i64)> = words
            .candidates(&lower, self.english_limit + hidden.len())
            .into_iter()
            .filter(|word| !hidden.contains(&word.to_ascii_lowercase()))
            .map(|word| (word, 0))
            .collect();
        hits.truncate(self.english_limit);
        if hits.is_empty() {
            return out;
        }
        let mut keys: Vec<String> = Vec::with_capacity(hits.len() * 2);
        for (word, _) in &hits {
            keys.push(word.clone());
            let low = word.to_ascii_lowercase();
            if low != *word {
                keys.push(low);
            }
        }
        let boosts = self.dict.boosts(&keys);
        for (word, count) in &mut hits {
            let exact = boosts.get(word).copied().unwrap_or(0);
            let low = boosts.get(&word.to_ascii_lowercase()).copied().unwrap_or(0);
            *count = exact.max(low);
        }
        hits.sort_by_key(|(word, count)| {
            (
                !word.eq_ignore_ascii_case(&lower),
                std::cmp::Reverse(*count),
            )
        });

        let all_upper = self.buffer.bytes().all(|b| b.is_ascii_uppercase());
        // 大小写混合/全大写精确匹配英文表情词时（如 `OK`、`Fire`、`LOL`），把表情排在原文后第 2 位
        for (emoji, _) in self.dict.exact("english", &lower, 2) {
            if !out.iter().any(|old| old.text == emoji) {
                out.push(
                    Candidate::whole(emoji, &self.buffer)
                        .from_dict()
                        .with_code(lower.clone()),
                );
            }
        }
        for (word, _) in hits {
            let has_canonical_upper = word.bytes().any(|b| b.is_ascii_uppercase());
            let styled = if all_upper {
                word.to_ascii_uppercase()
            } else if has_canonical_upper {
                // 词表自带规范大小写（如 iOS / Linux / macOS / NixOS / GitHub）时直接用规范形式
                word.clone()
            } else {
                format!("{}{}", self.buffer, &word[self.buffer.len()..])
            };
            if !out.iter().any(|c| c.text == styled) {
                out.push(Candidate::whole(styled, &self.buffer).english());
            }
            // 用户全大写输入（如 `IOS`）时，若词表有混合规范大小写（`iOS`），一并附在后面方便选用
            if all_upper && has_canonical_upper && !out.iter().any(|c| c.text == word) {
                out.push(Candidate::whole(word, &self.buffer).english());
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DateTimeKind {
    Time,
    DateTime,
    Date(i32),
    Weekday,
    Timestamp,
    Iso,
    Uuid,
}

fn format_dynamic_datetime(kind: DateTimeKind, dt: dict::LocalDateTime) -> Vec<String> {
    match kind {
        DateTimeKind::Time => vec![
            format!("{:02}:{:02}:{:02}", dt.hour, dt.minute, dt.second),
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
            ),
        ],
        DateTimeKind::DateTime => vec![
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
            ),
            format!("{:02}:{:02}", dt.hour, dt.minute),
        ],
        DateTimeKind::Date(_) => vec![
            format!("{:04}-{:02}-{:02}", dt.year, dt.month, dt.day),
            format!("{}年{}月{}日", dt.year, dt.month, dt.day),
        ],
        DateTimeKind::Weekday => {
            let w = dt.weekday_zh();
            vec![format!("星期{w}"), format!("周{w}")]
        }
        DateTimeKind::Timestamp => vec![dt.unix_secs.to_string()],
        DateTimeKind::Iso => vec![dt.iso8601()],
        DateTimeKind::Uuid => vec![snippets::generate_uuid_v4()],
    }
}
