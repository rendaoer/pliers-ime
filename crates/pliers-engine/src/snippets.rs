//! 自定义短语与动态模板（Snippets）。
//!
//! 支持两种配置来源（可同时使用，内联项优先）：
//! 1. 独立文件 `~/.config/pliers/snippets.toml`（或在 `[engine] snippets = "..."` 指定路径），
//!    文件修改后输入法自动热重载；
//! 2. `config.toml` 内的 `[snippets]` 段。
//!
//! 每条短语既可写单个字符串，也可写字符串数组（同一触发词对应多个候选）：
//! ```toml
//! mail = "alice@example.com"
//! addr = ["北京市海淀区", "上海市浦东新区"]
//! todo = "TODO({date}): "
//! shrug = "¯\\_(ツ)_/¯"
//! "邮箱" = "alice@example.com"
//! ```
//!
//! 支持动态模板占位符：`{date}`、`{time}`、`{datetime}`、`{iso}`、`{timestamp}`、`{uuid}`。

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;

use crate::dict::LocalDateTime;

/// TOML 中的短语值：支持单个字符串或字符串数组
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum SnippetValue {
    One(String),
    Many(Vec<String>),
}

impl SnippetValue {
    pub fn into_vec(self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s],
            Self::Many(list) => list,
        }
    }

    pub fn as_list(&self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s.clone()],
            Self::Many(list) => list.clone(),
        }
    }
}

/// 已加载到内存的自定义短语表（键按 ASCII 小写归一化，中文键保持原样）
#[derive(Debug, Clone, Default)]
pub struct Snippets {
    entries: BTreeMap<String, Vec<String>>,
}

impl Snippets {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 从独立 TOML 文件与配置内联表加载短语；独立文件不存在时静默跳过。
    /// 内联表排在文件条目之前（同键合并去重）。
    pub fn load(file_path: Option<&Path>, inline: &BTreeMap<String, SnippetValue>) -> Self {
        let mut entries: BTreeMap<String, Vec<String>> = BTreeMap::new();

        // 先放内联表（更高优先级）
        for (k, v) in inline {
            insert_values(&mut entries, k, v.as_list());
        }

        // 再读独立 snippets.toml（若存在）
        if let Some(path) = file_path
            && path.exists()
        {
            match std::fs::read_to_string(path) {
                Ok(text) => match toml::from_str::<BTreeMap<String, SnippetValue>>(&text) {
                    Ok(map) => {
                        for (k, v) in map {
                            insert_values(&mut entries, &k, v.into_vec());
                        }
                    }
                    Err(e) => {
                        eprintln!("pliers: 短语文件 {} 格式有误，已忽略：{e}", path.display());
                    }
                },
                Err(e) => {
                    eprintln!("pliers: 读取短语文件 {} 失败：{e}", path.display());
                }
            }
        }

        Self { entries }
    }

    /// 直接从映射构造（单元测试用）
    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, Vec<V>)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut entries = BTreeMap::new();
        for (k, vals) in pairs {
            insert_values(
                &mut entries,
                &k.into(),
                vals.into_iter().map(Into::into).collect(),
            );
        }
        Self { entries }
    }

    /// 查找命中当前输入串（不区分大小写）或当前首位候选词（如中文词「邮箱」）的短语，
    /// 并展开其中的动态模板占位符。
    pub fn lookup(
        &self,
        raw_buffer: &str,
        top_candidate: Option<&str>,
        dt: Option<LocalDateTime>,
    ) -> Vec<String> {
        if self.entries.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let lower_buf = raw_buffer.to_ascii_lowercase();
        if let Some(vals) = self.entries.get(&lower_buf) {
            for raw in vals {
                let expanded = expand_template(raw, dt);
                if !expanded.is_empty() && !out.contains(&expanded) {
                    out.push(expanded);
                }
            }
        }
        if let Some(top) = top_candidate {
            let key = top.to_ascii_lowercase();
            if key != lower_buf
                && let Some(vals) = self.entries.get(&key)
            {
                for raw in vals {
                    let expanded = expand_template(raw, dt);
                    if !expanded.is_empty() && !out.contains(&expanded) {
                        out.push(expanded);
                    }
                }
            }
        }
        out
    }
}

fn insert_values(map: &mut BTreeMap<String, Vec<String>>, key: &str, values: Vec<String>) {
    let norm = key.trim().to_ascii_lowercase();
    if norm.is_empty() {
        return;
    }
    let slot = map.entry(norm).or_default();
    for val in values {
        if !val.is_empty() && !slot.contains(&val) {
            slot.push(val);
        }
    }
}

/// 展开短语里的动态模板占位符：`{date}` / `{time}` / `{datetime}` / `{iso}` / `{timestamp}` / `{uuid}`
pub fn expand_template(template: &str, dt: Option<LocalDateTime>) -> String {
    if !template.contains('{') {
        return template.to_string();
    }
    let mut s = template.to_string();
    if let Some(dt) = dt {
        if s.contains("{date}") {
            let v = format!("{:04}-{:02}-{:02}", dt.year, dt.month, dt.day);
            s = s.replace("{date}", &v);
        }
        if s.contains("{time}") {
            let v = format!("{:02}:{:02}:{:02}", dt.hour, dt.minute, dt.second);
            s = s.replace("{time}", &v);
        }
        if s.contains("{datetime}") {
            let v = format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
            );
            s = s.replace("{datetime}", &v);
        }
        if s.contains("{iso}") {
            s = s.replace("{iso}", &dt.iso8601());
        }
        if s.contains("{timestamp}") {
            s = s.replace("{timestamp}", &dt.unix_secs.to_string());
        }
    }
    while let Some(pos) = s.find("{uuid}") {
        let id = generate_uuid_v4();
        s.replace_range(pos..pos + "{uuid}".len(), &id);
    }
    s
}

/// 生成标准 RFC 4122 UUID v4（纯标准库实现：优先读 `/dev/urandom`，不可用时退回时间与计数器混合熵）
pub fn generate_uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes))
        .is_ok();
    if !filled {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id() as u64;
        let a = splitmix64(nanos ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let b = splitmix64(a ^ pid.wrapping_mul(0xbf58_476d_1ce4_e5b9));
        bytes[..8].copy_from_slice(&a.to_le_bytes());
        bytes[8..].copy_from_slice(&b.to_le_bytes());
    }
    // RFC 4122 version 4 & variant 10xx
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_dt() -> LocalDateTime {
        LocalDateTime {
            year: 2026,
            month: 12,
            day: 26,
            hour: 17,
            minute: 30,
            second: 45,
            weekday: 6,
            unix_secs: 1_798_277_445,
            tz_offset_mins: 480,
        }
    }

    #[test]
    fn 展开动态模板与生成标准uuid() {
        let dt = sample_dt();
        assert_eq!(
            expand_template("TODO({date}): ", Some(dt)),
            "TODO(2026-12-26): "
        );
        assert_eq!(
            expand_template("{iso}", Some(dt)),
            "2026-12-26T17:30:45+08:00"
        );
        assert_eq!(
            expand_template("{datetime} ({timestamp})", Some(dt)),
            "2026-12-26 17:30:45 (1798277445)"
        );

        let u1 = generate_uuid_v4();
        let u2 = generate_uuid_v4();
        assert_eq!(u1.len(), 36, "{u1}");
        assert_eq!(&u1[14..15], "4", "UUID 版本位必须为 4：{u1}");
        assert!(
            matches!(&u1[19..20], "8" | "9" | "a" | "b"),
            "UUID 变体位必须为 8/9/a/b：{u1}"
        );
        assert_ne!(u1, u2);
    }

    #[test]
    fn 从文件与内联表合并加载短语() {
        let dir = std::env::temp_dir().join(format!("pliers-snip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("snippets.toml");
        std::fs::write(
            &file,
            r#"
mail = "file@example.com"
addr = ["北京", "上海"]
"邮箱" = "zh@example.com"
"#,
        )
        .unwrap();

        let mut inline = BTreeMap::new();
        inline.insert(
            "mail".to_string(),
            SnippetValue::One("inline@example.com".into()),
        );
        let snips = Snippets::load(Some(&file), &inline);

        assert_eq!(
            snips.lookup("MAIL", None, None),
            vec!["inline@example.com", "file@example.com"]
        );
        assert_eq!(snips.lookup("addr", None, None), vec!["北京", "上海"]);
        assert_eq!(
            snips.lookup("youxiang", Some("邮箱"), None),
            vec!["zh@example.com"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
