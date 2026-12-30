//! 自定义输入法方案：支持独立方案文件（`~/.config/pliers/schemes/<name>.toml`）。
//!
//! 支持三种自定义类型：
//! * `table`         —— 自定义码表输入法（五笔/郑码/仓颉/注音/颜文字/LaTeX/快捷短语），
//!   支持 SQLite `.db`、纯文本 `.txt`/`.tsv` 或直接在 `.toml` 中内联 `[entries]`
//! * `double-pinyin` —— 自定义双拼方案（可基于内置预设微调，或 `layout = "none"` 从零定义）
//! * `full-pinyin`   —— 自定义全拼方案（支持自定义词库、整句开关与 `fuzzy` 模糊音规则）

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::expand;

/// 独立自定义输入方案文件（`~/.config/pliers/schemes/<name>.toml`）
#[derive(Debug, Clone, Deserialize)]
pub struct CustomSchemeFile {
    /// 方案名（英文标识，默认取文件名）
    pub name: Option<String>,
    /// 展示名（状态栏、托盘菜单与 CLI 中显示）
    pub label: Option<String>,
    /// 简短说明
    pub description: Option<String>,
    /// 方案引擎类型：`table` | `double-pinyin` | `full-pinyin`
    #[serde(default = "default_kind")]
    pub kind: String,

    // ---- table（码表方案）字段 ----
    /// 允许输入进组词缓冲的字符集合（默认 a-z）
    pub alphabet: Option<String>,
    /// 码表库里的 `word.scheme` 字段名（默认与方案名相同）
    pub table_scheme: Option<String>,
    /// 词库文件路径：可指向 SQLite `.db`，也可直接指向纯文本码表 `.txt`/`.tsv`
    pub dict: Option<String>,
    /// 是否启用前缀补全（默认 true）
    #[serde(default = "default_true")]
    pub prefix_match: bool,
    /// 最大码长（可选，例如五笔 4）
    pub max_code_len: Option<usize>,
    /// 达到最大码长且唯一候选时自动上屏（默认 false）
    #[serde(default)]
    pub auto_commit: bool,
    /// 是否允许穿插英文候选（码表默认 false）
    #[serde(default)]
    pub allow_english: bool,
    /// 直接内联在方案文件里的词条（`码 = ["词1", "词2"]`），免去外部词库文件
    #[serde(default)]
    pub entries: BTreeMap<String, Vec<String>>,

    // ---- double-pinyin 字段 ----
    /// 基准双拼键位：`natural` | `flypy` | `mspy` | `none`
    pub layout: Option<String>,
    /// 双拼自定义键位覆盖
    #[serde(default)]
    pub keys: BTreeMap<String, String>,

    // ---- full-pinyin / double-pinyin 共用 ----
    /// 是否开启整句候选（默认 true）
    #[serde(default = "default_true")]
    pub sentence: bool,
    /// 模糊音规则列表（如 `["zh=z", "ch=c", "sh=s", "in=ing", "en=eng", "an=ang", "l=n"]`）
    #[serde(default)]
    pub fuzzy: Vec<String>,
    /// 是否开启拼写纠错（默认 true）
    #[serde(default = "default_true")]
    pub typo_correct: bool,
}

fn default_kind() -> String {
    "table".to_string()
}

fn default_true() -> bool {
    true
}

impl CustomSchemeFile {
    pub fn effective_name(&self, fallback: &str) -> String {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
            .to_string()
    }

    pub fn effective_label(&self, fallback: &str) -> String {
        self.label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.effective_name(fallback))
    }

    /// 如果 `dict` 是相对路径，则相对方案文件所在目录解析；`~` 正常展开
    pub fn resolve_dict_path(&self, scheme_file: &Path) -> Option<PathBuf> {
        let raw = self.dict.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        let expanded = expand(raw);
        if expanded.is_absolute() {
            Some(expanded)
        } else {
            Some(
                scheme_file
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(expanded),
            )
        }
    }

    /// 该方案是否自带纯内存词条（内联 `entries` 或指向非 `.db` 纯文本码表），
    /// 满足时不需要预先安装任何 `.db` 词库即可运行
    pub fn is_standalone_table(&self, scheme_file: &Path) -> bool {
        if self.kind != "table" && self.kind != "wubi" {
            return false;
        }
        match self.resolve_dict_path(scheme_file) {
            Some(path) => !is_sqlite_path(&path),
            None => !self.entries.is_empty(),
        }
    }
}

/// 路径看起来像 SQLite 数据库文件吗
pub fn is_sqlite_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("db") || ext.eq_ignore_ascii_case("sqlite"))
}

/// 自定义输入方案目录：`~/.config/pliers/schemes`
pub fn schemes_dir() -> PathBuf {
    crate::config::config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("schemes")
}

/// 按名字或路径解析方案文件路径
pub fn scheme_file_path(name: &str) -> PathBuf {
    let trimmed = name.trim();
    if trimmed.contains('/') || trimmed.ends_with(".toml") || trimmed.starts_with("~/") {
        expand(trimmed)
    } else {
        schemes_dir().join(format!("{trimmed}.toml"))
    }
}

/// 读取并解析一份自定义方案文件
pub fn load(name_or_path: &str) -> Result<(CustomSchemeFile, PathBuf), String> {
    let path = scheme_file_path(name_or_path);
    if !path.is_file() {
        return Err(format!(
            "找不到自定义输入方案 {name_or_path:?}（期望文件：{}）\n\
             可用 `pliers scheme create {name_or_path}` 创建模板，或 `pliers scheme list` 查看已有方案",
            path.display()
        ));
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("读不了方案文件 {}：{e}", path.display()))?;
    let parsed: CustomSchemeFile =
        toml::from_str(&text).map_err(|e| format!("方案文件 {} 语法有误：{e}", path.display()))?;
    Ok((parsed, path))
}

/// 解析纯文本码表文件（每行 `词<TAB>码[<TAB>权重]` 或 `码<TAB>词`，自动识别并支持 `#` 注释与 YAML 头）
pub fn load_text_table(path: &Path) -> Result<Vec<(String, String, i64)>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("读不了码表文件 {}：{e}", path.display()))?;
    Ok(parse_text_table(&text))
}

pub fn parse_text_table(text: &str) -> Vec<(String, String, i64)> {
    let mut rows = Vec::new();
    let mut in_header = false;
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line == "---" {
            in_header = true;
            continue;
        }
        if line == "..." {
            in_header = false;
            continue;
        }
        if in_header || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split('\t');
        let (Some(col1), Some(col2)) = (parts.next(), parts.next()) else {
            continue;
        };
        let col1 = col1.trim();
        let col2 = col2.trim();
        if col1.is_empty() || col2.is_empty() {
            continue;
        }
        let weight = parts
            .next()
            .and_then(|w| w.trim().parse::<i64>().ok())
            // 无权重时按文件先后顺序递减，排在前面的优先
            .unwrap_or_else(|| (1_000_000i64 - idx as i64).max(1));
        // 标准 Rime/pliers 码表格式为 `词<TAB>码[<TAB>权重]`
        rows.push((col2.to_string(), col1.to_string(), weight));
    }
    rows
}

/// 方案列表条目（给 `pliers scheme list` 用）
#[derive(Debug, Clone)]
pub struct CustomSchemeInfo {
    pub name: String,
    pub label: String,
    pub kind: String,
    pub description: String,
    pub path: PathBuf,
}

/// 扫描 `~/.config/pliers/schemes/*.toml`
pub fn list_custom_schemes() -> Vec<CustomSchemeInfo> {
    let dir = schemes_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let fallback = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if fallback.is_empty() {
            continue;
        }
        match std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| toml::from_str::<CustomSchemeFile>(&t).ok())
        {
            Some(file) => out.push(CustomSchemeInfo {
                name: fallback.clone(),
                label: file.effective_label(&fallback),
                kind: file.kind.clone(),
                description: file
                    .description
                    .unwrap_or_else(|| format!("自定义 {} 方案", file.kind)),
                path,
            }),
            None => out.push(CustomSchemeInfo {
                name: fallback.clone(),
                label: fallback,
                kind: "invalid".into(),
                description: "解析失败（请检查 TOML 语法）".into(),
                path,
            }),
        }
    }
    out
}

/// 生成自定义输入方案模板（`pliers scheme create` 用）
pub fn scheme_template(name: &str, kind: &str) -> Result<String, String> {
    match kind {
        "table" => Ok(format!(
            r#"# pliers 自定义码表输入方案：{name}
# 启用方式：pliers scheme use {name}
# 测试方式：pliers lookup alpha -s {name}

name = "{name}"
label = "{name}"
description = "自定义码表 / 符号 / 短语输入法"
kind = "table"

# 允许参与组词编码的字符集（默认 a-z，可按需加入分号、标点或数字）
alphabet = "abcdefghijklmnopqrstuvwxyz"
# 是否启用前缀匹配（输入前缀即可提示候选）
prefix_match = true
# 可选：最大码长 + 满码唯一候选自动上屏（适合五笔/四码定长码表）
# max_code_len = 4
# auto_commit = true

# 可选：指定外部词库（支持 .db SQLite 词库，或直接指向纯文本 `词<TAB>码[<TAB>权重]` 文件）
# dict = "~/.local/share/pliers/wubi.db"
# table_scheme = "{name}"

# 也可以直接在下方内联词条（无需任何外部数据库即可开箱即用）：
[entries]
alpha = ["α"]
beta = ["β"]
gamma = ["γ"]
arrow = ["→", "←", "↔", "⇒"]
shrug = ["¯\\_(ツ)_/¯"]
"#
        )),
        "double-pinyin" => Ok(format!(
            r#"# pliers 自定义双拼方案：{name}
# 启用方式：pliers scheme use {name}
# 测试方式：pliers lookup nihc -s {name}

name = "{name}"
label = "{name}（自定义双拼）"
description = "基于预设微调或从零定制的双拼键位"
kind = "double-pinyin"

# 基准预设：natural（自然码）| flypy（小鹤）| mspy（微软）| none（从零定义）
layout = "flypy"
sentence = true

# 在基准之上覆盖声母（zh/ch/sh）或韵母键位：
[keys]
# ao = "c"
# ang = "h"
"#
        )),
        "full-pinyin" => Ok(format!(
            r#"# pliers 自定义全拼方案（支持模糊音）：{name}
# 启用方式：pliers scheme use {name}
# 测试方式：pliers lookup zongguo -s {name}

name = "{name}"
label = "{name}（自定义全拼）"
description = "带模糊音规则的自定义全拼"
kind = "full-pinyin"

sentence = true
# 模糊音规则（双向互通）：
# 支持声母：zh=z, ch=c, sh=s, l=n, f=h, r=l
# 支持韵母：an=ang, en=eng, in=ing, ian=iang, uan=uang
fuzzy = ["zh=z", "ch=c", "sh=s", "in=ing", "en=eng"]
"#
        )),
        other => Err(format!(
            "不认识的方案类型 {other:?}（可选：table | double-pinyin | full-pinyin）"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 三种自定义方案模板均可合法解析() {
        for kind in ["table", "double-pinyin", "full-pinyin"] {
            let text = scheme_template("demo", kind).unwrap();
            let parsed: CustomSchemeFile =
                toml::from_str(&text).unwrap_or_else(|e| panic!("{kind} 模板解析失败：{e}"));
            assert_eq!(parsed.kind, kind);
        }
    }

    #[test]
    fn 解析纯文本码表支持注释与yaml头() {
        let sample = "\
---
name: mytable
...
# 注释
你好\tnh\t500
世界\tsj
";
        let rows = parse_text_table(sample);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], ("nh".to_string(), "你好".to_string(), 500));
        assert_eq!(rows[1].0, "sj");
        assert_eq!(rows[1].1, "世界");
    }
}
