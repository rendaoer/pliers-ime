//! 在线修改配置项（`pliers set`）与无损写回 TOML 配置文件（`pliers config set`）。

use std::collections::BTreeMap;
use std::path::Path;

use super::{Config, POPUP_THEMES, SchemeConfig, default_layout, default_wubi_name};
use crate::scheme::{FuzzyRules, Layout};
use crate::skin::{self, PopupLayout};
use crate::{LeftRightMode, Mode, PageKeys, ToggleKeys};

impl Config {
    /// 改一项配置（`pliers set <项> <值>` 用），值是命令行上那一串原文。
    ///
    /// 只认下面这些"能在线改"的项，别的项得改配置文件 + `pliers reload`：
    ///
    /// | 项 | 值 |
    /// | --- | --- |
    /// | `scheme.kind` | `full-pinyin` / `double-pinyin` / `table` |
    /// | `scheme.layout` | `natural` / `flypy` / `mspy` / `none`（双拼键位） |
    /// | `scheme.sentence` | `true` / `false`（整句候选） |
    /// | `scheme.name` | 码表名（`kind = "wubi"` 时用，默认 wubi） |
    /// | `dict.path` | 拼音词库文件 |
    /// | `dict.wubi_path` | 码表库文件（五笔/郑码/仓颉，跟拼音词库分开一个文件） |
    /// | `dict.user_path` | 用户数据文件（选过的词/自己拼的句子/拉黑的词） |
    /// | `dict.max_candidates` | 1–9（数字键选词） |
    /// | `dict.pool_size` | 候选池深度 |
    /// | `engine.toggle_keys` | 逗号分隔，如 `ctrl+space,shift` |
    /// | `engine.start_mode` | `chinese` / `english` |
    /// | `engine.indicator` | `true` / `false` |
    /// | `engine.chinese_punctuation` | `true` / `false`（中文标点） |
    /// | `engine.predict` | `true` / `false`（上屏后联想下一个词，默认关） |
    /// | `english.enabled` | `true` / `false`（英文候选） |
    /// | `english.limit` | 一次最多几个英文候选 |
    /// | `english.path` | 词表文件（默认 `~/.local/share/pliers/english.txt`） |
    /// | `english.extra` | 自己额外加的英文词（排在最前面） |
    /// | `popup.theme` | `auto`（跟随系统，默认浅色）/ `light` / `dark` / `catppuccin-mocha` / `catppuccin-latte` / `nord` / `tokyo-night` / `gruvbox-dark` |
    ///
    /// 换 `kind` 时会把另一套方案的字段带过去（比如全拼 → 双拼保留原来的键位），
    /// 省得每换一次都要重设一遍。报错信息是给用户看的，所以都说人话
    pub fn set(&mut self, key: &str, value: &str) -> std::result::Result<(), String> {
        let bad = |what: &str| format!("{key} 只认 {what}，给的是 {value:?}");
        match key {
            "scheme.kind" => {
                let sentence = self.sentence();
                // 现在是双拼的话，把它这套键位记下来：切走再切回来不用重设
                if let SchemeConfig::DoublePinyin { layout, keys, .. } = &self.scheme {
                    self.last_double_pinyin = Some((layout.clone(), keys.clone()));
                }
                let (layout, keys) = self
                    .last_double_pinyin
                    .clone()
                    .unwrap_or_else(|| (default_layout(), BTreeMap::new()));
                self.scheme = match value {
                    "full-pinyin" => SchemeConfig::FullPinyin {
                        sentence,
                        fuzzy: match &self.scheme {
                            SchemeConfig::FullPinyin { fuzzy, .. }
                            | SchemeConfig::DoublePinyin { fuzzy, .. } => fuzzy.clone(),
                            _ => Vec::new(),
                        },
                        typo_correct: match &self.scheme {
                            SchemeConfig::FullPinyin { typo_correct, .. }
                            | SchemeConfig::DoublePinyin { typo_correct, .. } => *typo_correct,
                            _ => true,
                        },
                    },
                    "double-pinyin" => SchemeConfig::DoublePinyin {
                        layout,
                        keys,
                        sentence,
                        fuzzy: match &self.scheme {
                            SchemeConfig::FullPinyin { fuzzy, .. }
                            | SchemeConfig::DoublePinyin { fuzzy, .. } => fuzzy.clone(),
                            _ => Vec::new(),
                        },
                        typo_correct: match &self.scheme {
                            SchemeConfig::FullPinyin { typo_correct, .. }
                            | SchemeConfig::DoublePinyin { typo_correct, .. } => *typo_correct,
                            _ => true,
                        },
                    },
                    // 五笔（郑码/仓颉也走这条）。老名字 "table" 一样认
                    "wubi" | "table" | "五笔" => {
                        let name = match &self.scheme {
                            SchemeConfig::Wubi { name, .. } => name.clone(),
                            _ => default_wubi_name(),
                        };
                        SchemeConfig::Wubi {
                            name,
                            alphabet: None,
                            max_code_len: None,
                            auto_commit: false,
                            prefix_match: true,
                            dict: None,
                        }
                    }
                    "custom" | "自定义" => {
                        let name = match &self.scheme {
                            SchemeConfig::Custom { name } => name.clone(),
                            SchemeConfig::Wubi { name, .. } => name.clone(),
                            _ => String::new(),
                        };
                        SchemeConfig::Custom { name }
                    }
                    _ => return Err(bad("full-pinyin / double-pinyin / wubi / custom")),
                };
            }
            "scheme.layout" => {
                if Layout::preset(value).is_none() {
                    return Err(bad("natural（自然码）/ flypy（小鹤）/ mspy（微软）/ none"));
                }
                match &mut self.scheme {
                    SchemeConfig::DoublePinyin { layout, keys, .. } => {
                        *layout = value.to_string();
                        let remembered = (layout.clone(), keys.clone());
                        self.last_double_pinyin = Some(remembered);
                    }
                    _ => {
                        return Err(
                            "现在不是双拼方案。先 `pliers set scheme.kind double-pinyin`".into(),
                        );
                    }
                }
            }
            "scheme.sentence" => {
                let flag = parse_bool(value).ok_or_else(|| bad("true / false"))?;
                match &mut self.scheme {
                    SchemeConfig::FullPinyin { sentence, .. }
                    | SchemeConfig::DoublePinyin { sentence, .. } => *sentence = flag,
                    SchemeConfig::Wubi { .. } | SchemeConfig::Custom { .. } => {
                        return Err(
                            "当前方案不在主配置中设置整句候选（自定义方案请在方案文件里改）".into(),
                        );
                    }
                }
            }
            "scheme.fuzzy" => {
                let list: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                FuzzyRules::parse(&list)?;
                match &mut self.scheme {
                    SchemeConfig::FullPinyin { fuzzy, .. }
                    | SchemeConfig::DoublePinyin { fuzzy, .. } => *fuzzy = list,
                    _ => return Err("scheme.fuzzy 只在全拼或双拼方案里生效".into()),
                }
            }
            "scheme.typo_correct" => {
                let flag = parse_bool(value).ok_or_else(|| bad("true / false"))?;
                match &mut self.scheme {
                    SchemeConfig::FullPinyin { typo_correct, .. }
                    | SchemeConfig::DoublePinyin { typo_correct, .. } => *typo_correct = flag,
                    _ => {
                        return Err("scheme.typo_correct 只在全拼或双拼方案里生效".into());
                    }
                }
            }
            "scheme.name" => match &mut self.scheme {
                SchemeConfig::Wubi { name, .. } | SchemeConfig::Custom { name } => {
                    *name = value.to_string();
                }
                _ => {
                    return Err(
                        "scheme.name 只在五笔（kind = \"wubi\"）或自定义方案（kind = \"custom\"）里有意义"
                            .into(),
                    );
                }
            },
            "dict.path" => {
                if value.trim().is_empty() {
                    return Err("词库路径不能是空的".into());
                }
                self.dict.path = value.to_string();
            }
            "dict.wubi_path" => {
                if value.trim().is_empty() {
                    return Err("码表库路径不能是空的".into());
                }
                self.dict.wubi_path = value.to_string();
            }
            "dict.user_path" => {
                if value.trim().is_empty() {
                    return Err("用户数据路径不能是空的（想清空用户数据就删那个文件）".into());
                }
                self.dict.user_path = value.to_string();
            }
            "dict.packs" => {
                self.dict.packs = parse_pack_list(value)?;
            }
            "dict.max_candidates" => {
                let count: usize = value
                    .parse()
                    .map_err(|_| bad("一个 1-9 的数字（数字键 1-9 选词）"))?;
                if !(1..=9).contains(&count) {
                    return Err(bad("1-9 之间的数字（数字键 1-9 选词）"));
                }
                self.dict.max_candidates = count;
            }
            "dict.pool_size" => {
                let size: usize = value.parse().map_err(|_| bad("一个正整数"))?;
                if size < self.dict.max_candidates {
                    return Err(format!(
                        "池子（{size}）得比一页（{}）大，不然翻页翻不动",
                        self.dict.max_candidates
                    ));
                }
                self.dict.pool_size = size;
            }
            "popup.theme" => {
                let raw = value.trim();
                let normalized = raw.to_ascii_lowercase();
                if skin::is_auto_theme(raw) {
                    self.popup.theme = skin::THEME_AUTO.to_string();
                } else if POPUP_THEMES.contains(&normalized.as_str()) {
                    self.popup.theme = normalized;
                } else if skin::skin_exists(raw) {
                    // 顺带试解析一遍自定义皮肤，语法错了早拦住
                    let mut preview = self.popup.clone();
                    preview.theme = raw.to_string();
                    skin::resolve(&preview)?;
                    self.popup.theme = raw.to_string();
                } else {
                    return Err(format!(
                        "{key} 找不到皮肤 {value:?}（可选：{}；自定义皮肤放在 {}）",
                        POPUP_THEMES.join(" / "),
                        skin::skins_dir().display()
                    ));
                }
            }
            "popup.theme_light" | "popup.theme_dark" => {
                let raw = value.trim();
                let next = if raw.is_empty() || skin::is_auto_theme(raw) {
                    None
                } else {
                    let normalized = raw.to_ascii_lowercase();
                    if POPUP_THEMES.contains(&normalized.as_str()) {
                        Some(normalized)
                    } else if skin::skin_exists(raw) {
                        let mut preview = self.popup.clone();
                        preview.theme = raw.to_string();
                        skin::resolve(&preview)?;
                        Some(raw.to_string())
                    } else {
                        return Err(format!(
                            "{key} 找不到皮肤 {value:?}（可选：{}；留空恢复默认）",
                            skin::BUILTIN_THEMES.join(" / ")
                        ));
                    }
                };
                if key == "popup.theme_light" {
                    self.popup.theme_light = next;
                } else {
                    self.popup.theme_dark = next;
                }
            }
            "popup.layout" => {
                self.popup.layout = Some(PopupLayout::parse(value)?);
            }
            "popup.font" => {
                let trimmed = value.trim();
                self.popup.font = (!trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto"))
                    .then(|| trimmed.to_string());
            }
            "popup.font_size" => {
                let size: f32 = value
                    .parse()
                    .map_err(|_| bad("10–48 之间的数字（逻辑像素）"))?;
                if !(10.0..=48.0).contains(&size) {
                    return Err(bad("10–48 之间的数字（逻辑像素）"));
                }
                self.popup.font_size = Some(size);
            }
            "popup.show_preedit" => {
                self.popup.show_preedit =
                    Some(parse_bool(value).ok_or_else(|| bad("true / false"))?);
            }
            "popup.preedit_pinyin" => {
                self.popup.preedit_pinyin =
                    Some(parse_bool(value).ok_or_else(|| bad("true / false"))?);
            }
            "popup.shadow" => {
                self.popup.shadow = Some(parse_bool(value).ok_or_else(|| bad("true / false"))?);
            }
            "engine.toggle_keys" => {
                let keys: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(str::to_string)
                    .collect();
                ToggleKeys::parse(&keys)?; // 先验一遍，报错信息它写得更清楚
                self.engine.toggle_keys = keys;
            }
            "engine.shift_tap_ms" => {
                let ms: u64 = value
                    .parse()
                    .map_err(|_| bad("0–2000 之间的毫秒数（0 表示不限时）"))?;
                if ms > 2000 {
                    return Err(bad("0–2000 之间的毫秒数（0 表示不限时）"));
                }
                self.engine.shift_tap_ms = ms;
            }
            "engine.auto_english_purpose" => {
                self.engine.auto_english_purpose =
                    parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.page_keys" => {
                let keys: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(str::to_string)
                    .collect();
                PageKeys::parse(&keys)?;
                self.engine.page_keys = keys;
            }
            "engine.left_right" => {
                self.engine.left_right = LeftRightMode::parse(value)?;
            }
            "engine.start_mode" => {
                self.engine.start_mode = match value {
                    "chinese" | "中" | "中文" => Mode::Chinese,
                    "english" | "英" | "英文" => Mode::English,
                    _ => return Err(bad("chinese / english")),
                };
            }
            "engine.indicator" => {
                self.engine.indicator = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.chinese_punctuation" => {
                self.engine.chinese_punctuation =
                    parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.predict" => {
                self.engine.predict = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.learn" => {
                self.engine.learn = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.bracket_pick" => {
                self.engine.bracket_pick = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.quick_pick" => {
                self.engine.quick_pick = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.aux_code" => {
                self.engine.aux_code = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.aux_table" => {
                self.engine.aux_table = value.trim().to_string();
            }
            "engine.snippets" => {
                self.engine.snippets = value.trim().to_string();
            }
            "engine.auto_space" => {
                self.engine.auto_space = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.calculator" => {
                self.engine.calculator = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.quick_symbol" => {
                self.engine.quick_symbol = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.traditional" => {
                self.engine.traditional = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "engine.capital_english" => {
                self.engine.capital_english =
                    parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "english.enabled" => {
                self.english.enabled = parse_bool(value).ok_or_else(|| bad("true / false"))?;
            }
            "english.limit" => {
                let count: usize = value.parse().map_err(|_| bad("一个正整数"))?;
                if count == 0 || count > 9 {
                    return Err(bad("1-9 之间的数字（英文候选一次给几个）"));
                }
                self.english.limit = count;
            }
            "english.path" => {
                if value.trim().is_empty() {
                    return Err("英文词表路径不能是空的（想清掉就删那个文件）".into());
                }
                self.english.path = value.trim().to_string();
            }
            "english.extra" => {
                // 空串是合法的：回到"不加自己的词"
                self.english.extra = value.trim().to_string();
            }
            "english.packs" => {
                self.english.packs = parse_pack_list(value)?;
            }
            other => {
                return Err(format!(
                    "不认识的配置项 {other:?}（运行 `pliers config list` 查看全部可配置项）"
                ));
            }
        }
        Ok(())
    }
}

/// 组装双拼方案并检查韵母完整性
fn parse_pack_list(raw: &str) -> std::result::Result<Vec<String>, String> {
    let mut out = Vec::new();
    for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        crate::packs::validate_id(item).map_err(|e| e.to_string())?;
        if !out.iter().any(|old| old == item) {
            out.push(item.to_string());
        }
    }
    Ok(out)
}

/// 命令行上的 true/false（也认 1/0、on/off、yes/no，敲着顺手）
fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" | "开" => Some(true),
        "false" | "0" | "off" | "no" | "关" => Some(false),
        _ => None,
    }
}

/// 把一项配置**写回配置文件**（`pliers config set` 用）。
///
/// 用 `toml_edit` 而不是"读出结构再整个序列化"：注释、空行、自己排的顺序都留着 ——
/// 手写的配置文件被工具洗一遍是最气人的。写之前先拿 [`Config::set`] 验一遍，
/// 所以不存在"写进去一个跑不起来的配置"
pub fn write_setting(path: &Path, key: &str, value: &str) -> std::result::Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("读不了 {}：{e}", path.display())),
    };

    // 先验值：解析失败 / 值不合法都在这儿拦住
    let mut check = if text.trim().is_empty() {
        Config::default()
    } else {
        Config::parse(&text).map_err(|e| format!("现在的配置文件有问题，先修好它：{e}"))?
    };
    check.set(key, value)?;

    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("现在的配置文件解析不了：{e}"))?;
    let (section, name) = key
        .split_once('.')
        .ok_or_else(|| format!("配置项要写成 `[段].名字`，比如 scheme.kind，给的是 {key:?}"))?;
    if doc.get(section).is_none() {
        doc[section] = toml_edit::Item::Table(toml_edit::Table::new());
    }
    let table = doc[section]
        .as_table_mut()
        .ok_or_else(|| format!("配置文件里的 [{section}] 不是一张表"))?;
    // 换值的时候把原来那行的"装饰"接过来 —— 行尾注释、缩进都挂在 Value 的 decor 上，
    // 不接的话 `kind = "full-pinyin"   # 说明` 里的注释就没了
    let mut item = toml_value(key, value);
    if let (Some(old), Some(new)) = (table.get(name), item.as_value_mut())
        && let Some(old) = old.as_value()
    {
        *new.decor_mut() = old.decor().clone();
    }
    table[name] = item;

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("建不了目录 {}：{e}", dir.display()))?;
    }
    std::fs::write(path, doc.to_string()).map_err(|e| format!("写不了 {}：{e}", path.display()))?;
    Ok(())
}

/// 配置文件是不是只读的（Nix/Hjem 生成的配置是 symlink 指向只读 store，也可能直接是 444）。
/// 只读时托盘里的 `save` 写不回去，就只改内存、不落盘。
pub fn config_is_read_only(path: &Path) -> bool {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        // 文件不存在：写的时候会新建，不算只读
        Err(_) => return false,
    };
    meta.file_type().is_symlink() || meta.permissions().readonly()
}

/// 值按配置项的类型写：数字写成整数/浮点、开关写成 true/false、数组写数组，别的都是字符串
fn toml_value(key: &str, value: &str) -> toml_edit::Item {
    match key {
        "dict.max_candidates" | "dict.pool_size" | "english.limit" | "engine.shift_tap_ms" => {
            match value.parse::<i64>() {
                Ok(number) => toml_edit::value(number),
                Err(_) => toml_edit::value(value),
            }
        }
        "popup.font_size" => match value.parse::<f64>() {
            Ok(number) => toml_edit::value(number),
            Err(_) => toml_edit::value(value),
        },
        "scheme.sentence"
        | "scheme.typo_correct"
        | "engine.indicator"
        | "engine.chinese_punctuation"
        | "engine.predict"
        | "engine.learn"
        | "engine.bracket_pick"
        | "engine.quick_pick"
        | "engine.aux_code"
        | "engine.auto_space"
        | "engine.calculator"
        | "engine.quick_symbol"
        | "engine.traditional"
        | "engine.capital_english"
        | "engine.auto_english_purpose"
        | "english.enabled"
        | "popup.show_preedit"
        | "popup.preedit_pinyin"
        | "popup.shadow" => match parse_bool(value) {
            Some(flag) => toml_edit::value(flag),
            None => toml_edit::value(value),
        },
        "engine.toggle_keys" | "engine.page_keys" | "scheme.fuzzy" | "dict.packs"
        | "english.packs" => {
            let mut array = toml_edit::Array::new();
            for key in value.split(',').map(str::trim).filter(|k| !k.is_empty()) {
                array.push(key);
            }
            toml_edit::value(array)
        }
        "popup.theme" => {
            if skin::is_auto_theme(value) {
                toml_edit::value(skin::THEME_AUTO)
            } else {
                let normalized = value.trim().to_ascii_lowercase();
                if POPUP_THEMES.contains(&normalized.as_str()) {
                    toml_edit::value(normalized)
                } else {
                    toml_edit::value(value.trim())
                }
            }
        }
        "popup.theme_light" | "popup.theme_dark" => {
            let trimmed = value.trim();
            if trimmed.is_empty() || skin::is_auto_theme(trimmed) {
                toml_edit::value("")
            } else {
                let normalized = trimmed.to_ascii_lowercase();
                if POPUP_THEMES.contains(&normalized.as_str()) {
                    toml_edit::value(normalized)
                } else {
                    toml_edit::value(trimmed)
                }
            }
        }
        "popup.layout" => match PopupLayout::parse(value) {
            Ok(layout) => toml_edit::value(layout.as_str()),
            Err(_) => toml_edit::value(value),
        },
        "popup.font" => {
            let trimmed = value.trim();
            if trimmed.eq_ignore_ascii_case("auto") {
                toml_edit::value("")
            } else {
                toml_edit::value(trimmed)
            }
        }
        "engine.left_right" => match LeftRightMode::parse(value) {
            Ok(mode) => toml_edit::value(mode.as_str()),
            Err(_) => toml_edit::value(value),
        },
        _ => toml_edit::value(value),
    }
}
