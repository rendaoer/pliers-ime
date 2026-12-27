//! 配置项单一数据源（Single Source of Truth）。
//!
//! 交互菜单、行式菜单、`config list`、`config get`、帮助文本、拼写建议、
//! Shell 补全（含枚举值补全）全部从 [`SETTINGS`] 派生，确保不再漂移或漏项。

use pliers_engine::{Config, Mode, SchemeConfig};

use crate::ui;

/// 配置项的值类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// 固定枚举选项
    Choice(&'static [&'static str]),
    /// 自由文本（路径、数字、自定义名称）
    Text,
}

/// 一项配置的完整元数据
#[derive(Debug, Clone, Copy)]
pub struct SettingSpec {
    /// 配置文件里的点分键名，如 `"scheme.kind"`
    pub key: &'static str,
    /// 中文短标签（交互菜单左列）
    pub label: &'static str,
    /// 所属分组名（给 `config list` 展示用）
    pub group: &'static str,
    /// 控制 socket `status` 报回来的字段名
    pub status_field: &'static str,
    /// 值的类型与枚举列表
    pub kind: ValueKind,
    /// 简短说明（用于 `config list` 与帮助）
    pub desc: &'static str,
}

impl SettingSpec {
    /// 可选项提示文本
    pub fn options_hint(&self) -> String {
        match self.kind {
            ValueKind::Choice(allowed) => allowed.join(" / "),
            ValueKind::Text => "手输".to_string(),
        }
    }

    /// 格式化展示值：开关类显示成「开/关」，空值显示「—」（字体留空显示「自动」）
    pub fn display_value(&self, raw: &str) -> String {
        if raw.is_empty() {
            return if self.key == "popup.font" {
                "自动".to_string()
            } else {
                "—".to_string()
            };
        }
        match self.kind {
            ValueKind::Choice(allowed) if allowed == ["true", "false"] => {
                ui::on_off(raw).to_string()
            }
            _ => raw.to_string(),
        }
    }

    /// 子页面里每个枚举选项的左侧展示名（布尔项附带中文字样，其余保持配置原值）
    pub fn choice_label(&self, value: &str) -> String {
        match self.kind {
            ValueKind::Choice(allowed) if allowed == ["true", "false"] => match value {
                "true" => "开 (true)".to_string(),
                "false" => "关 (false)".to_string(),
                _ => value.to_string(),
            },
            _ => value.to_string(),
        }
    }

    /// 子页面里每个枚举选项的作用说明，确保进入子页面时每个选项都写清用途
    pub fn choice_desc(&self, value: &str) -> &'static str {
        match (self.key, value) {
            ("scheme.kind", "full-pinyin") => "标准全拼（支持整句拼词与模糊音）",
            ("scheme.kind", "double-pinyin") => "双拼（两键一字，需配合双拼键位使用）",
            ("scheme.kind", "wubi") => "五笔 / 郑码 / 仓颉等码表方案（读取 wubi.db）",
            ("scheme.kind", "custom") => "自定义方案（加载 ~/.config/pliers/schemes/*.toml）",

            ("scheme.layout", "natural") => "自然码双拼键位",
            ("scheme.layout", "flypy") => "小鹤双拼键位",
            ("scheme.layout", "mspy") => "微软双拼键位（含分号）",
            ("scheme.layout", "none") => "不指定内置双拼键位",

            ("scheme.sentence", "true") => "开启整句拼词候选（推荐，连续输入自动组句）",
            ("scheme.sentence", "false") => "仅按词库词条匹配，不生成整句候选",

            ("dict.max_candidates", "1") => "每页显示 1 个候选",
            ("dict.max_candidates", "2") => "每页显示 2 个候选（数字键 1–2 选词）",
            ("dict.max_candidates", "3") => "每页显示 3 个候选（数字键 1–3 选词）",
            ("dict.max_candidates", "4") => "每页显示 4 个候选（数字键 1–4 选词）",
            ("dict.max_candidates", "5") => "每页显示 5 个候选（数字键 1–5 选词）",
            ("dict.max_candidates", "6") => "每页显示 6 个候选（数字键 1–6 选词）",
            ("dict.max_candidates", "7") => "每页显示 7 个候选（默认，数字键 1–7 选词）",
            ("dict.max_candidates", "8") => "每页显示 8 个候选（数字键 1–8 选词）",
            ("dict.max_candidates", "9") => "每页显示 9 个候选（数字键 1–9 选词）",

            ("engine.toggle_keys", "ctrl+space") => "按 Ctrl+空格 切换中英文（默认，Windows 习惯）",
            ("engine.toggle_keys", "shift") => "轻按左/右 Shift 切换中英文",
            ("engine.toggle_keys", "ctrl+space,shift") => "Ctrl+空格 与轻按 Shift 两种切换方式同时生效",

            ("engine.start_mode", "chinese") => "启动输入法后默认进入中文输入模式",
            ("engine.start_mode", "english") => "启动输入法后默认进入英文直出模式",

            ("engine.indicator", "true") => "切换中英文时在光标处短暂弹出「中 / 英」提示",
            ("engine.indicator", "false") => "静默切换，不在光标处弹出提示小方块",

            ("engine.chinese_punctuation", "true") => "中文模式下标点自动转为全角中文标点（，。！？等）",
            ("engine.chinese_punctuation", "false") => "中文模式下仍直接输出英文半角标点",

            ("english.enabled", "true") => "中文模式下输入字母时同时提供英文单词补全",
            ("english.enabled", "false") => "关闭英文补全，只输出中文候选",

            ("english.limit", "1") => "候选框中最多混入 1 个英文补全词",
            ("english.limit", "2") => "候选框中最多混入 2 个英文补全词",
            ("english.limit", "3") => "候选框中最多混入 3 个英文补全词",
            ("english.limit", "4") => "候选框中最多混入 4 个英文补全词",
            ("english.limit", "5") => "候选框中最多混入 5 个英文补全词（默认）",
            ("english.limit", "6") => "候选框中最多混入 6 个英文补全词",
            ("english.limit", "7") => "候选框中最多混入 7 个英文补全词",
            ("english.limit", "8") => "候选框中最多混入 8 个英文补全词",
            ("english.limit", "9") => "候选框中最多混入 9 个英文补全词",

            ("tray.menu", "grouped") => "按功能分组折叠的托盘右键菜单（默认，更清爽）",
            ("tray.menu", "flat") => "所有配置项平铺展开的托盘右键菜单",

            ("engine.predict", "true") => "上屏后按个人习惯联想下一个词",
            ("engine.predict", "false") => "上屏后不显示联想候选",

            ("popup.theme", "auto") => "跟随系统浅/深色自动切换（清透浅色 ↔ 静谧深色，默认）",
            ("popup.theme", "light") => "清透浅色（柔白底 + 淡冰蓝微光胶囊）",
            ("popup.theme", "dark") => "静谧深色（深石墨底 + 星蓝微光胶囊）",
            ("popup.theme", "catppuccin-latte") => "Catppuccin Latte（暖白柔和浅色）",
            ("popup.theme", "catppuccin-mocha") => "Catppuccin Mocha（深紫灰暗色）",
            ("popup.theme", "nord") => "Nord（北欧冷蓝暗色）",
            ("popup.theme", "tokyo-night") => "Tokyo Night（东京夜深蓝暗色）",
            ("popup.theme", "gruvbox-dark") => "Gruvbox Dark（复古暖棕暗色）",

            ("popup.layout", "horizontal") => "候选词横向单行排列（默认）",
            ("popup.layout", "vertical") => "候选词纵向列表排列（推荐配合开启框内编码）",

            ("popup.show_preedit", "true") => "在候选框顶部同步显示当前输入编码（竖排推荐）",
            ("popup.show_preedit", "false") => "仅依赖应用内预编辑，不在候选框顶部重复显示",

            ("engine.page_keys", "arrows,page") => "↑↓ 与 PgUp/PgDn 翻页，Tab/S-Tab 逐个选词（默认）",
            ("engine.page_keys", "arrows,page,tab") => "↑↓、PgUp/PgDn 与 Tab/S-Tab 均用于整页翻页",
            ("engine.page_keys", "page,tab") => "PgUp/PgDn 与 Tab 翻页，↑↓ 改为逐个选词",
            ("engine.page_keys", "arrows,page,bracket") => "增加 [ ] 整页翻页（同时停用 [ ] 以词定字）",
            ("engine.page_keys", "arrows,page,minus_equal") => "增加 - = 整页翻页（传统 Rime 习惯）",
            ("engine.page_keys", "arrows,page,comma_period") => "增加 , . 整页翻页（仅组词时生效）",

            ("engine.left_right", "cursor") => "←/→ 移动编码光标，方便中途插入或改字（默认）",
            ("engine.left_right", "candidate") => "←/→ 在当前页候选词之间左右逐个切换焦点",

            ("engine.learn", "true") => "记录个人词频与搭配到 user.db（无痕/密码框自动暂停）",
            ("engine.learn", "false") => "隐私模式：只读已有学习数据，暂停一切写入",

            ("engine.bracket_pick", "true") => "组词时按 [ 取当前词首字、按 ] 取尾字（以词定字）",
            ("engine.bracket_pick", "false") => "关闭以词定字，[ ] 按普通标点输入",

            ("engine.auto_space", "true") => "连续提交的中英文或数字之间自动补半角空格（盘古之白）",
            ("engine.auto_space", "false") => "不自动插空格，按原样提交（默认）",

            ("engine.calculator", "true") => "输入 = 开头触发内联表达式求值与中文金额大写",
            ("engine.calculator", "false") => "关闭内联计算器，= 作为普通符号输入",

            ("engine.quick_symbol", "true") => "输入 / 触发特殊符号与 Emoji 快捷面板（如 /jt、/bq）",
            ("engine.quick_symbol", "false") => "关闭快捷面板，/ 作为普通标点输入",

            ("engine.traditional", "true") => "离线转为繁体中文输出（与简体共用学习词频）",
            ("engine.traditional", "false") => "正常输出简体中文（默认）",

            ("engine.capital_english", "true") => "中文模式下敲大写字母自动进入英文原文与补全（如 NixOS）",
            ("engine.capital_english", "false") => "大写字母不自动切换为英文原文补全",

            _ => self.desc,
        }
    }

    /// 从已解析的 `Config` 中读取该项的原始字符串值
    pub fn value_from_config(&self, config: &Config) -> String {
        match self.key {
            "scheme.kind" => match &config.scheme {
                SchemeConfig::FullPinyin { .. } => "full-pinyin".into(),
                SchemeConfig::DoublePinyin { .. } => "double-pinyin".into(),
                SchemeConfig::Wubi { .. } => "wubi".into(),
                SchemeConfig::Custom { .. } => "custom".into(),
            },
            "scheme.layout" => match &config.scheme {
                SchemeConfig::DoublePinyin { layout, .. } => layout.clone(),
                _ => String::new(),
            },
            "scheme.sentence" => match &config.scheme {
                SchemeConfig::FullPinyin { sentence, .. }
                | SchemeConfig::DoublePinyin { sentence, .. } => sentence.to_string(),
                SchemeConfig::Wubi { .. } | SchemeConfig::Custom { .. } => "false".into(),
            },
            "scheme.fuzzy" => match &config.scheme {
                SchemeConfig::FullPinyin { fuzzy, .. } => fuzzy.join(","),
                _ => String::new(),
            },
            "scheme.name" => match &config.scheme {
                SchemeConfig::Wubi { name, .. } | SchemeConfig::Custom { name } => name.clone(),
                _ => String::new(),
            },
            "dict.path" => config.dict_path().display().to_string(),
            "dict.wubi_path" => config.wubi_path().display().to_string(),
            "dict.user_path" => config.user_path().display().to_string(),
            "dict.packs" => config.dict.packs.join(","),
            "dict.max_candidates" => config.dict.max_candidates.to_string(),
            "dict.pool_size" => config.dict.pool_size.to_string(),
            "engine.toggle_keys" => config.engine.toggle_keys.join(","),
            "engine.page_keys" => config.engine.page_keys.join(","),
            "engine.left_right" => config.engine.left_right.as_str().to_string(),
            "engine.start_mode" => match config.engine.start_mode {
                Mode::Chinese => "chinese".into(),
                Mode::English => "english".into(),
            },
            "engine.indicator" => config.engine.indicator.to_string(),
            "engine.chinese_punctuation" => config.engine.chinese_punctuation.to_string(),
            "engine.predict" => config.engine.predict.to_string(),
            "engine.learn" => config.engine.learn.to_string(),
            "engine.bracket_pick" => config.engine.bracket_pick.to_string(),
            "engine.snippets" => config.engine.snippets.clone(),
            "engine.auto_space" => config.engine.auto_space.to_string(),
            "engine.calculator" => config.engine.calculator.to_string(),
            "engine.quick_symbol" => config.engine.quick_symbol.to_string(),
            "engine.traditional" => config.engine.traditional.to_string(),
            "engine.capital_english" => config.engine.capital_english.to_string(),
            "english.enabled" => config.english.enabled.to_string(),
            "english.limit" => config.english.limit.to_string(),
            "english.path" => config.english.path.clone(),
            "english.extra" => config.english.extra.clone(),
            "english.packs" => config.english.packs.join(","),
            "tray.menu" => config.tray.menu.clone(),
            "popup.theme" => config.popup.theme.clone(),
            "popup.layout" => config
                .resolve_skin()
                .map(|s| s.layout.as_str().to_string())
                .unwrap_or_else(|_| "horizontal".into()),
            "popup.font" => config.popup.font.clone().unwrap_or_default(),
            "popup.font_size" => config
                .resolve_skin()
                .map(|s| s.font_size.to_string())
                .unwrap_or_else(|_| "19".into()),
            "popup.show_preedit" => config
                .resolve_skin()
                .map(|s| s.show_preedit.to_string())
                .unwrap_or_else(|_| "false".into()),
            _ => String::new(),
        }
    }
}

/// 全部可配置项（与 `pliers_engine::Config::set` 严格一一对应）。
///
/// 注意：前 19 项的顺序保持稳定（`tools/run_mock_tests.sh` 里按编号测交互模式：
/// 第 3 项是 `scheme.sentence`，第 6 项是 `dict.max_candidates`）。
pub const SETTINGS: &[SettingSpec] = &[
    SettingSpec {
        key: "scheme.kind",
        label: "输入方案",
        group: "方案",
        status_field: "kind",
        kind: ValueKind::Choice(&["full-pinyin", "double-pinyin", "wubi", "custom"]),
        desc: "输入方案（全拼 / 双拼 / 五笔码表 / 自定义）",
    },
    SettingSpec {
        key: "scheme.layout",
        label: "双拼键位",
        group: "方案",
        status_field: "layout",
        kind: ValueKind::Choice(&["natural", "flypy", "mspy", "none"]),
        desc: "双拼键位（自然码 / 小鹤 / 微软 / 自定义）",
    },
    SettingSpec {
        key: "scheme.sentence",
        label: "整句候选",
        group: "方案",
        status_field: "sentence",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "整句拼词候选",
    },
    SettingSpec {
        key: "scheme.name",
        label: "码表名",
        group: "方案",
        status_field: "name",
        kind: ValueKind::Text,
        desc: "码表在 wubi.db 中的方案名（kind = wubi 时）",
    },
    SettingSpec {
        key: "dict.path",
        label: "拼音词库文件",
        group: "词库",
        status_field: "dict_path",
        kind: ValueKind::Text,
        desc: "拼音词库 SQLite 文件路径（pinyin.db）",
    },
    SettingSpec {
        key: "dict.max_candidates",
        label: "一页候选数",
        group: "词库",
        status_field: "candidates",
        kind: ValueKind::Choice(&["1", "2", "3", "4", "5", "6", "7", "8", "9"]),
        desc: "候选框每页展示个数（1–9）",
    },
    SettingSpec {
        key: "dict.pool_size",
        label: "候选池深度",
        group: "词库",
        status_field: "pool",
        kind: ValueKind::Text,
        desc: "候选池最大数量（决定最多翻多少页）",
    },
    SettingSpec {
        key: "engine.toggle_keys",
        label: "中英切换键",
        group: "习惯",
        status_field: "toggle",
        kind: ValueKind::Choice(&["ctrl+space", "shift", "ctrl+space,shift"]),
        desc: "中英文切换快捷键（逗号分隔）",
    },
    SettingSpec {
        key: "engine.start_mode",
        label: "启动模式",
        group: "习惯",
        status_field: "start",
        kind: ValueKind::Choice(&["chinese", "english"]),
        desc: "输入法启动时的初始模式",
    },
    SettingSpec {
        key: "engine.indicator",
        label: "切换提示",
        group: "习惯",
        status_field: "indicator",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "切换中英文时在光标处弹出提示",
    },
    SettingSpec {
        key: "engine.chinese_punctuation",
        label: "中文标点",
        group: "习惯",
        status_field: "chinese_punctuation",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "中文模式下输出全角标点",
    },
    SettingSpec {
        key: "english.enabled",
        label: "英文候选",
        group: "英文",
        status_field: "english",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "中文模式下启用英文单词补全",
    },
    SettingSpec {
        key: "english.limit",
        label: "英文候选个数",
        group: "英文",
        status_field: "english_limit",
        kind: ValueKind::Choice(&["1", "2", "3", "4", "5", "6", "7", "8", "9"]),
        desc: "一次最多展示几个英文候选（1–9）",
    },
    SettingSpec {
        key: "english.path",
        label: "英文词表",
        group: "英文",
        status_field: "english_path",
        kind: ValueKind::Text,
        desc: "英文词表库路径（english.db）",
    },
    SettingSpec {
        key: "dict.user_path",
        label: "用户数据文件",
        group: "词库",
        status_field: "user_path",
        kind: ValueKind::Text,
        desc: "用户词频/自造句/黑名单文件（user.db）",
    },
    SettingSpec {
        key: "dict.wubi_path",
        label: "码表库文件",
        group: "词库",
        status_field: "wubi_path",
        kind: ValueKind::Text,
        desc: "五笔/郑码/仓颉码表库路径（wubi.db）",
    },
    SettingSpec {
        key: "tray.menu",
        label: "托盘菜单样式",
        group: "外观",
        status_field: "tray_menu",
        kind: ValueKind::Choice(&["grouped", "flat"]),
        desc: "托盘右键菜单样式（grouped 分组 / flat 平铺）",
    },
    SettingSpec {
        key: "engine.predict",
        label: "联想候选",
        group: "习惯",
        status_field: "predict",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "上屏后按用户习惯联想下一个词",
    },
    SettingSpec {
        key: "popup.theme",
        label: "候选框主题",
        group: "外观",
        status_field: "popup_theme",
        kind: ValueKind::Choice(pliers_engine::config::POPUP_THEMES),
        desc: "候选框配色主题",
    },
    SettingSpec {
        key: "english.extra",
        label: "自定义英文词",
        group: "英文",
        status_field: "english_extra",
        kind: ValueKind::Text,
        desc: "额外英文词表文件（一行一个词，排最前）",
    },
    SettingSpec {
        key: "scheme.fuzzy",
        label: "全拼模糊音",
        group: "方案",
        status_field: "fuzzy",
        kind: ValueKind::Text,
        desc: "模糊音规则，逗号分隔（如 zh=z,ch=c,sh=s,in=ing）",
    },
    SettingSpec {
        key: "popup.layout",
        label: "候选框布局",
        group: "外观",
        status_field: "popup_layout",
        kind: ValueKind::Choice(&["horizontal", "vertical"]),
        desc: "候选框排列方向（horizontal 横排 / vertical 竖排）",
    },
    SettingSpec {
        key: "popup.font",
        label: "候选框字体",
        group: "外观",
        status_field: "popup_font",
        kind: ValueKind::Text,
        desc: "候选框字体（留空或 auto 自动选用系统最佳简体无衬线字体；支持浏览切换或手输路径）",
    },
    SettingSpec {
        key: "popup.font_size",
        label: "候选框字号",
        group: "外观",
        status_field: "popup_font_size",
        kind: ValueKind::Text,
        desc: "候选框字号（逻辑像素 10–48，默认 19）",
    },
    SettingSpec {
        key: "popup.show_preedit",
        label: "框内显示编码",
        group: "外观",
        status_field: "popup_show_preedit",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "在候选框顶部显示当前输入编码（竖排推荐开启）",
    },
    SettingSpec {
        key: "engine.page_keys",
        label: "候选翻页键",
        group: "习惯",
        status_field: "page_keys",
        kind: ValueKind::Choice(&[
            "arrows,page",
            "arrows,page,tab",
            "page,tab",
            "arrows,page,bracket",
            "arrows,page,minus_equal",
            "arrows,page,comma_period",
        ]),
        desc: "候选框整页翻页键（arrows / page / tab / bracket / minus_equal / comma_period；未加 arrows 或 tab 时对应键用于逐个选词）",
    },
    SettingSpec {
        key: "engine.left_right",
        label: "左右方向键行为",
        group: "习惯",
        status_field: "left_right",
        kind: ValueKind::Choice(&["cursor", "candidate"]),
        desc: "组词中 ←/→ 行为（cursor 编码光标编辑 | candidate 左右逐个选词）",
    },
    SettingSpec {
        key: "engine.learn",
        label: "记录学习词频",
        group: "习惯",
        status_field: "learn",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "是否将选词词频与搭配写入 user.db（false 即隐私模式，只读不写）",
    },
    SettingSpec {
        key: "engine.bracket_pick",
        label: "以词定字",
        group: "习惯",
        status_field: "bracket_pick",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "组词中按 [ 取当前词首字、按 ] 取尾字（未开启 bracket 翻页时生效）",
    },
    SettingSpec {
        key: "engine.snippets",
        label: "自定义短语文件",
        group: "习惯",
        status_field: "snippets_path",
        kind: ValueKind::Text,
        desc: "自定义短语 TOML 文件路径（留空默认加载 ~/.config/pliers/snippets.toml）",
    },
    SettingSpec {
        key: "engine.auto_space",
        label: "中英自动空格",
        group: "习惯",
        status_field: "auto_space",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "盘古之白：连续提交的汉字与英文/数字之间自动补半角空格",
    },
    SettingSpec {
        key: "engine.calculator",
        label: "快捷计算器",
        group: "习惯",
        status_field: "calculator",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "输入 = 触发内联表达式求值与中文金额大写（如 =128*36）",
    },
    SettingSpec {
        key: "engine.quick_symbol",
        label: "快捷符号面板",
        group: "习惯",
        status_field: "quick_symbol",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "输入 / 触发箭头/数学/序号/希腊字母等特殊符号面板（如 /jt、/math）",
    },
    SettingSpec {
        key: "engine.traditional",
        label: "繁体输出",
        group: "习惯",
        status_field: "traditional",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "离线简繁转换：候选与上屏自动输出繁体中文（与简体共用学习词频）",
    },
    SettingSpec {
        key: "engine.capital_english",
        label: "大写自动英文",
        group: "习惯",
        status_field: "capital_english",
        kind: ValueKind::Choice(&["true", "false"]),
        desc: "中文模式下直接敲大写字母自动进入英文原文与补全（如 Hello、NixOS）",
    },
    SettingSpec {
        key: "dict.packs",
        label: "中文分类词包",
        group: "词库",
        status_field: "dict_packs",
        kind: ValueKind::Text,
        desc: "启用的中文分类词包（逗号分隔，如 cn-base,cn-ext；留空自动加载全部）",
    },
    SettingSpec {
        key: "english.packs",
        label: "英文分类词包",
        group: "英文",
        status_field: "english_packs",
        kind: ValueKind::Text,
        desc: "启用的英文分类词包（逗号分隔，如 en-os,en-dev,en-ai,en-acronyms；留空自动加载全部）",
    },
];

/// 按键名查找配置项
pub fn find(key: &str) -> Option<&'static SettingSpec> {
    SETTINGS.iter().find(|spec| spec.key == key)
}

/// 所有配置键名列表
pub fn keys() -> Vec<&'static str> {
    SETTINGS.iter().map(|spec| spec.key).collect()
}

/// 配置项写错时，在错误后面补一句「你是不是想输 xxx」
pub fn with_key_hint(error: String, key: &str) -> String {
    let all = keys();
    match ui::suggest(key, &all, 3) {
        Some(candidate) => format!("{error}\n你是不是想输 `{candidate}`"),
        None => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 全部配置项都能被引擎识别() {
        for spec in SETTINGS {
            let mut config = Config::default();
            // scheme.layout / scheme.name 依赖前置 scheme.kind
            match spec.key {
                "scheme.layout" => config.set("scheme.kind", "double-pinyin").unwrap(),
                "scheme.name" => config.set("scheme.kind", "wubi").unwrap(),
                _ => {}
            }
            let sample = match spec.kind {
                ValueKind::Choice(opts) => opts[0],
                ValueKind::Text => match spec.key {
                    "dict.pool_size" => "100",
                    "popup.font_size" => "20",
                    "scheme.fuzzy" => "zh=z,in=ing",
                    "dict.packs" => "cn-base,cn-ext",
                    "english.packs" => "en-os,en-dev",
                    "english.extra" | "popup.font" => "",
                    _ => "/tmp/test",
                },
            };
            assert!(
                config.set(spec.key, sample).is_ok(),
                "{} = {:?} 不被 Config::set 接受",
                spec.key,
                sample
            );
            // 读取也不该 panic
            let _ = spec.value_from_config(&config);
        }
    }

    #[test]
    fn 每个枚举选项都有作用说明() {
        for spec in SETTINGS {
            if let ValueKind::Choice(opts) = spec.kind {
                for opt in opts {
                    let desc = spec.choice_desc(opt);
                    assert!(!desc.is_empty(), "{} = {} 缺少选项作用说明", spec.key, opt);
                }
            }
        }
    }

    #[test]
    fn 关键项索引保持稳定以兼容集成测试() {
        // tools/run_mock_tests.sh 的行式交互按编号 3 改整句候选、按上下 5 步（索引 5 = 第 6 项）改候选数
        assert_eq!(SETTINGS[2].key, "scheme.sentence");
        assert_eq!(SETTINGS[5].key, "dict.max_candidates");
    }

    #[test]
    fn 配置项写错有建议() {
        let hint = with_key_hint("不认识的配置项".into(), "scheme.kidn");
        assert!(hint.contains("scheme.kind"), "{hint}");
        assert_eq!(with_key_hint("x".into(), "zzzzzzzzzzzz"), "x");
    }
}
