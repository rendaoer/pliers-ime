//! 候选词选择、翻页、上屏、分段组句、删词遗忘与用户词频/二元搭配学习。

use super::Engine;
use crate::types::Picked;
use crate::{Action, Candidate};

impl Engine {
    /// 缓冲内容变了：候选列表跟着变，选中回到第一个。
    /// 打字过程中新出现的候选才是你要的，停在旧的行上没意义
    pub(super) fn changed(&mut self) -> Action {
        self.cursor = 0;
        if self.buffer.is_empty() {
            // 删光了：这次输入不算数了
            self.forget_picks();
        }
        self.refresh_pool();
        Action::UpdatePreedit(self.preedit())
    }

    /// 选中项上下走一格（绕圈）
    pub(super) fn step(&mut self, delta: i32) -> Action {
        if self.pool.is_empty() {
            return Action::Forward;
        }
        // 在池子里挪游标，绕圈。挪出这一页就会自动翻页（页是算出来的，不是存下来的）
        let count = self.pool.len() as i32;
        self.cursor = (self.cursor as i32 + delta).rem_euclid(count) as usize;
        Action::UpdatePreedit(self.preedit())
    }

    /// 整页翻页（绕圈，落在新一页第 1 项，方便直接按空格或数字键 1–9 选词）
    pub(super) fn turn_page(&mut self, delta_pages: i32) -> Action {
        if self.pool.is_empty() {
            return Action::Forward;
        }
        let pages = self.pool.len().div_ceil(self.limit) as i32;
        let next_page = (self.page() as i32 + delta_pages).rem_euclid(pages) as usize;
        self.cursor = (next_page * self.limit).min(self.pool.len().saturating_sub(1));
        Action::UpdatePreedit(self.preedit())
    }

    /// 上屏当前选中的候选（可能只吃掉前面一段：`nihaoma` 选「你好」还剩 `ma`）；
    /// 若选中了带 `expand_buffer` 的分类下钻入口（如 `/` 面板中的 `表情 /bq`），
    /// 则直接展开缓冲到目标命令并刷新候选列表，不上屏。
    pub(super) fn commit_candidate(&mut self, keycode: u32) -> Action {
        self.eat(keycode);
        if let Some(expand_to) = self
            .pool
            .get(self.cursor)
            .or_else(|| self.pool.first())
            .and_then(|c| c.expand_buffer.clone())
        {
            self.buffer = expand_to;
            self.edit_cursor = self.buffer.chars().count();
            self.cursor = 0;
            self.refresh_pool();
            return Action::UpdatePreedit(self.preedit());
        }
        let picked = self.take_word();
        match picked {
            // 整串都吃掉了：这次组词结束
            Picked::Whole(text) => Action::Commit(text),
            // 只吃了一部分：上屏之后接着显示剩下的拼音和候选
            Picked::Part { text, rest } => Action::CommitAndContinue(text, rest),
        }
    }

    /// 以词定字：从当前选中的多字中文词中取首字（`pick_first = true`）或尾字（`false`）上屏。
    /// 若当前候选为单字、英文或原文兜底，返回 `None` 交由后续标点/转发逻辑处理。
    pub(super) fn commit_bracket_char(&mut self, keycode: u32, pick_first: bool) -> Option<Action> {
        let candidate = self
            .pool
            .get(self.cursor)
            .or_else(|| self.pool.first())
            .cloned()?;
        if candidate.raw || candidate.english || candidate.predicted {
            return None;
        }
        let mut chars = candidate.text.chars();
        let first_simp = chars.next()?;
        let last_simp = chars.next_back()?; // 至少 2 个字才会是 Some
        let picked_simp = if pick_first { first_simp } else { last_simp }.to_string();
        // 繁体模式下先对整词做上下文简繁转换，再取首/尾字（保证一简多繁准确，如「後面」取尾得「面」、「頭髮」取尾得「髮」）
        let display_word = self.format_output(&candidate.text, false);
        let picked_out = {
            let mut dc = display_word.chars();
            match (dc.next(), dc.next_back()) {
                (Some(f), Some(l)) => if pick_first { f } else { l }.to_string(),
                _ => self.format_output(&picked_simp, false),
            }
        };

        self.eat(keycode);
        let consumed = candidate.consumed.min(self.buffer.chars().count());
        let rest: String = self.buffer.chars().skip(consumed).collect();
        let eaten: String = self.buffer.chars().take(consumed).collect();

        // 以词定字不增加原多字词权重，仅在分段拼句时记下简体单字，并更新上文为简体单字
        self.record_pick(&eaten, &picked_simp);
        self.prev_word = if self.sensitive {
            None
        } else {
            Some(picked_simp)
        };

        if rest.is_empty() {
            self.clear_composing();
            self.remember_phrase();
            let predict_key = self.prev_word.clone();
            if let Some(prev) = predict_key.as_deref()
                && self.load_predictions(prev)
            {
                Some(Action::CommitAndContinue(picked_out, self.preedit()))
            } else {
                Some(Action::Commit(picked_out))
            }
        } else {
            self.buffer = rest;
            self.edit_cursor = self.buffer.chars().count();
            self.cursor = 0;
            self.refresh_pool();
            Some(Action::CommitAndContinue(picked_out, self.preedit()))
        }
    }

    /// 结束这次组词，交出"该上屏的东西"：选中的候选；一个候选都没有
    ///（打的是词库里没有的东西，比如 `aaaa`）就用原始拼音 —— 不能交空串，
    /// 那样用户打的字就凭空消失了。挑中的词顺手记一笔词频
    fn take_word(&mut self) -> Picked {
        let Some(candidate) = self
            .pool
            .get(self.cursor)
            .or_else(|| self.pool.first())
            .cloned()
        else {
            // 一个候选都没有：原始拼音整串上屏
            let raw = std::mem::take(&mut self.buffer);
            self.clear_composing();
            self.prev_word = None;
            return Picked::Whole(raw);
        };

        let consumed = candidate.consumed.min(self.buffer.chars().count());
        let rest: String = self.buffer.chars().skip(consumed).collect();
        let eaten: String = self.buffer.chars().take(consumed).collect();

        // 原文兜底只是一个"显示出来的东西"，不是用户挑的词：
        // 记进词频反而会让下次打同一个错串时它排得更前
        if !candidate.raw {
            if !candidate.predicted {
                self.record_pick(&eaten, &candidate.text);
            }
            self.note_pick_candidate(&candidate);
        } else {
            self.prev_word = None;
        }

        let output_text = self.format_output(&candidate.text, candidate.english);
        if rest.is_empty() {
            self.clear_composing();
            self.remember_phrase();
            let predict_key = self.prev_word.clone();
            if !candidate.raw
                && let Some(prev) = predict_key.as_deref()
                && self.load_predictions(prev)
            {
                Picked::Part {
                    text: output_text,
                    rest: self.preedit(),
                }
            } else {
                Picked::Whole(output_text)
            }
        } else {
            // 剩下的接着组词：候选按剩下的那截重新查
            self.buffer = rest;
            self.edit_cursor = self.buffer.chars().count();
            self.cursor = 0;
            self.refresh_pool();
            Picked::Part {
                text: output_text,
                rest: self.preedit(),
            }
        }
    }

    /// Del：删掉选中的候选 —— **只删"自己拼出来的"**（`user_phrase` 里的）。
    ///
    /// 词库里原本就有的词、以及整句候选拼出来的词，都不动（回一句"删不了"）：
    /// 词库是导入出来的，那是别人整理的数据。
    ///
    /// 删的时候做三件事：
    /// 1. `user_phrase` 里那一行真删掉；
    /// 2. 清掉"我用过它"的偏好（`user_word`）；
    /// 3. 记进黑名单（`user_hidden`）—— 不然整句候选会立刻把同一个词拼回来，看着像没删掉。
    ///
    /// 删完把候选列表**重新显示出来**（选中回到第一个）：删没删掉一眼就能看见，
    /// 也不用担心"接着按 Del 又把下一个删了"
    pub(super) fn forget(&mut self) -> Action {
        let Some(candidate) = self.pool.get(self.cursor).cloned() else {
            // 组词当中 Del 一律吃掉，**绝不转发**：不然它会漏给应用，
            // 在终端里就是一串 `^[[3~`（Del 的转义序列）
            return Action::Notice("无可删候选".to_string());
        };
        let text = candidate.text.clone();
        // 英文词库词：绝不删除或拉黑，仅清掉个人调频与上文搭配，恢复词库默认权重
        if candidate.english {
            let canonical = text.to_ascii_lowercase();
            let mut cleared = false;
            for key in [text.as_str(), canonical.as_str()] {
                match self.dict.forget_boost(key) {
                    Ok(removed) => cleared |= removed,
                    Err(e) => eprintln!("pliers: 清偏好失败：{e}"),
                }
            }
            if let Some(prev) = self.prev_word.as_deref() {
                match self.dict.forget_bigram(prev, &text) {
                    Ok(removed) => cleared |= removed,
                    Err(e) => eprintln!("pliers: 删相邻词失败：{e}"),
                }
            }
            if !cleared {
                return Action::Notice(format!("词库词「{text}」无调频，删不了"));
            }
            self.refresh_pool();
            self.cursor = 0;
            return Action::UpdatePreedit(self.preedit());
        }
        if candidate.predicted {
            if let Some(prev) = self.prev_word.clone() {
                let removed_personal = match self.dict.forget_bigram(&prev, &text) {
                    Ok(removed) => removed,
                    Err(e) => {
                        eprintln!("pliers: 删相邻词失败：{e}");
                        false
                    }
                };
                let hide_key = format!("#predict:{prev}");
                if removed_personal {
                    // 删掉该词下最后一条个人搭配时顺手屏蔽静态兜底，免得立刻又蹦出一堆静态词
                    if self.dict.next_words(&prev, 1).is_empty()
                        && let Err(e) = self.dict.hide(&hide_key, "*")
                    {
                        eprintln!("pliers: 记联想黑名单失败：{e}");
                    }
                } else if let Err(e) = self.dict.hide(&hide_key, &text) {
                    eprintln!("pliers: 记联想黑名单失败：{e}");
                }
                self.clear_composing();
                if !self.load_predictions(&prev) {
                    self.prev_word = None;
                }
            } else {
                self.clear_composing();
            }
            return Action::UpdatePreedit(self.preedit());
        }
        if candidate.raw {
            return Action::Notice("无可删候选".to_string());
        }
        // 用户自己分段拼出来记住的词/句（user_phrase）：直接删掉用户记忆并清调频，不写黑名单
        if candidate.learned {
            if let Err(e) = self.dict.forget_phrase(&self.buffer, &text) {
                eprintln!("pliers: 删整句失败：{e}");
            }
            let res = match candidate.code.as_deref() {
                Some(code) => self.dict.forget_boost_for(code, &text),
                None => self.dict.forget_boost(&text),
            };
            if let Err(e) = res {
                eprintln!("pliers: 清偏好失败：{e}");
            }
            if let Some(prev) = self.prev_word.as_deref()
                && let Err(e) = self.dict.forget_bigram(prev, &text)
            {
                eprintln!("pliers: 删相邻词失败：{e}");
            }
            self.refresh_pool();
            self.cursor = 0;
            return Action::UpdatePreedit(self.preedit());
        }
        if candidate.from_dict {
            // 词库词绝不删除或拉黑：仅清掉个人调频、上文 bigram（以及同键自造句记录），
            // 立刻重排恢复词库默认权重
            let mut cleared = false;
            let res = match candidate.code.as_deref() {
                Some(code) => self.dict.forget_boost_for(code, &text),
                None => self.dict.forget_boost(&text),
            };
            match res {
                Ok(removed) => cleared |= removed,
                Err(e) => eprintln!("pliers: 清偏好失败：{e}"),
            }
            if let Some(prev) = self.prev_word.as_deref() {
                match self.dict.forget_bigram(prev, &text) {
                    Ok(removed) => cleared |= removed,
                    Err(e) => eprintln!("pliers: 删相邻词失败：{e}"),
                }
            }
            match self.dict.forget_phrase(&self.buffer, &text) {
                Ok(removed) => cleared |= removed,
                Err(e) => eprintln!("pliers: 删整句失败：{e}"),
            }
            if !cleared {
                return Action::Notice(format!("词库词「{text}」无调频，删不了"));
            }
            self.refresh_pool();
            self.cursor = 0;
            return Action::UpdatePreedit(self.preedit());
        }

        // 非词库整句候选：不拉黑，仅清掉个人调频与内部词段 bigram，恢复默认权重排序
        let mut cleared = false;
        let res = match candidate.code.as_deref() {
            Some(code) => self.dict.forget_boost_for(code, &text),
            None => self.dict.forget_boost(&text),
        };
        match res {
            Ok(removed) => cleared |= removed,
            Err(e) => eprintln!("pliers: 清偏好失败：{e}"),
        }
        match self.dict.forget_phrase(&self.buffer, &text) {
            Ok(removed) => cleared |= removed,
            Err(e) => eprintln!("pliers: 删整句失败：{e}"),
        }
        if let Some(prev) = self.prev_word.as_deref() {
            let head = candidate
                .segments
                .first()
                .map_or(text.as_str(), String::as_str);
            match self.dict.forget_bigram(prev, head) {
                Ok(removed) => cleared |= removed,
                Err(e) => eprintln!("pliers: 删相邻词失败：{e}"),
            }
        }
        for pair in candidate.segments.windows(2) {
            match self.dict.forget_bigram(&pair[0], &pair[1]) {
                Ok(removed) => cleared |= removed,
                Err(e) => eprintln!("pliers: 删相邻词失败：{e}"),
            }
        }
        if !cleared {
            return Action::Notice(format!("「{text}」已是默认权重"));
        }

        // 列表按新的库重排，选中回到第一个，然后**把候选框贴回来**
        self.refresh_pool();
        self.cursor = 0;
        Action::UpdatePreedit(self.preedit())
    }

    /// 把**整串**收掉再上屏：符号、大写字母走这条路时不能留半截拼音在预编辑里
    ///（那个符号已经先发给应用了）。选中的候选要是只吃了一段，就退而求其次挑
    /// 池子里第一个"整串候选"，一个都没有就原样上屏
    pub(super) fn take_whole(&mut self) -> String {
        let chars = self.buffer.chars().count();
        let picked = self
            .pool
            .get(self.cursor)
            .filter(|candidate| candidate.consumed >= chars && candidate.expand_buffer.is_none())
            .or_else(|| {
                self.pool.iter().find(|candidate| {
                    candidate.consumed >= chars && candidate.expand_buffer.is_none()
                })
            })
            .cloned();
        match picked {
            Some(candidate) => {
                if !candidate.raw {
                    self.note_pick_candidate(&candidate);
                } else {
                    self.prev_word = None;
                }
                let out = self.format_output(&candidate.text, candidate.english);
                self.abandon();
                out
            }
            None => {
                let raw = std::mem::take(&mut self.buffer);
                self.abandon();
                raw
            }
        }
    }

    /// 记住"用户在这串键上挑过哪些段"：整串拼完（候选都上屏了）就存进词库，
    /// 下次敲同一串键直接把这句话给他
    fn record_pick(&mut self, eaten: &str, text: &str) {
        self.picked_keys.push_str(eaten);
        self.picked_text.push_str(text);
        self.picked_parts += 1;
    }

    /// 这次输入结束了：段数够多就记下来（只挑了一段的话词库里本来就有，记了也是噪音）。
    /// 隐私模式或敏感输入框内绝不落盘
    fn remember_phrase(&mut self) {
        if self.learning()
            && self.picked_parts >= 2
            && !self.picked_keys.is_empty()
            && !self.picked_text.is_empty()
            && let Err(e) = self.dict.note_phrase(&self.picked_keys, &self.picked_text)
        {
            eprintln!("pliers: 记整句失败：{e}");
        }
        self.forget_picks();
    }

    pub(super) fn forget_picks(&mut self) {
        self.picked_keys.clear();
        self.picked_text.clear();
        self.picked_parts = 0;
    }

    /// 放弃这次组词，但把"打了一半的原始字母"交出来（调用方负责上屏）。
    /// 返回 None 表示刚才没在组词。切模式、失焦时用来救场
    pub fn take_raw(&mut self) -> Option<String> {
        let text = std::mem::take(&mut self.buffer);
        self.abandon();
        (!text.is_empty()).then_some(text)
    }

    /// 用户挑了一个候选：记用户词频；如果是整句候选，同步学习内部相邻词段 bigram，
    /// 并把上文记忆更新为最后一个词段（而不是整句），保持跨句衔接连贯性。
    /// 若处于隐私模式或敏感输入框内，跳过所有写库操作；敏感输入框下也不留存 `prev_word`
    fn note_pick_candidate(&mut self, candidate: &Candidate) {
        let word = candidate.text.as_str();
        let can_learn = self.learning();
        // 斜杠命令补全（如 `/compact`、`/plan`）：仅记录个人命令使用频率以便下次排前，
        // 不写中文二元搭配，也不留作 `prev_word` 以免污染后续中文选词。
        if word.starts_with('/') {
            if can_learn && let Err(e) = self.dict.note_used(word) {
                eprintln!("pliers: 记斜杠命令频率失败：{e}");
            }
            self.prev_word = None;
            return;
        }
        let prev_owned = self.prev_word.clone();
        if can_learn {
            self.dict.with_user_tx(|| {
                let res = match candidate.code.as_deref() {
                    Some(code) => self.dict.note_used_for(code, word),
                    None => self.dict.note_used(word),
                };
                if let Err(e) = res {
                    eprintln!("pliers: 记用户词频失败：{e}");
                }
                if candidate.segments.len() >= 2 {
                    if let Some(prev) = prev_owned.as_deref()
                        && let Err(e) = self.dict.note_bigram(prev, &candidate.segments[0])
                    {
                        eprintln!("pliers: 记相邻词失败：{e}");
                    }
                    for pair in candidate.segments.windows(2) {
                        if let Err(e) = self.dict.note_bigram(&pair[0], &pair[1]) {
                            eprintln!("pliers: 记相邻词失败：{e}");
                        }
                    }
                } else if let Some(prev) = prev_owned.as_deref()
                    && let Err(e) = self.dict.note_bigram(prev, word)
                {
                    eprintln!("pliers: 记相邻词失败：{e}");
                }
            });
        }
        if candidate.segments.len() >= 2 {
            self.prev_word = if self.sensitive {
                None
            } else {
                candidate.segments.last().filter(|s| !s.is_empty()).cloned()
            };
        } else {
            self.prev_word = if self.sensitive {
                None
            } else {
                (!word.is_empty()).then(|| word.to_string())
            };
        }
    }
}
