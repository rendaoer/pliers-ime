//! 输入法引擎状态机核心：构造、属性访问、预编辑编辑与状态重置。

mod candidates;
mod commit;
mod input;

#[cfg(test)]
mod tests;

use crate::config::Config;
use crate::dict::{self, Dict};
use crate::scheme::Scheme;
use crate::types::{chinese_punctuation, is_code_connector};
use crate::{
    Candidate, GlyphFilter, LeftRightMode, Mode, PageKeys, Preedit, Settings, ToggleKeys, english,
    snippets, zhconv,
};

/// 试打时的候选诊断。词库权重与整句对数分使用不同尺度。
#[derive(serde::Serialize)]
pub struct CandidateExplanation {
    pub text: String,
    pub code: Option<String>,
    pub segments: Vec<String>,
    pub weight: Option<i64>,
    pub boost: Option<i64>,
    pub sentence: Option<crate::sentence::SentenceScore>,
}

/// 输入法引擎
pub struct Engine {
    /// 词库（SQLite）
    dict: Dict,
    /// 输入方案：全拼 / 双拼 / 码表
    scheme: Box<dyn Scheme>,
    /// 候选框一页显示几个
    limit: usize,
    /// 一次准备多少个候选（翻页用）
    pool_size: usize,
    /// 候选池：一次多取一些，"翻页"就是在这个池子里挪游标，不用重新查库
    pool: Vec<Candidate>,
    /// 现在中文还是英文
    mode: Mode,
    /// 切换键
    toggle: ToggleKeys,
    /// 轻按 Shift 切中英文的最大按住时长（毫秒；0 表示不限时）
    shift_tap_ms: u64,
    /// 候选框整页翻页键
    page_keys: PageKeys,
    /// 组词中 `←` / `→` 方向键行为（编码光标编辑 / 逐个选词）
    left_right: LeftRightMode,
    /// 切换时要不要弹提示（协议层问它）
    indicator: bool,
    /// 中文标点：中文模式下把 `,` `.` `?` 这些打成 `，` `。` `？`
    chinese_punctuation: bool,
    /// 上屏后联想下一个词
    predict: bool,
    /// 全局学习开关（false = 隐私模式，只读词库与已有偏好，不写入 user.db）
    learn: bool,
    /// 以词定字开关（`[` 取首字、`]` 取尾字）
    bracket_pick: bool,
    /// 快选第 2/3 候选开关（组词中 `;` 选第 2、 `'` 选第 3）
    quick_pick: bool,
    /// 反引号 `` ` `` 引导的辅助码过滤开关
    aux_code: bool,
    /// 辅助码映射表
    aux_table: crate::aux::AuxTable,
    /// 自定义短语表（支持静态与 `{date}`/`{time}`/`{iso}`/`{uuid}` 动态模板）
    snippets: snippets::Snippets,
    /// 中英文自动加空格开关（盘古之白）
    auto_space: bool,
    /// 内联快捷计算器开关（`=` 前缀触发）
    calculator: bool,
    /// 快捷特殊符号面板开关（`/` 前缀触发）
    quick_symbol: bool,
    /// 繁体输出开关
    traditional: bool,
    /// 首字母大写自动进英文补全开关
    capital_english: bool,
    /// 上一次落入当前输入框的末尾字符（供盘古之白判断中英边界；失焦/移动光标/退格时清空）
    last_committed_tail: Option<char>,
    /// 当前焦点是否处于敏感输入框（如浏览器无痕窗口 / 密码框），由平台前端通知
    sensitive: bool,
    /// 上一次上屏的词（用来记个人 bigram 并按上文重排候选）
    prev_word: Option<String>,
    /// 可选的字形覆盖检查器（由 UI 前端注入，如 `Painter::glyph_checker`）：
    /// 自动跳过当前系统字体完全无法渲染（会显示「口中间一个叉」缺字框）的极生僻字候选
    glyph_filter: Option<GlyphFilter>,
    /// 英文候选词表（`[english] enabled = false` 时是 None，那就一个英文候选都不出）
    english: Option<english::Words>,
    /// 一次最多给几个英文候选
    english_limit: usize,
    /// Shift 按下之后还没抬起来，且中间没按别的键（"轻按 Shift"用）：
    /// 记录按下的那一刻及对应左右键，抬起时检验是否在 `shift_tap_ms` 阈值内
    shift_tap: Option<(crate::Key, std::time::Instant)>,
    /// 中文双引号 / 单引号配对状态（false = 下次出左引号“/‘，true = 下次出右引号”/’）
    double_quote_open: bool,
    single_quote_open: bool,
    /// 紧邻上一键若刚上屏了中文引号，记下种类，方便立刻按退格删除时回滚开闭状态
    last_quote: Option<QuoteKind>,
    /// 紧邻上一键在非组词态下敲了半角数字：紧随其后的 `.` / `:` 保持半角（`3.14`、`0.8.1`、`12:30`）
    after_digit: bool,

    /// 攒着的东西：要么是拼音（全小写），要么是英文原文（混进了大写字母）
    buffer: String,
    /// 编码编辑光标在 `buffer` 中的字符位置（`0..=buffer.chars().count()`）
    edit_cursor: usize,
    /// 选中的是**池子里**第几个候选（当前是第几页由它算出来）
    cursor: usize,
    /// 被我们吃掉的按键：它们的抬起事件也得吃掉，
    /// 否则应用会收到"没按下就直接抬起"，修饰键状态可能错乱
    consumed: Vec<u32>,

    /// 这次输入里用户已经挑过的部分（键 + 文字）：整句拼完之后存进词库，
    /// 下次敲同一串键就直接给这个句子
    picked_keys: String,
    picked_text: String,
    /// 挑过几段（挑过 2 段以上才算"他自己拼的句子"，值得记）
    picked_parts: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuoteKind {
    Double,
    Single,
}

impl Engine {
    pub fn new(dict: Dict, scheme: Box<dyn Scheme>, settings: Settings) -> Self {
        Self {
            dict,
            scheme,
            limit: settings.limit.max(1),
            pool_size: settings.pool.max(settings.limit.max(1)),
            pool: Vec::new(),
            picked_keys: String::new(),
            picked_text: String::new(),
            picked_parts: 0,
            mode: settings.start_mode,
            toggle: settings.toggle_keys,
            shift_tap_ms: settings.shift_tap_ms,
            page_keys: settings.page_keys,
            left_right: settings.left_right,
            indicator: settings.indicator,
            chinese_punctuation: settings.chinese_punctuation,
            predict: settings.predict,
            learn: settings.learn,
            bracket_pick: settings.bracket_pick,
            quick_pick: settings.quick_pick,
            aux_code: settings.aux_code,
            aux_table: settings.aux_table,
            snippets: settings.snippets,
            auto_space: settings.auto_space,
            calculator: settings.calculator,
            quick_symbol: settings.quick_symbol,
            traditional: settings.traditional,
            capital_english: settings.capital_english,
            last_committed_tail: None,
            sensitive: false,
            prev_word: None,
            glyph_filter: None,
            // 词表在这里一次性读进内存（外部文件，读不了就用二进制里那份兜底）。
            // 英文候选关掉的话连读都不读
            english: settings.english.then(|| {
                english::Words::load_with_packs(
                    settings.english_path.as_deref(),
                    settings.english_extra.as_deref(),
                    &settings.english_packs,
                )
            }),
            english_limit: settings.english_limit,
            shift_tap: None,
            double_quote_open: false,
            single_quote_open: false,
            last_quote: None,
            after_digit: false,
            buffer: String::new(),
            edit_cursor: 0,
            cursor: 0,
            consumed: Vec::new(),
        }
    }

    /// 按配置文件建引擎：打开词库、装上方案
    pub fn from_config(config: &Config) -> dict::Result<Self> {
        let (dict, scheme) = config.build_engine_parts()?;
        Ok(Self::new(dict, scheme, config.settings()?))
    }

    /// 按配置文件建引擎，但显式指定用户数据文件路径（供 `pliers lookup` 挂临时副本只读试打）
    pub fn from_config_with_user_path(
        config: &Config,
        user_path: &std::path::Path,
    ) -> dict::Result<Self> {
        let (dict, scheme) = config.build_engine_parts_with_user_path(user_path)?;
        Ok(Self::new(dict, scheme, config.settings()?))
    }

    /// 注入或清除候选字形覆盖过滤器（前端 UI 在字体就绪/切换皮肤后调用）
    pub fn set_glyph_filter(&mut self, filter: Option<GlyphFilter>) {
        self.glyph_filter = filter;
        if !self.buffer.is_empty() {
            self.refresh_pool();
            self.cursor = 0;
        }
    }

    /// 现在中文还是英文
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// 是否处于繁体中文输出模式
    pub fn traditional(&self) -> bool {
        self.traditional
    }

    /// 切换简体 / 繁体输出模式
    pub fn set_traditional(&mut self, traditional: bool) {
        self.traditional = traditional;
    }

    /// 按当前简繁开关格式化单个候选词的展示与上屏文本（英文词保持原样）
    fn format_output(&self, text: &str, is_english: bool) -> String {
        if self.traditional && !is_english {
            zhconv::to_traditional(text)
        } else {
            text.to_string()
        }
    }

    /// 直接定模式（换配置重建引擎之后，把用户原来在用的模式接上）。
    /// 顺手清掉组词状态 —— 换了方案，旧的拼音串已经没有意义
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.prev_word = None;
        self.last_committed_tail = None;
        self.clear_composing();
    }

    /// 把"正在打的这串"塞回来（改配置重建引擎之后用：`pliers set` 不该把打到一半的拼音弄丢）。
    /// 候选会按当前方案重新查一遍
    pub fn set_text(&mut self, text: &str) {
        self.buffer.clear();
        self.buffer.push_str(text);
        self.edit_cursor = self.buffer.chars().count();
        self.cursor = 0;
        self.refresh_pool();
    }

    /// 切换模式时要不要弹个提示（协议层问它）
    pub fn indicator(&self) -> bool {
        self.indicator
    }

    /// 设置当前输入框是否敏感（无痕窗口 / 密码框等）。
    /// 敏感态下允许正常打字，但绝不写入 `user.db`，并清空跨框 `prev_word` 防止隐私泄漏。
    pub fn set_sensitive(&mut self, sensitive: bool) {
        self.sensitive = sensitive;
        if sensitive {
            self.prev_word = None;
            self.forget_picks();
        }
    }

    /// 当前是否允许将选词结果写入 `user.db`（需全局开启学习且不在敏感输入框内）
    pub fn learning(&self) -> bool {
        self.learn && !self.sensitive
    }

    /// 现在用的是哪套方案（日志/查库名）
    pub fn scheme_name(&self) -> &str {
        self.scheme.name()
    }

    /// 方案的展示名称（托盘/状态栏/CLI 用）
    pub fn scheme_label(&self) -> String {
        self.scheme.label()
    }

    /// 英文词表里有多少词（没开英文候选就是 None）—— `pliers status` 报数用
    pub fn english_words(&self) -> Option<usize> {
        self.english.as_ref().map(english::Words::len)
    }

    /// 英文词表是从哪儿来的（外部文件 / 内置兜底）—— `pliers status` 报给人看
    pub fn english_source(&self) -> Option<String> {
        self.english.as_ref().map(|words| words.source().label())
    }

    /// 词库体检数字（词条数、单字、用户词频）—— `pliers status` 报数用。
    /// 导入工具把总数写进了 `meta`，所以这里是读小抄，不会去扫 100 万行
    pub fn dict_stats(&self) -> dict::Result<dict::Stats> {
        self.dict.stats()
    }

    /// 预编辑串原文（拼音 / 码）
    pub fn text(&self) -> &str {
        &self.buffer
    }

    /// 当前编码光标在 `self.buffer` 中的 UTF-8 字节偏移
    fn edit_cursor_byte(&self) -> usize {
        self.buffer
            .char_indices()
            .nth(self.edit_cursor)
            .map_or(self.buffer.len(), |(idx, _)| idx)
    }

    /// 在当前编码光标位置插入一个字符，并将光标右移一格
    fn insert_char(&mut self, ch: char) {
        let byte_idx = self.edit_cursor_byte();
        self.buffer.insert(byte_idx, ch);
        self.edit_cursor += 1;
    }

    /// 删除编码光标左侧的一个字符（若已在开头则无操作）
    fn backspace_char(&mut self) {
        if self.edit_cursor == 0 {
            return;
        }
        let target_char = self.edit_cursor - 1;
        if let Some((byte_idx, _)) = self.buffer.char_indices().nth(target_char) {
            self.buffer.remove(byte_idx);
            self.edit_cursor -= 1;
        }
    }

    /// 若编码光标不在末尾，删除光标右侧的一个字符并返回 `true`；已在末尾时返回 `false`
    fn delete_char_forward(&mut self) -> bool {
        let len = self.buffer.chars().count();
        if self.edit_cursor >= len {
            return false;
        }
        if let Some((byte_idx, _)) = self.buffer.char_indices().nth(self.edit_cursor) {
            self.buffer.remove(byte_idx);
            return true;
        }
        false
    }

    /// 按需重算当前页的评分构成，避免给日常按键和候选对象增加开销。
    pub fn explain_page(&self) -> Vec<CandidateExplanation> {
        let scheme = self.scheme.name();
        self.pool
            .iter()
            .skip(self.page_start())
            .take(self.limit)
            .map(|c| {
                let code = c.code.as_deref();
                CandidateExplanation {
                    text: self.format_output(&c.text, c.english),
                    code: c.code.clone(),
                    segments: c.segments.clone(),
                    weight: code.and_then(|key| self.dict.base_weight(scheme, key, &c.text)),
                    boost: code.map(|key| self.dict.user_boost_score_for(key, &c.text)),
                    sentence: code.filter(|_| !c.segments.is_empty()).and_then(|key| {
                        crate::sentence::explain_segments(
                            &self.dict,
                            scheme,
                            key,
                            &c.segments,
                            self.prev_word.as_deref(),
                        )
                    }),
                }
            })
            .collect()
    }

    /// 现在这一屏该显示什么：当前页的候选 + 这一页里选中的是第几个 + 编码光标字节位置
    pub fn preedit(&self) -> Preedit {
        let page = self.page();
        let start = page * self.limit;
        let end = (start + self.limit).min(self.pool.len());
        let plain_scheme_input = !self.buffer.is_empty()
            && !self.in_calc_mode()
            && !self.in_symbol_mode()
            && !self.literal();
        let (display_text, display_cursor_byte) = if plain_scheme_input {
            if let Some((main, aux)) = self.split_aux_buffer() {
                let main_chars = main.chars().count();
                if let Some((formatted_main, mapped_cur)) = self
                    .scheme
                    .format_preedit(main, self.edit_cursor.min(main_chars))
                {
                    let display = format!("{formatted_main}`{aux}");
                    let cur = if self.edit_cursor <= main_chars {
                        mapped_cur
                    } else {
                        let extra_chars = self.edit_cursor - main_chars;
                        let tail = &display[formatted_main.len()..];
                        tail.char_indices()
                            .nth(extra_chars)
                            .map_or(display.len(), |(idx, _)| formatted_main.len() + idx)
                    };
                    (Some(display), Some(cur))
                } else {
                    (None, None)
                }
            } else {
                match self.scheme.format_preedit(&self.buffer, self.edit_cursor) {
                    Some((text, cur)) => (Some(text), Some(cur)),
                    None => (None, None),
                }
            }
        } else {
            (None, None)
        };
        let pinyin_hint = if plain_scheme_input {
            let main = self
                .split_aux_buffer()
                .map_or(self.buffer.as_str(), |(m, _)| m);
            self.scheme.pinyin_hint(main)
        } else {
            None
        };
        Preedit {
            text: self.buffer.clone(),
            cursor_byte: self.edit_cursor_byte(),
            display_text,
            display_cursor_byte,
            pinyin_hint,
            candidates: self.pool[start..end]
                .iter()
                .map(|candidate| self.format_output(&candidate.text, candidate.english))
                .collect(),
            selected: self.cursor.saturating_sub(start),
            page,
            // 池子是空的就算 0 页，候选框那边看到 candidates 为空就会收起来
            pages: self.pool.len().div_ceil(self.limit),
        }
    }

    /// 现在在第几页
    fn page(&self) -> usize {
        self.cursor / self.limit
    }

    /// 现在这一页的第一个候选在池子里的下标
    fn page_start(&self) -> usize {
        self.page() * self.limit
    }

    /// 当前是否处于内联快捷计算器模式（`=` 开头）
    fn in_calc_mode(&self) -> bool {
        self.calculator && self.buffer.starts_with('=')
    }

    /// 当前是否处于快捷特殊符号模式（`/` 开头）
    fn in_symbol_mode(&self) -> bool {
        self.quick_symbol && self.buffer.starts_with('/')
    }

    /// 若开启辅助码且缓冲中含有反引号 `` ` ``，拆为 `(主编码, 辅助码后缀)`
    pub(super) fn split_aux_buffer(&self) -> Option<(&str, &str)> {
        if !self.aux_code || self.in_calc_mode() || self.in_symbol_mode() || self.literal() {
            return None;
        }
        let (main, aux) = self.buffer.split_once('`')?;
        (!main.is_empty()).then_some((main, aux))
    }

    /// 当前编码编辑光标是否处于反引号 `` ` `` 之后的辅助码区域
    pub(super) fn cursor_in_aux(&self) -> bool {
        self.split_aux_buffer()
            .is_some_and(|(main, _)| self.edit_cursor > main.chars().count())
    }

    /// 这串是不是"英文/代码原文"：里面混着大写字母或连接符号（`- _ . / : @ +` 等）。
    /// 是的话不再匹配中文拼音，但会把原文（以及纯字母时的大小写感知英文补全）保留在选词框内，
    /// 避免选词框突然消失；默认选中原文，空格/回车直接上屏
    fn literal(&self) -> bool {
        self.buffer
            .chars()
            .any(|c| c.is_ascii_uppercase() || is_code_connector(c))
    }

    /// 当前组词缓冲是否处于英文/代码上下文（不像拼音，或当前选中候选已经是英文/原文）
    fn english_or_code_buffer(&self) -> bool {
        if self.buffer.is_empty() {
            return false;
        }
        if !self.scheme.looks_pinyin(&self.buffer) {
            return true;
        }
        self.pool
            .get(self.cursor)
            .is_some_and(|c| c.english || c.raw)
    }

    /// 记下"这一次按下被我们吃掉了"：它的抬起也得吃掉，不然应用会收到一个
    /// 没按下过的抬起。同一个键只记一笔 —— 长按重复会把同一个键喂很多次，
    /// 记成一堆没有意义（抬起时本来就一次清光）
    fn eat(&mut self, keycode: u32) {
        if !self.consumed.contains(&keycode) {
            self.consumed.push(keycode);
        }
    }

    /// 输入框失焦：按住没放的键不会再有抬起事件了，账本一起清掉。
    /// 注意**不动 mode** —— 切到英文之后换个窗口，还是英文
    pub fn reset(&mut self) {
        self.abandon();
        self.prev_word = None;
        self.consumed.clear();
        self.shift_tap = None;
        self.double_quote_open = false;
        self.single_quote_open = false;
        self.last_quote = None;
        self.after_digit = false;
        self.last_committed_tail = None;
    }

    /// 映射中文标点：双引号 `"` 与单引号 `'` 成对交替输出 `“`/`”` 和 `‘`/`’`，其余查固定映射表
    fn map_chinese_punctuation(&mut self, ch: char) -> Option<&'static str> {
        match ch {
            '"' => {
                let out = if self.double_quote_open { "”" } else { "“" };
                self.double_quote_open = !self.double_quote_open;
                self.last_quote = Some(QuoteKind::Double);
                Some(out)
            }
            '\'' => {
                let out = if self.single_quote_open { "’" } else { "‘" };
                self.single_quote_open = !self.single_quote_open;
                self.last_quote = Some(QuoteKind::Single);
                Some(out)
            }
            other => {
                let out = chinese_punctuation(other)?;
                self.last_quote = None;
                Some(out)
            }
        }
    }

    /// 切中英文：正在组的词不能被丢掉，交出来让调用方上屏（返回 Some(原始拼音)）。
    /// 协议层看到 mode 变了会去清预编辑、弹提示
    fn switch_mode(&mut self) -> Option<String> {
        self.mode = self.mode.toggle();
        self.prev_word = None;
        self.last_quote = None;
        self.after_digit = false;
        self.last_committed_tail = None;
        self.take_raw()
    }

    /// 现在是不是挂着"上屏后联想"（预编辑串为空但候选池里有下一词联想）
    fn predicting(&self) -> bool {
        self.buffer.is_empty() && !self.pool.is_empty()
    }

    /// 退掉挂着的联想并清掉上文记忆
    fn dismiss_prediction(&mut self) {
        self.clear_composing();
        self.prev_word = None;
    }

    /// 如果开了联想，把下一个词装进候选池：
    /// 个人 `user_bigram` 优先；冷启动无个人记录时，用内置静态语言模型兜底（并过滤黑名单）
    fn load_predictions(&mut self, prev: &str) -> bool {
        if !self.predict || prev.is_empty() {
            return false;
        }
        let personal = self.dict.next_words(prev, self.pool_size);
        let next = if !personal.is_empty() {
            personal
        } else {
            let hide_key = format!("#predict:{prev}");
            let hidden = self.dict.hidden(&hide_key);
            if hidden.iter().any(|item| item == "*") {
                Vec::new()
            } else {
                self.dict
                    .static_lm_predictions(prev, self.pool_size + hidden.len())
                    .into_iter()
                    .filter(|word| !hidden.contains(word))
                    .take(self.pool_size)
                    .collect()
            }
        };
        if next.is_empty() {
            return false;
        }
        self.pool = next.into_iter().map(Candidate::prediction).collect();
        self.cursor = 0;
        true
    }

    /// 放弃这次组词（Esc、切模式、失焦）：连"已经挑了几段"一起忘掉 ——
    /// 用户不要这句话了，没有道理再记进词库
    fn abandon(&mut self) {
        self.clear_composing();
        self.forget_picks();
    }

    /// 组词结束（上屏 / 取消）：只清组词状态，按键账本留着 ——
    /// 刚刚那个键（空格、数字、Esc）的**抬起**还得吃掉，不然应用会收到
    /// 一个"没按下过就抬起"的野按键
    fn clear_composing(&mut self) {
        self.buffer.clear();
        self.edit_cursor = 0;
        self.cursor = 0;
        self.pool.clear();
    }
}
