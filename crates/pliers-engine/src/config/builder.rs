//! 根据配置构建引擎部件（词库、输入方案、皮肤、设置）。

use std::collections::BTreeMap;
use std::path::Path;

use super::{Config, SchemeConfig, expand};
use crate::custom_scheme::{self, CustomSchemeFile};
use crate::dict::{Dict, Result};
use crate::scheme::{
    CodeTable, DoublePinyin, FullPinyin, FuzzyRules, Layout, Scheme, TableOptions,
};
use crate::skin::{self, ResolvedSkin, SystemColorScheme};
use crate::snippets::Snippets;
use crate::{PageKeys, Settings, ToggleKeys};

impl Config {
    /// 解析最终候选框皮肤（合并内置主题 + 皮肤文件 + `[popup]` 内联覆盖，默认浅色基准）
    pub fn resolve_skin(&self) -> std::result::Result<ResolvedSkin, String> {
        skin::resolve(&self.popup)
    }

    /// 结合当前系统配色偏好解析最终候选框皮肤
    pub fn resolve_skin_for(
        &self,
        system: SystemColorScheme,
    ) -> std::result::Result<ResolvedSkin, String> {
        skin::resolve_with_system(&self.popup, system)
    }

    /// 按配置造一套输入方案
    pub fn build_scheme(&self, dict: &Dict) -> Result<Box<dyn Scheme>> {
        let syllables = dict.syllables();
        Ok(match &self.scheme {
            SchemeConfig::FullPinyin {
                sentence,
                fuzzy,
                typo_correct,
            } => {
                let rules = FuzzyRules::parse(fuzzy)?;
                Box::new(
                    FullPinyin::new(syllables, *sentence)
                        .with_fuzzy(rules)
                        .with_typo_correct(*typo_correct),
                )
            }
            SchemeConfig::DoublePinyin {
                layout,
                keys,
                sentence,
                fuzzy,
                typo_correct,
            } => build_double_pinyin(
                layout,
                keys,
                *sentence,
                fuzzy,
                *typo_correct,
                None,
                syllables,
            )?,
            SchemeConfig::Wubi {
                name,
                alphabet,
                max_code_len,
                auto_commit,
                prefix_match,
                dict: custom_dict,
            } => {
                let mut memory_entries = Vec::new();
                if let Some(raw) = custom_dict
                    && !raw.trim().is_empty()
                {
                    let p = expand(raw);
                    if !custom_scheme::is_sqlite_path(&p) {
                        memory_entries = custom_scheme::load_text_table(&p)?;
                    }
                }
                Box::new(CodeTable::with_options(
                    name,
                    TableOptions {
                        label: Some(name.clone()),
                        alphabet: alphabet.clone(),
                        prefix_match: *prefix_match,
                        max_code_len: *max_code_len,
                        auto_commit: *auto_commit,
                        allow_english: false,
                        memory_entries,
                    },
                ))
            }
            SchemeConfig::Custom { name } => {
                let (file, path) = custom_scheme::load(name)?;
                build_custom_scheme(&file, &path, name, syllables)?
            }
        })
    }

    /// 合成引擎设置：候选个数在 `[dict]` 里，切换键在 `[engine]` 里，英文候选在 `[english]` 里
    pub fn settings(&self) -> Result<Settings> {
        Ok(Settings {
            limit: self.dict.max_candidates,
            pool: self.dict.pool_size,
            chinese_punctuation: self.engine.chinese_punctuation,
            predict: self.engine.predict,
            learn: self.engine.learn,
            bracket_pick: self.engine.bracket_pick,
            quick_pick: self.engine.quick_pick,
            aux_code: self.engine.aux_code,
            aux_table: if self.engine.aux_code {
                crate::aux::AuxTable::load(Some(&self.aux_path()))
            } else {
                crate::aux::AuxTable::default()
            },
            snippets: Snippets::load(Some(&self.snippets_path()), &self.snippets),
            auto_space: self.engine.auto_space,
            calculator: self.engine.calculator,
            quick_symbol: self.engine.quick_symbol,
            traditional: self.engine.traditional,
            capital_english: self.engine.capital_english,
            toggle_keys: ToggleKeys::parse(&self.engine.toggle_keys)?,
            shift_tap_ms: self.engine.shift_tap_ms,
            auto_english_purpose: self.engine.auto_english_purpose,
            page_keys: PageKeys::parse(&self.engine.page_keys)?,
            left_right: self.engine.left_right,
            start_mode: self.engine.start_mode,
            indicator: self.engine.indicator,
            english: self.english.enabled,
            english_path: (!self.english.path.is_empty()).then(|| self.english_path()),
            english_extra: (!self.english.extra.is_empty()).then(|| expand(&self.english.extra)),
            english_packs: self.active_english_packs(),
            english_limit: self.english.limit,
        })
    }

    /// 打开词库（+ 用户数据）+ 建好方案，一步到位。
    ///
    /// 纯内联/纯文本自定义方案无需任何 `.db` 文件，直接以内存空库 + `user.db` 启动。
    pub fn build_engine_parts(&self) -> Result<(Dict, Box<dyn Scheme>)> {
        self.build_engine_parts_with_user_path(&self.user_path())
    }

    /// 同 [`Config::build_engine_parts`]，但显式指定用户数据文件路径
    ///（供 `pliers lookup` 等只读试打工具挂载临时副本，避免写脏真实 `user.db`）。
    pub fn build_engine_parts_with_user_path(
        &self,
        user_path: &Path,
    ) -> Result<(Dict, Box<dyn Scheme>)> {
        match &self.scheme {
            SchemeConfig::Custom { name } => {
                if name.trim().is_empty() {
                    return Err(
                        "自定义方案缺少名称（请设置 scheme.name，例如 `pliers scheme use <名字>`）"
                            .into(),
                    );
                }
                let (file, path) = custom_scheme::load(name)?;
                if file.is_standalone_table(&path) {
                    let dict = Dict::open_user_only(user_path)?;
                    let scheme = build_custom_scheme(&file, &path, name, dict.syllables())?;
                    return Ok((dict, scheme));
                }
                let db_path = match file.resolve_dict_path(&path) {
                    Some(p) => p,
                    None if file.kind == "table" || file.kind == "wubi" => self.wubi_path(),
                    None => self.dict_path(),
                };
                if !db_path.exists() {
                    return Err(format!(
                        "自定义方案 {:?} 需要的词库不存在：{}\n\
                         请检查方案文件 {} 里的 `dict` 字段，或先构建/下载对应词库",
                        file.effective_label(name),
                        db_path.display(),
                        path.display()
                    )
                    .into());
                }
                let dict = Dict::open(&db_path, user_path)?;
                let scheme = build_custom_scheme(&file, &path, name, dict.syllables())?;
                return Ok((dict, scheme));
            }
            SchemeConfig::Wubi {
                dict: Some(raw), ..
            } if !raw.trim().is_empty() && !custom_scheme::is_sqlite_path(&expand(raw)) => {
                let dict = Dict::open_user_only(user_path)?;
                let scheme = self.build_scheme(&dict)?;
                return Ok((dict, scheme));
            }
            _ => {}
        }

        let path = self.active_dict_path();
        let is_pinyin_scheme = matches!(
            self.scheme,
            SchemeConfig::FullPinyin { .. } | SchemeConfig::DoublePinyin { .. }
        );
        if is_pinyin_scheme {
            let pinyin_packs = self.active_pinyin_packs();
            let primary = if crate::packs::has_standalone_base_pack(&pinyin_packs) {
                None
            } else if path.exists() {
                Some(path.as_path())
            } else {
                None
            };
            if primary.is_some() || !pinyin_packs.is_empty() {
                let dict = Dict::open_with_packs(primary, &pinyin_packs, user_path)?;
                let scheme = self.build_scheme(&dict)?;
                return Ok((dict, scheme));
            }
        }
        if !path.exists() {
            return Err(match &self.scheme {
                SchemeConfig::Wubi { .. } => format!(
                    "码表库不存在：{}\n\
                     装一份（用你自己的码表，每行 `词<TAB>码[<TAB>权重]`）：\n\
                     \x20 pliers dict build wubi <码表.txt>\n\
                     （拼音词库是另一个文件：{}，两者互不影响）",
                    path.display(),
                    self.dict_path().display()
                ),
                _ => format!(
                    "词库不存在：{}\n\
                     装一份（交互式选择分类词包并下载）：\n\
                     \x20 pliers init\n\
                     也可以单独安装词包：pliers dict\n\
                     或本地构建整库：pliers dict build pinyin\n\
                     （五笔这类码表用的是另一个文件：{}）",
                    path.display(),
                    self.wubi_path().display()
                ),
            }
            .into());
        }
        let dict = Dict::open(&path, user_path)?;
        let scheme = self.build_scheme(&dict)?;
        Ok((dict, scheme))
    }

    /// 现在这套方案要不要整句候选（换 kind 时把它带过去）
    pub(super) fn sentence(&self) -> bool {
        match &self.scheme {
            SchemeConfig::FullPinyin { sentence, .. }
            | SchemeConfig::DoublePinyin { sentence, .. } => *sentence,
            SchemeConfig::Wubi { .. } | SchemeConfig::Custom { .. } => false,
        }
    }
}

fn build_double_pinyin(
    layout: &str,
    keys: &BTreeMap<String, String>,
    sentence: bool,
    fuzzy: &[String],
    typo_correct: bool,
    label: Option<String>,
    syllables: &[String],
) -> Result<Box<dyn Scheme>> {
    let base = if layout == "none" {
        Layout::empty()
    } else {
        Layout::preset(layout).ok_or_else(|| {
            format!("不认识的双拼键位 {layout:?}（可选 natural / flypy / mspy / none）")
        })?
    };
    let layout = base.with_keys(keys)?;
    let missing = layout.missing_finals(syllables);
    if !missing.is_empty() {
        let shown: Vec<&str> = missing.iter().take(12).map(String::as_str).collect();
        let more = if missing.len() > shown.len() {
            format!(" 等 {} 个", missing.len())
        } else {
            String::new()
        };
        return Err(format!(
            "这套双拼键位缺韵母：{}{more}（把它们补进 [scheme.keys] 或方案文件的 [keys]，比如 `{} = \"x\"`）",
            shown.join(" "),
            shown.first().copied().unwrap_or("ao")
        )
        .into());
    }
    let rules = FuzzyRules::parse(fuzzy)?;
    let mut dp = DoublePinyin::new(layout, syllables, sentence)
        .with_fuzzy(rules)
        .with_typo_correct(typo_correct);
    if let Some(label) = label {
        dp = dp.with_label(label);
    }
    Ok(Box::new(dp))
}

/// 从自定义方案文件构造对应的 `Scheme` 实现
fn build_custom_scheme(
    file: &CustomSchemeFile,
    path: &Path,
    fallback_name: &str,
    syllables: &[String],
) -> Result<Box<dyn Scheme>> {
    let label = file.effective_label(fallback_name);
    match file.kind.trim().to_ascii_lowercase().as_str() {
        "table" | "wubi" => {
            let table_name = file
                .table_scheme
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| file.effective_name(fallback_name));
            let mut memory_entries: Vec<(String, String, i64)> = Vec::new();
            // 1. 方案文件里直接内联的 [entries]
            for (code, words) in &file.entries {
                for (rank, word) in words.iter().enumerate() {
                    let weight = (2_000_000i64 - rank as i64 * 1000).max(1);
                    memory_entries.push((code.clone(), word.clone(), weight));
                }
            }
            // 2. 若 dict 指向纯文本码表（非 .db），直接读进内存
            if let Some(dict_path) = file.resolve_dict_path(path)
                && !custom_scheme::is_sqlite_path(&dict_path)
            {
                memory_entries.extend(custom_scheme::load_text_table(&dict_path)?);
            }
            Ok(Box::new(CodeTable::with_options(
                &table_name,
                TableOptions {
                    label: Some(label),
                    alphabet: file.alphabet.clone(),
                    prefix_match: file.prefix_match,
                    max_code_len: file.max_code_len,
                    auto_commit: file.auto_commit,
                    allow_english: file.allow_english,
                    memory_entries,
                },
            )))
        }
        "double-pinyin" => {
            let layout = file.layout.as_deref().unwrap_or("natural");
            build_double_pinyin(
                layout,
                &file.keys,
                file.sentence,
                &file.fuzzy,
                file.typo_correct,
                Some(label),
                syllables,
            )
        }
        "full-pinyin" => {
            let rules = FuzzyRules::parse(&file.fuzzy)?;
            Ok(Box::new(
                FullPinyin::new(syllables, file.sentence)
                    .with_fuzzy(rules)
                    .with_typo_correct(file.typo_correct)
                    .with_label(label),
            ))
        }
        other => Err(format!(
            "自定义方案 {} 的 kind = {other:?} 不受支持（可选：table | double-pinyin | full-pinyin）",
            path.display()
        )
        .into()),
    }
}
