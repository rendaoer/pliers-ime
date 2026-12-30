//! 按键状态机决策（中英文切换、预编辑编辑、翻页选词、标点与自动空格）。

use super::{Engine, QuoteKind};
use crate::types::{is_code_connector, needs_auto_space};
use crate::{Action, Key, KeyInput, LeftRightMode, Mode, Preedit, calc, symbols};

impl Engine {
    /// 处理一个按键，返回该做什么。
    ///
    /// 外面这层只干一件事：**转发出去的按下，它的抬起也得转发**。
    /// 不转发的话应用会以为这个键一直按着 —— 在 X11/XWayland 那边就是一个"卡住的
    /// 退格键"：它会自己一直重复，表现是"我松开了，可再输入什么都被删掉"。
    ///
    /// 为什么要在外面套一层：长按重复会让**同一个物理按键**一会儿被我们吃掉
    /// （删预编辑）、一会儿被转发（预编辑删空之后每一拍都转发给应用），
    /// 账本得跟着这一次的决定走，而不是按下时的第一次决定
    pub fn on_key(&mut self, key: KeyInput) -> Action {
        let action = self.decide(key);
        let action = self.apply_auto_space_action(action, key);
        if key.pressed && matches!(action, Action::Forward | Action::CommitAndForward(_)) {
            self.consumed.retain(|code| *code != key.keycode);
        }
        action
    }

    /// 对所有上屏与转发边界统一应用「盘古之白」（中英文/汉字与数字间自动补半角空格），
    /// 并维护 `last_committed_tail` 状态。
    fn apply_auto_space_action(&mut self, action: Action, key: KeyInput) -> Action {
        match action {
            Action::Commit(text) => Action::Commit(self.prepend_auto_space(text)),
            Action::CommitAndContinue(text, rest) => {
                Action::CommitAndContinue(self.prepend_auto_space(text), rest)
            }
            Action::CommitAndForward(text) => {
                let mut out = if text.is_empty() {
                    text
                } else {
                    self.prepend_auto_space(text)
                };
                if key.pressed {
                    self.track_forwarded_key(key, &mut out);
                }
                Action::CommitAndForward(out)
            }
            Action::Forward => {
                if key.pressed {
                    let mut prefix = String::new();
                    self.track_forwarded_key(key, &mut prefix);
                    if !prefix.is_empty() {
                        return Action::CommitAndForward(prefix);
                    }
                }
                Action::Forward
            }
            other => other,
        }
    }

    /// 检查 `last_committed_tail` 与即将提交文本首字符是否处于汉字↔英文/数字边界；
    /// 若开启 `auto_space` 且命中边界则在前端补一个半角空格，并更新末尾字符记录。
    fn prepend_auto_space(&mut self, text: String) -> String {
        if text.is_empty() {
            return text;
        }
        let need_space = self.auto_space
            && self.last_committed_tail.is_some_and(|prev| {
                text.chars()
                    .next()
                    .is_some_and(|next| needs_auto_space(prev, next))
            });
        self.last_committed_tail = text.chars().last();
        if need_space { format!(" {text}") } else { text }
    }

    /// 跟踪被原样转发给应用的按键对上下文尾字符的影响；在中文模式下若需要补空格则写入 `prefix`。
    fn track_forwarded_key(&mut self, key: KeyInput, prefix: &mut String) {
        if !key.active || key.shortcut {
            if !key.key.is_modifier() {
                self.last_committed_tail = None;
            }
            return;
        }
        let forwarded_char = match key.key {
            Key::Char(ch) => Some(ch),
            Key::KeypadDigit(d @ 0..=9) => Some((b'0' + d) as char),
            _ => None,
        };
        match forwarded_char {
            Some(ch) if ch.is_ascii_graphic() || ch == ' ' => {
                if self.auto_space
                    && self.mode == Mode::Chinese
                    && self
                        .last_committed_tail
                        .is_some_and(|prev| needs_auto_space(prev, ch))
                {
                    prefix.push(' ');
                }
                self.last_committed_tail = Some(ch);
            }
            _ if !key.key.is_modifier() => {
                self.last_committed_tail = None;
            }
            _ => {}
        }
    }

    /// 按键状态机本体（`on_key` 外面那层负责记账）
    fn decide(&mut self, key: KeyInput) -> Action {
        // 没有输入框在用（焦点在 XWayland 应用、或不支持 text-input 的应用上）时，
        // 键盘抓取仍然在我们手里，所以必须原样转发，绝不能组词吞键
        if !key.active {
            return Action::Forward;
        }

        // ---- 中英文切换：放在最前面，两种模式下都得能用 ----
        //
        // 轻按 Shift：Shift 的按下和抬起之间没按别的键，且按住时长不超过 `shift_tap_ms`
        //（防按住 Shift 犹豫后松手误切中英文）。支持区分左右 Shift（`shift` / `lshift` / `rshift`）。
        // Shift 自己照旧转发给应用（大写得靠它），只是抬起的时候顺手切个模式。
        // 组词当中切模式的话，打了一半的字母要上屏（见下面 tapped）
        let mut tapped: Option<String> = None;
        if self.toggle.shift_tap {
            if key.key.is_shift() {
                if key.pressed {
                    if self.toggle.matches_shift(key.key) {
                        match self.shift_tap {
                            // 同一侧 Shift 重复 pressed：保留初始按下时间戳，避免长按超时被刷新
                            Some((prev_key, _)) if prev_key == key.key => {}
                            // 同时按下另一侧 Shift：视为组合动作，取消轻按判定
                            Some(_) => self.shift_tap = None,
                            None => self.shift_tap = Some((key.key, std::time::Instant::now())),
                        }
                    } else {
                        self.shift_tap = None;
                    }
                } else if let Some((pressed_key, pressed_at)) = self.shift_tap.take() {
                    let within_timeout = self.shift_tap_ms == 0
                        || pressed_at.elapsed()
                            <= std::time::Duration::from_millis(self.shift_tap_ms);
                    if pressed_key == key.key && within_timeout {
                        tapped = self.switch_mode();
                    }
                }
            } else if key.pressed {
                self.shift_tap = None; // 中间按了别的键 → 是 Shift+A 这种组合，不是轻按
            }
        }

        // Ctrl+空格：切换模式，这个键谁都不给（它是输入法的热键）。
        // 注意必须认准 Ctrl：Alt+空格在很多应用里是窗口菜单
        if key.pressed && self.toggle.ctrl_space && key.ctrl && key.key == Key::SPACE {
            let leftover = self.switch_mode();
            self.eat(key.keycode);
            // 组词当中按了切换键：先把打了一半的字母上屏，别让它们凭空消失
            return match leftover {
                Some(text) => Action::Commit(text),
                None => Action::Swallow,
            };
        }

        // 抬起事件：账本里有的继续吃掉（一次清光，长按会重复记账），
        // 账本里没有的原样转发给应用
        if !key.pressed {
            if self.consumed.contains(&key.keycode) {
                self.consumed.retain(|k| *k != key.keycode);
                return Action::Swallow;
            }
            // 轻按 Shift 切了模式、又有半截拼音：先上屏再放 Shift 抬起过去
            return match tapped {
                Some(text) => Action::CommitAndForward(text),
                None => Action::Forward,
            };
        }

        // 英文模式：什么都不拦。输入法这时候等于不存在，按键全部原样转发 ——
        // 打英文、写代码、按快捷键都不希望被组词吃掉
        if self.mode == Mode::English {
            return Action::Forward;
        }

        // Ctrl/Alt/Super 按着的都是快捷键（Ctrl+A 全选、Ctrl+C 中断、Alt+F 菜单），
        // 一律原样转发。平台前端负责告知 shortcut 标志
        if key.shortcut {
            self.last_quote = None;
            self.after_digit = false;
            if self.predicting() {
                self.dismiss_prediction();
                return Action::CommitAndForward(String::new());
            }
            self.prev_word = None;
            return Action::Forward;
        }

        let composing = !self.buffer.is_empty();
        let predicting = self.predicting();

        // 紧跟在引号后的退格（非组词/非联想）：用户删掉了刚打出的左/右引号，同步回滚开闭状态，
        // 避免删掉 `“` 后再按 `"` 直接蹦出右引号 `”`
        if !composing && !predicting && key.key == Key::Backspace {
            if let Some(kind) = self.last_quote.take() {
                match kind {
                    QuoteKind::Double => self.double_quote_open = !self.double_quote_open,
                    QuoteKind::Single => self.single_quote_open = !self.single_quote_open,
                }
            }
            self.after_digit = false;
            self.prev_word = None;
            return Action::Forward;
        }

        // 只要按了非修饰键，上一键的"刚打完引号"标记就失效（新引号由下面重新写入）；
        // "刚打完数字"标志先取出来供下面的智能小数点/冒号判断使用
        let was_after_digit = self.after_digit;
        if !key.key.is_modifier() {
            self.last_quote = None;
            self.after_digit = false;
        }

        // 数字后的 `.` 和 `:` 在非组词中文模式下保持半角（`3.14`、`0.8.1`、`12:30`）
        if !composing && was_after_digit && matches!(key.key, Key::Char('.' | ':')) {
            if predicting {
                self.dismiss_prediction();
                return Action::CommitAndForward(String::new());
            }
            self.prev_word = None;
            return Action::Forward;
        }

        // 内联快捷计算器：非组词态下按 `=` 进入计算器模式；已在计算器模式时直接接收数字与运算符
        if !composing && self.calculator && key.key == Key::Char('=') {
            if predicting {
                self.dismiss_prediction();
            }
            self.insert_char('=');
            self.eat(key.keycode);
            return self.changed();
        }
        if self.in_calc_mode() {
            let expr_ch = match key.key {
                Key::Char(ch) if calc::is_expr_char(ch) => Some(ch),
                Key::KeypadDigit(d @ 0..=9) => Some((b'0' + d) as char),
                _ => None,
            };
            if let Some(ch) = expr_ch {
                self.insert_char(ch);
                self.eat(key.keycode);
                return self.changed();
            }
        }

        // 快捷特殊符号面板：非组词态下按 `/` 进入符号模式；
        // 已在符号模式时接收字母与路径连接符，转成路径原文（如 `/etc/nixos`）后数字与符号也一并保留
        if !composing && self.quick_symbol && key.key == Key::Char('/') {
            if predicting {
                self.dismiss_prediction();
            }
            self.insert_char('/');
            self.eat(key.keycode);
            return self.changed();
        }
        if self.in_symbol_mode() {
            if symbols::is_path_like(&self.buffer) {
                if key.key != Key::SPACE
                    && key.key.is_printable()
                    && let Key::Char(ch) = key.key
                {
                    self.insert_char(ch);
                    self.eat(key.keycode);
                    return self.changed();
                }
            } else if let Key::Char(ch) = key.key
                && (ch.is_ascii_alphabetic() || symbols::is_path_connector(ch))
            {
                self.insert_char(ch);
                self.eat(key.keycode);
                return self.changed();
            }
        }

        // 反引号 `` ` `` 引导的辅助码过滤（开启 `engine.aux_code` 且在组词态下生效）：
        // 首次敲 `` ` ``（且光标不在开头，确保主编码非空）进入辅助码后缀；
        // 光标位于 `` ` `` 右侧时接收小写字母 `a-z`（最多 4 位）；光标移回 `` ` `` 左侧则照常编辑主编码
        if composing
            && self.aux_code
            && !self.in_calc_mode()
            && !self.in_symbol_mode()
            && !self.literal()
        {
            if key.key == Key::Char('`') && self.edit_cursor > 0 && !self.buffer.contains('`') {
                self.insert_char('`');
                self.eat(key.keycode);
                return self.changed();
            }
            if self.cursor_in_aux()
                && let Some((_, aux)) = self.split_aux_buffer()
                && let Key::Char(ch) = key.key
                && ch.is_ascii_lowercase()
                && aux.len() < 4
            {
                self.insert_char(ch);
                self.eat(key.keycode);
                return self.changed();
            }
        }

        // 能进组词的字符：由当前方案决定（全拼 a-z 且组词中支持 `'` 隔音、微软双拼含 `;`、自定义码表按 alphabet）。
        // 大写有自己的去处，见下面那段；计算器、符号模式与辅助码后缀区由上方分支专门处理
        if !self.in_calc_mode()
            && !self.in_symbol_mode()
            && !self.cursor_in_aux()
            && let Key::Char(ch) = key.key
            && !ch.is_ascii_uppercase()
            && if composing {
                self.scheme.accepts_in_composing(ch.to_ascii_lowercase())
            } else {
                self.scheme.accepts(ch.to_ascii_lowercase())
            }
        {
            self.insert_char(ch);
            self.eat(key.keycode);
            let action = self.changed();
            // 码表方案开启 auto_commit 且达到最大码长、候选唯一（且不是原文兜底）时自动上屏
            if let Some(max_len) = self.scheme.auto_commit_len()
                && self.buffer.chars().count() >= max_len
                && self.pool.len() == 1
                && !self.pool[0].raw
            {
                return self.commit_candidate(key.keycode);
            }
            return action;
        }

        // 组词当中敲了大写字母（Shift+N、Caps Lock）：**不许上屏**。
        // `n` 之后按 Shift+N 不该变成「你N」—— 那半截拼音跟这个 N 一样，
        // 都是用户想打的英文原文。原样并进 buffer，整串不再匹配中文，
        // 空格/回车时原样上屏（nihao 之后按 Shift+A 就是 nihaoA）。
        // 若开启了 `engine.capital_english`，非组词态敲大写字母也直接进入英文原文缓冲（如 `Hello` / `NixOS`）。
        if (composing || self.capital_english)
            && !self.in_calc_mode()
            && !self.in_symbol_mode()
            && let Key::Char(ch) = key.key
            && ch.is_ascii_uppercase()
        {
            if !composing && predicting {
                self.dismiss_prediction();
            }
            self.insert_char(ch);
            self.eat(key.keycode);
            return self.changed();
        }

        // 已经在打英文/代码原文了（buffer 里混进了大写或连接符）：后面敲的字母、数字、符号
        // 也一起并进来 —— 不然它们会被当成"野生字符"插到预编辑前面，
        // 数字更是会被当成选词直接吃掉。空格/回车才收尾
        if !self.in_symbol_mode()
            && self.literal()
            && key.key != Key::SPACE
            && key.key.is_printable()
            && let Key::Char(ch) = key.key
        {
            self.insert_char(ch);
            self.eat(key.keycode);
            return self.changed();
        }

        // 智能区分英文/代码连接符：当前缓冲不像拼音（或已选中英文/原文候选）时，
        // 敲 `- _ . / : @ +` 直接并入原文留在选词框（如 `pliers-ime`、`foo_bar`、`config.toml`、`src/main.rs`），
        // 不触发中文上屏、不转全角标点、也不被翻页键抢走
        if composing
            && let Key::Char(ch) = key.key
            && is_code_connector(ch)
            && self.english_or_code_buffer()
        {
            self.insert_char(ch);
            self.eat(key.keycode);
            return self.changed();
        }

        // 若显式启用了 `[` / `]` 翻页，组词中优先翻页（没在组词时仍按中文标点输出「【】」）
        if composing && self.page_keys.bracket {
            match key.key {
                Key::Char('[') => {
                    self.eat(key.keycode);
                    return self.turn_page(-1);
                }
                Key::Char(']') => {
                    self.eat(key.keycode);
                    return self.turn_page(1);
                }
                _ => {}
            }
        }

        // 以词定字：`[` 取当前选中词的首字、`]` 取尾字（未开启 `[`/`]` 翻页且非原文态时生效；
        // 仅对长度 ≥ 2 的非英文/非原文候选生效，单字或英文词回退为正常标点/转发）
        if composing
            && self.bracket_pick
            && !self.page_keys.bracket
            && !self.literal()
            && matches!(key.key, Key::Char('[' | ']'))
            && let Some(action) = self.commit_bracket_char(key.keycode, key.key == Key::Char('['))
        {
            return action;
        }

        // 快选第 2 / 第 3 候选（小鹤/自然码双拼常用：`;` 选第 2、`'` 选第 3，手指无需离开主键盘行）：
        // 放在方案 `accepts_in_composing` 之后，因此微软双拼的 `;` 和全拼的 `'` 隔音会自动优先；
        // 仅在当前页存在对应候选时触发，否则回退为正常标点上屏
        if composing
            && self.quick_pick
            && !self.in_calc_mode()
            && !self.in_symbol_mode()
            && !self.literal()
            && matches!(key.key, Key::Char(';' | '\''))
        {
            let idx = if key.key == Key::Char(';') { 1 } else { 2 };
            if idx < self.limit && self.pool.get(self.page_start() + idx).is_some() {
                self.eat(key.keycode);
                self.cursor = self.page_start() + idx;
                return self.commit_candidate(key.keycode);
            }
        }

        // 中文标点：中文模式下 `,` `.` `?` 这些直接打成全角，`"` / `'` 成对交替输出左右引号。
        // 组词当中还要先把候选上屏（`nihao,` → 「你好，」），一步到位 ——
        // 走的是 commit_string，不用转发原键，所以应用收到的一定是全角那个
        if self.chinese_punctuation
            && !self.in_calc_mode()
            && let Key::Char(ch) = key.key
            && let Some(punctuation) = self.map_chinese_punctuation(ch)
        {
            self.eat(key.keycode);
            let word = if composing {
                self.take_whole()
            } else {
                self.clear_composing();
                String::new()
            };
            // 组词中直接打逗号/顿号（如 `jintian,` → 「今天，」）属于句内停顿，保留上文衔接；
            // 联想状态下按标点或遇到句末标点则清掉上文
            if !composing || !matches!(punctuation, "，" | "、") {
                self.prev_word = None;
            }
            return Action::Commit(format!("{word}{punctuation}"));
        }

        match key.key {
            // 空格：把选中的候选交给应用（nihao → 你好）；没在组词就当普通空格
            Key::SPACE if composing || predicting => self.commit_candidate(key.keycode),

            // 回车：把还没转换的内容原样提交，不把回车交给应用
            //（否则表单会被顺手提交掉）
            Key::Enter if composing => {
                self.eat(key.keycode);
                let text = std::mem::take(&mut self.buffer);
                self.abandon();
                self.prev_word = None;
                Action::Commit(text) // 账本不动：回车自己的抬起还得吃掉
            }

            // Esc：取消这次组词/退掉联想，这个键谁也不给（否则会顺手退出全屏、关掉弹窗）
            Key::Escape if composing || predicting => {
                self.eat(key.keycode);
                self.abandon();
                self.prev_word = None;
                Action::UpdatePreedit(Preedit::default())
            }

            // Del：当编码光标位于编码中间时向后删编码字符；光标在末尾时重置当前候选权重/删用户自造词
            Key::Delete if composing || predicting => {
                self.eat(key.keycode);
                if composing && self.delete_char_forward() {
                    self.changed()
                } else {
                    self.forget()
                }
            }

            // 退格：删除编码光标左侧一个字符（候选列表跟着重算，选中回到第一个）
            Key::Backspace if composing => {
                self.eat(key.keycode);
                self.backspace_char();
                self.changed()
            }

            // ← / →：按 `engine.left_right` 决定是移动编码光标（默认）还是左右逐个选词
            Key::Left if composing => {
                self.eat(key.keycode);
                match self.left_right {
                    LeftRightMode::Cursor => {
                        self.edit_cursor = self.edit_cursor.saturating_sub(1);
                        Action::UpdatePreedit(self.preedit())
                    }
                    LeftRightMode::Candidate => self.step(-1),
                }
            }
            Key::Right if composing => {
                self.eat(key.keycode);
                match self.left_right {
                    LeftRightMode::Cursor => {
                        let len = self.buffer.chars().count();
                        self.edit_cursor = (self.edit_cursor + 1).min(len);
                        Action::UpdatePreedit(self.preedit())
                    }
                    LeftRightMode::Candidate => self.step(1),
                }
            }
            Key::Home if composing => {
                self.eat(key.keycode);
                self.edit_cursor = 0;
                Action::UpdatePreedit(self.preedit())
            }
            Key::End if composing => {
                self.eat(key.keycode);
                self.edit_cursor = self.buffer.chars().count();
                Action::UpdatePreedit(self.preedit())
            }

            // Tab / Shift+Tab：`page_keys` 包含 `tab` 且多页时整页翻页；否则逐个切换候选
            Key::Tab if composing || predicting => {
                self.eat(key.keycode);
                if self.page_keys.tab && self.pool.len() > self.limit {
                    self.turn_page(1)
                } else {
                    self.step(1)
                }
            }
            Key::BackTab if composing || predicting => {
                self.eat(key.keycode);
                if self.page_keys.tab && self.pool.len() > self.limit {
                    self.turn_page(-1)
                } else {
                    self.step(-1)
                }
            }

            // ↑ / ↓：`page_keys` 包含 `arrows` 时整页翻页；未包含时改为上下逐个切换候选（适合竖排布局）
            Key::Up if composing => {
                self.eat(key.keycode);
                if self.page_keys.arrows {
                    self.turn_page(-1)
                } else {
                    self.step(-1)
                }
            }
            Key::Down if composing => {
                self.eat(key.keycode);
                if self.page_keys.arrows {
                    self.turn_page(1)
                } else {
                    self.step(1)
                }
            }
            Key::PageUp if (composing || predicting) && self.page_keys.page => {
                self.eat(key.keycode);
                self.turn_page(-1)
            }
            Key::PageDown if (composing || predicting) && self.page_keys.page => {
                self.eat(key.keycode);
                self.turn_page(1)
            }
            Key::Char('-') if (composing || predicting) && self.page_keys.minus_equal => {
                self.eat(key.keycode);
                self.turn_page(-1)
            }
            Key::Char('=') if (composing || predicting) && self.page_keys.minus_equal => {
                self.eat(key.keycode);
                self.turn_page(1)
            }
            Key::Char(',') if composing && self.page_keys.comma_period => {
                self.eat(key.keycode);
                self.turn_page(-1)
            }
            Key::Char('.') if composing && self.page_keys.comma_period => {
                self.eat(key.keycode);
                self.turn_page(1)
            }

            // 数字 1-9（主键盘和小键盘）：直接选第几个候选上屏
            //（拼音里的数字没法组词，吃掉不亏；计算器模式下数字已由上方分支吃进表达式）
            k if (composing || predicting)
                && !self.in_calc_mode()
                && k.selection_digit().is_some() =>
            {
                let index = k.selection_digit().unwrap();
                // 数字选的是**这一页**的第几个：超出一页（`limit`）或者这一页没那么多个，
                // 组词中就吞掉；联想状态下按到空位就收掉联想把数字放给应用
                if index < self.limit && self.pool.get(self.page_start() + index).is_some() {
                    self.eat(key.keycode);
                    self.cursor = self.page_start() + index;
                    self.commit_candidate(key.keycode)
                } else if composing {
                    self.eat(key.keycode);
                    Action::Swallow
                } else {
                    self.dismiss_prediction();
                    Action::CommitAndForward(String::new())
                }
            }

            // 组词当中敲了别的字符（/ ; ' [ ] 0 ! ? 之类，以及大写字母 A-Z；
            // `,` `.` `-` `=` 被翻页占了）：先把选中的候选上屏，再把字符交给应用。
            // 顺序反了的话，符号会插在还没上屏的拼音前面 —— nihao, 会变成 ",你好"
            k if composing && k.is_printable() => {
                let text = self.take_whole();
                self.prev_word = None;
                Action::CommitAndForward(text)
            }

            // 联想状态下敲了别的键：修饰键放行，其余键退掉联想并把按键放给应用
            k if predicting => {
                if k.is_modifier() {
                    Action::Forward
                } else {
                    self.dismiss_prediction();
                    Action::CommitAndForward(String::new())
                }
            }

            // 其他按键（F1、Home、非组词态下的数字等）都交给应用
            k => {
                if !k.is_modifier() {
                    self.prev_word = None;
                    if matches!(k, Key::Char('0'..='9') | Key::KeypadDigit(_)) {
                        self.after_digit = true;
                    }
                }
                Action::Forward
            }
        }
    }
}
