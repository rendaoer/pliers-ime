//! 分类词包注册表、本地发现与导入工具。
//!
//! 目录布局（默认 `~/.local/share/pliers/packs/`）：
//!
//! ```text
//! ~/.local/share/pliers/packs/
//! ├── pinyin/
//! │   ├── cn-base.db       # 中文基础词库（8105 + 41448 + base）
//! │   ├── cn-ext.db        # 中文扩展词库（ext）
//! │   ├── cn-tencent.db    # 中文腾讯大词库（tencent）
//! │   ├── cn-others.db     # 中文补充词库（others）
//! │   └── <custom>.db      # 用户 `pliers dict import` 导入的自定义中文词包
//! └── english/
//!     ├── en-os.txt        # 英文·系统/桌面/硬件
//!     ├── en-dev.txt       # 英文·编程/工具链/数据库/运维
//!     ├── en-ai.txt        # 英文·AI/科技平台/常用产品
//!     ├── en-acronyms.txt  # 英文·常用缩写与工程术语
//!     └── <custom>.txt     # 用户导入的自定义英文词包
//! ```

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::dict::{self, Result};
use crate::english;

/// 词包所属语言/类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PackKind {
    /// 中文拼音 SQLite 词包（`packs/pinyin/<id>.db`）
    Pinyin,
    /// 英文分类文本词包（`packs/english/<id>.txt`）
    English,
}

impl PackKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pinyin => "pinyin",
            Self::English => "english",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Pinyin => "中文拼音",
            Self::English => "英文词包",
        }
    }

    pub const fn ext(self) -> &'static str {
        match self {
            Self::Pinyin => "db",
            Self::English => "txt",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pinyin" | "cn" | "chinese" | "zh" => Some(Self::Pinyin),
            "english" | "en" => Some(Self::English),
            _ => None,
        }
    }
}

/// 官方分类词包元数据
#[derive(Debug, Clone, Copy)]
pub struct PackSpec {
    /// 唯一包名（如 `cn-base`、`en-os`）
    pub id: &'static str,
    pub kind: PackKind,
    /// 简短中文标题
    pub title: &'static str,
    /// 详细说明
    pub desc: &'static str,
    /// 大致体积提示（供 `pliers init` / `pliers dict list` 展示）
    pub size_hint: &'static str,
    /// `pliers init` 交互向导里是否默认勾选
    pub default_selected: bool,
    /// GitHub Release 资产文件名（位于 `releases/latest/download/<asset>`）
    pub release_asset: &'static str,
    /// 对应的 rime-frost 语料文件名列表（在线构建中文包兜底用）
    pub rime_files: &'static [&'static str],
    /// 内置兜底文本（仅英文分类词包提供，离线零依赖安装）
    pub builtin_text: Option<&'static str>,
}

const BUILTIN_EN_OS: &str = include_str!("../data/packs/english/en-os.txt");
const BUILTIN_EN_DEV: &str = include_str!("../data/packs/english/en-dev.txt");
const BUILTIN_EN_AI: &str = include_str!("../data/packs/english/en-ai.txt");
const BUILTIN_EN_ACRONYMS: &str = include_str!("../data/packs/english/en-acronyms.txt");

/// Release 下载基址
pub const RELEASE_BASE: &str =
    "https://github.com/rendaoer/pliers-ime/releases/latest/download";

/// 官方分类词包注册表（中文 4 包 + 英文 4 包）
pub const CATALOG: &[PackSpec] = &[
    PackSpec {
        id: "cn-base",
        kind: PackKind::Pinyin,
        title: "中文基础词库",
        desc: "常用单字（8105/41448）+ 基础词汇，轻量核心必装",
        size_hint: "约 3 MB",
        default_selected: true,
        release_asset: "pinyin-base.db.zst",
        rime_files: &["8105", "41448", "base"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-ext",
        kind: PackKind::Pinyin,
        title: "中文扩展词库",
        desc: "成语、网络热词、常见专业词汇",
        size_hint: "约 4 MB",
        default_selected: true,
        release_asset: "pinyin-ext.db.zst",
        rime_files: &["ext"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-tencent",
        kind: PackKind::Pinyin,
        title: "中文腾讯大词库",
        desc: "海量现代词条、长词、人名地名（体积较大）",
        size_hint: "约 20 MB",
        default_selected: false,
        release_asset: "pinyin-tencent.db.zst",
        rime_files: &["tencent"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-others",
        kind: PackKind::Pinyin,
        title: "中文补充词库",
        desc: "生僻多音、古文与补充杂项词条",
        size_hint: "约 1 MB",
        default_selected: false,
        release_asset: "pinyin-others.db.zst",
        rime_files: &["others"],
        builtin_text: None,
    },
    PackSpec {
        id: "en-os",
        kind: PackKind::English,
        title: "英文·系统与硬件",
        desc: "Linux、iOS、macOS、NixOS、Wayland、iPhone、NVIDIA 等",
        size_hint: "约 1 KB",
        default_selected: true,
        release_asset: "en-os.txt",
        rime_files: &[],
        builtin_text: Some(BUILTIN_EN_OS),
    },
    PackSpec {
        id: "en-dev",
        kind: PackKind::English,
        title: "英文·编程与运维",
        desc: "TypeScript、Python、Rust、Docker、Kubernetes、SQLite 等",
        size_hint: "约 5 KB",
        default_selected: true,
        release_asset: "en-dev.txt",
        rime_files: &[],
        builtin_text: Some(BUILTIN_EN_DEV),
    },
    PackSpec {
        id: "en-ai",
        kind: PackKind::English,
        title: "英文·AI 与科技平台",
        desc: "OpenAI、ChatGPT、Claude、Gemini、GitHub、Cloudflare 等",
        size_hint: "约 1 KB",
        default_selected: true,
        release_asset: "en-ai.txt",
        rime_files: &[],
        builtin_text: Some(BUILTIN_EN_AI),
    },
    PackSpec {
        id: "en-acronyms",
        kind: PackKind::English,
        title: "英文·常用缩写",
        desc: "AI、LLM、RAG、MCP、API、SDK、CLI、VPN、SSH、OAuth 等",
        size_hint: "约 1 KB",
        default_selected: true,
        release_asset: "en-acronyms.txt",
        rime_files: &[],
        builtin_text: Some(BUILTIN_EN_ACRONYMS),
    },
];

/// 按包名查找官方词包元数据
pub fn find_spec(id: &str) -> Option<&'static PackSpec> {
    CATALOG.iter().find(|spec| spec.id == id)
}

/// 某官方词包的 Release 下载 URL
pub fn release_url(spec: &PackSpec) -> String {
    format!("{RELEASE_BASE}/{}", spec.release_asset)
}

/// 校验包名是否合法（小写字母、数字、`-`、`_`，防路径穿越）
pub fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        || !id
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return Err(format!(
            "词包名 {id:?} 不合法（仅支持小写字母/数字开头，包含 a-z、0-9、-、_）"
        )
        .into());
    }
    Ok(())
}

/// 某类词包在本地目录中的子目录：`packs_dir/{pinyin|english}`
pub fn kind_dir(packs_dir: &Path, kind: PackKind) -> PathBuf {
    packs_dir.join(kind.as_str())
}

/// 某个词包的本地文件路径：`packs_dir/{pinyin|english}/{id}.{db|txt}`
pub fn pack_path(packs_dir: &Path, kind: PackKind, id: &str) -> PathBuf {
    kind_dir(packs_dir, kind).join(format!("{id}.{}", kind.ext()))
}

/// 扫描本地 `packs_dir/{kind}/` 下所有已安装的词包 `(id, path)`（官方按注册表顺序在前，自定义按字典序在后）
pub fn installed_packs(packs_dir: &Path, kind: PackKind) -> Vec<(String, PathBuf)> {
    let dir = kind_dir(packs_dir, kind);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let want_ext = kind.ext();
    let mut found: BTreeMap<String, PathBuf> = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some(want_ext) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if validate_id(stem).is_ok() {
            found.insert(stem.to_string(), path);
        }
    }
    let mut ordered = Vec::with_capacity(found.len());
    for spec in CATALOG.iter().filter(|s| s.kind == kind) {
        if let Some(path) = found.remove(spec.id) {
            ordered.push((spec.id.to_string(), path));
        }
    }
    for (id, path) in found {
        ordered.push((id, path));
    }
    ordered
}

/// 按配置解析实际生效的词包路径列表：
/// * `configured` 非空时，严格按配置顺序取存在的本地词包；
/// * `configured` 为空时，自动加载 `packs_dir/{kind}/` 下全部已安装的本地词包。
pub fn active_pack_paths(
    packs_dir: &Path,
    kind: PackKind,
    configured: &[String],
) -> Vec<PathBuf> {
    if configured.is_empty() {
        return installed_packs(packs_dir, kind)
            .into_iter()
            .map(|(_, path)| path)
            .collect();
    }
    let mut out = Vec::with_capacity(configured.len());
    let mut seen = HashSet::new();
    for id in configured {
        let id = id.trim();
        if id.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }
        let path = pack_path(packs_dir, kind, id);
        if path.is_file() {
            out.push(path);
        }
    }
    out
}

/// 统计某个本地词包文件的词条数（英文按合法词数、中文按 SQLite `word` 表行数）
pub fn count_entries(kind: PackKind, path: &Path) -> usize {
    match kind {
        PackKind::English => std::fs::read_to_string(path)
            .map(|text| english::parse_list(&text).len())
            .unwrap_or(0),
        PackKind::Pinyin => Connection::open(path)
            .and_then(|conn| conn.query_row("SELECT count(*) FROM word", (), |r| r.get::<_, i64>(0)))
            .map(|n| n.max(0) as usize)
            .unwrap_or(0),
    }
}

/// 将内置英文分类词包写入本地目录（离线兜底安装）
pub fn install_builtin_english_pack(packs_dir: &Path, spec: &PackSpec) -> Result<PathBuf> {
    let text = spec
        .builtin_text
        .ok_or_else(|| format!("词包 {} 没有内置离线兜底数据", spec.id))?;
    let dest = pack_path(packs_dir, PackKind::English, spec.id);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&dest, text)?;
    Ok(dest)
}

/// 导入本地自定义英文词包（纯文本，保留规范大小写、去重、过滤非法项）
pub fn import_english_pack(packs_dir: &Path, id: &str, source: &Path) -> Result<(PathBuf, usize)> {
    validate_id(id)?;
    let raw = std::fs::read_to_string(source)
        .map_err(|e| format!("读不了英文词表 {}：{e}", source.display()))?;
    let words = english::parse_list(&raw);
    if words.is_empty() {
        return Err(format!("{} 里没有找到合法英文词条（每行一个 ≥2 字母的 ASCII 词）", source.display()).into());
    }
    let dest = pack_path(packs_dir, PackKind::English, id);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = format!(
        "# 导入自 {}\n{}\n",
        source.display(),
        words.join("\n")
    );
    std::fs::write(&dest, body)?;
    Ok((dest, words.len()))
}

/// 导入本地自定义中文拼音词包（支持 Rime `.dict.yaml` 或 `词<TAB>拼音[<TAB>权重]` 纯文本），
/// 直接编译为标准自包含 SQLite 词包文件 `packs/pinyin/<id>.db`。
pub fn import_pinyin_pack(packs_dir: &Path, id: &str, sources: &[PathBuf]) -> Result<(PathBuf, usize)> {
    validate_id(id)?;
    let mut entries: Vec<(String, String, i64)> = Vec::new();
    let mut syllables: HashSet<String> = crate::pinyin::SYLLABLES
        .split_whitespace()
        .map(str::to_string)
        .collect();

    for source in sources {
        let raw = std::fs::read_to_string(source)
            .map_err(|e| format!("读不了词表 {}：{e}", source.display()))?;
        let is_yaml = source
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"));
        let mut in_body = !is_yaml;
        for line in raw.lines() {
            let trimmed = line.trim();
            if !in_body {
                if trimmed == "..." {
                    in_body = true;
                }
                continue;
            }
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut parts = trimmed.split('\t');
            let Some(text) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(code_raw) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let code_tokens: Vec<String> = code_raw
                .split_whitespace()
                .map(|s| s.to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            if code_tokens.is_empty()
                || !code_tokens
                    .iter()
                    .all(|tok| tok.bytes().all(|b| b.is_ascii_lowercase()))
            {
                continue;
            }
            for tok in &code_tokens {
                syllables.insert(tok.clone());
            }
            let code = code_tokens.join(" ");
            let weight = parts
                .next()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(1000)
                .clamp(1, 80_000_000);
            entries.push((code, text.to_string(), weight));
        }
    }

    if entries.is_empty() {
        return Err("没有解析到任何合法拼音词条（格式应为 `词<TAB>拼音[<TAB>权重]` 或 Rime `.dict.yaml`）".into());
    }

    let dest = pack_path(packs_dir, PackKind::Pinyin, id);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    for extra in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{extra}", dest.display()));
    }

    let conn = Connection::open(&dest)?;
    dict::create_schema(&conn)?;
    conn.execute("BEGIN", ())?;
    {
        let mut stmt = conn.prepare(
            "INSERT INTO word (scheme, code, text, weight) VALUES ('pinyin', ?1, ?2, ?3)
             ON CONFLICT(scheme, code, text) DO UPDATE SET weight = MAX(weight, excluded.weight)",
        )?;
        for (code, text, weight) in &entries {
            stmt.execute(rusqlite::params![code, text, weight])?;
        }
    }
    {
        let mut stmt = conn.prepare("INSERT OR IGNORE INTO syllable (syl) VALUES (?1)")?;
        for syl in &syllables {
            stmt.execute(rusqlite::params![syl])?;
        }
    }
    conn.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('pack', ?1)",
        rusqlite::params![id],
    )?;
    conn.execute("COMMIT", ())?;
    {
        let mut stmt = conn.prepare("PRAGMA wal_checkpoint(TRUNCATE)")?;
        let mut rows = stmt.query(())?;
        while rows.next()?.is_some() {}
    }
    let count: i64 = conn.query_row("SELECT count(*) FROM word", (), |r| r.get(0))?;
    Ok((dest, count.max(0) as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_packs(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pliers-packs-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 官方词包注册表完整且英文包内置兜底非空() {
        assert!(find_spec("cn-base").is_some());
        assert!(find_spec("cn-ext").is_some());
        assert!(find_spec("cn-tencent").is_some());
        assert!(find_spec("en-os").is_some());
        assert!(find_spec("en-dev").is_some());
        assert!(find_spec("en-ai").is_some());
        assert!(find_spec("en-acronyms").is_some());
        for spec in CATALOG.iter().filter(|s| s.kind == PackKind::English) {
            let text = spec.builtin_text.expect("英文官方词包应自带内置兜底");
            assert!(!english::parse_list(text).is_empty(), "{} 不该为空", spec.id);
        }
    }

    #[test]
    fn 导入自定义中文与英文词包并按配置过滤() {
        let dir = temp_packs("import");
        let en_src = dir.join("my_en.txt");
        std::fs::write(&en_src, "# custom\nMyTool\nSuperApp\n").unwrap();
        let (en_dest, en_cnt) = import_english_pack(&dir, "my-en", &en_src).unwrap();
        assert_eq!(en_cnt, 2);
        assert!(en_dest.is_file());

        let cn_src = dir.join("my_cn.dict.yaml");
        std::fs::write(
            &cn_src,
            "---\nname: test\n...\n钳子输入法\tqian zi shu ru fa\t5000\n测试词\tce shi ci\t2000\n",
        )
        .unwrap();
        let (cn_dest, cn_cnt) = import_pinyin_pack(&dir, "my-cn", &[cn_src]).unwrap();
        assert_eq!(cn_cnt, 2);
        assert!(cn_dest.is_file());
        assert_eq!(count_entries(PackKind::Pinyin, &cn_dest), 2);
        assert_eq!(count_entries(PackKind::English, &en_dest), 2);

        let all_en = active_pack_paths(&dir, PackKind::English, &[]);
        assert_eq!(all_en, std::slice::from_ref(&en_dest));
        let filtered = active_pack_paths(&dir, PackKind::English, &["nonexistent".into()]);
        assert!(filtered.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 非法包名会被拒绝() {
        assert!(validate_id("en-os").is_ok());
        assert!(validate_id("my_pack_1").is_ok());
        assert!(validate_id("../evil").is_err());
        assert!(validate_id("BadCase").is_err());
        assert!(validate_id("").is_err());
    }
}
