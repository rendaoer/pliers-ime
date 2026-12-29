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

/// 官方词包的上游构建来源（当 Release 预构建包尚未发布或不可达时用于本地自动构建兜底）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackSource {
    /// 白霜拼音 rime-frost（GPL-3.0，`cn_dicts/<file>.dict.yaml`）
    RimeFrost,
    /// 雾凇拼音 iDvel/rime-ice（GPL-3.0，`cn_dicts/<file>.dict.yaml`）
    RimeIce,
    /// 万象拼音 amzxyz/rime_wanxiang（CC-BY-4.0，`dicts/<file>.dict.yaml`，带声调/辅助码）
    RimeWanxiang,
    /// 中文维基百科 felixonmars/fcitx5-pinyin-zhwiki Release（CC-BY-SA，`zhwiki-*.dict.yaml`）
    ZhwikiRelease,
    /// 内置中文扩展词包（如 `cn-emoji` 常用 Emoji 表情，MIT OR Apache-2.0，离线零依赖编译）
    PinyinBuiltin,
    /// 内置英文分类词包（MIT OR Apache-2.0）
    EnglishBuiltin,
}

/// 官方分类词包元数据
#[derive(Debug, Clone, Copy)]
pub struct PackSpec {
    /// 唯一包名（如 `cn-base`、`cn-wanxiang`、`cn-ice`、`cn-zhwiki`、`en-os`）
    pub id: &'static str,
    pub kind: PackKind,
    /// 简短中文标题
    pub title: &'static str,
    /// 详细说明（含来源与许可）
    pub desc: &'static str,
    /// 大致体积提示（供 `pliers init` / `pliers dict list` 展示）
    pub size_hint: &'static str,
    /// `pliers init` 交互向导里是否默认勾选
    pub default_selected: bool,
    /// 是否为自带完整单字表的独立中文主词库（如 `cn-base`、`cn-wanxiang`、`cn-ice`）；
    /// 启用任意一个独立主词库时将替代 `pinyin.db`，仅启用扩展词包（如 `cn-zhwiki`）时会叠加在 `pinyin.db` 之上。
    pub is_base: bool,
    /// GitHub Release 资产文件名（位于 `releases/download/dict-latest/<asset>`）
    pub release_asset: &'static str,
    /// 上游来源类型
    pub source: PackSource,
    /// 对应的上游语料文件名列表（在线构建中文包兜底用）
    pub rime_files: &'static [&'static str],
    /// 内置兜底文本（仅英文分类词包提供，离线零依赖安装）
    pub builtin_text: Option<&'static str>,
}

const BUILTIN_CN_EMOJI: &str = include_str!("../data/packs/pinyin/cn-emoji.txt");
const BUILTIN_EN_OS: &str = include_str!("../data/packs/english/en-os.txt");
const BUILTIN_EN_DEV: &str = include_str!("../data/packs/english/en-dev.txt");
const BUILTIN_EN_AI: &str = include_str!("../data/packs/english/en-ai.txt");
const BUILTIN_EN_ACRONYMS: &str = include_str!("../data/packs/english/en-acronyms.txt");

/// 词库 Release 下载基址（固定指向 `dict-latest` tag，与 `v*` 软件版本 Release 互不干扰）
pub const RELEASE_BASE: &str =
    "https://github.com/rendaoer/pliers-ime/releases/download/dict-latest";

/// 官方分类词包注册表（中文主词库 3 包 + 中文扩展词包 5 包 + 英文 4 包；主词库排最前）
pub const CATALOG: &[PackSpec] = &[
    PackSpec {
        id: "cn-wanxiang",
        kind: PackKind::Pinyin,
        title: "万象现代词库（rime_wanxiang）",
        desc: "万象拼音新一代现代大词库（单字/基础/多音/地名/名人，默认推荐，CC-BY-4.0）",
        size_hint: "约 45 MB",
        default_selected: true,
        is_base: true,
        release_asset: "pinyin-wanxiang.db.zst",
        source: PackSource::RimeWanxiang,
        rime_files: &["zi", "jichu", "duoyin", "diming", "mingren"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-ice",
        kind: PackKind::Pinyin,
        title: "雾凇纯净词库（rime-ice）",
        desc: "雾凇拼音基础+扩展词库，收词克制、极少生僻脏词（GPL-3.0）",
        size_hint: "约 6 MB",
        default_selected: false,
        is_base: true,
        release_asset: "pinyin-ice.db.zst",
        source: PackSource::RimeIce,
        rime_files: &["8105", "41448", "base", "ext"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-base",
        kind: PackKind::Pinyin,
        title: "中文基础词库（白霜）",
        desc: "白霜 rime-frost 常用单字（8105/41448）+ 基础词，极简轻量可选（GPL-3.0）",
        size_hint: "约 3 MB",
        default_selected: false,
        is_base: true,
        release_asset: "pinyin-base.db.zst",
        source: PackSource::RimeFrost,
        rime_files: &["8105", "41448", "base"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-ext",
        kind: PackKind::Pinyin,
        title: "中文扩展词库（白霜）",
        desc: "白霜 rime-frost 成语、网络热词与常见专业词汇（白霜配套，GPL-3.0）",
        size_hint: "约 4 MB",
        default_selected: false,
        is_base: false,
        release_asset: "pinyin-ext.db.zst",
        source: PackSource::RimeFrost,
        rime_files: &["ext"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-tencent",
        kind: PackKind::Pinyin,
        title: "中文腾讯大词库（白霜）",
        desc: "海量现代词条、长词、人名地名（体积较大，GPL-3.0）",
        size_hint: "约 20 MB",
        default_selected: false,
        is_base: false,
        release_asset: "pinyin-tencent.db.zst",
        source: PackSource::RimeFrost,
        rime_files: &["tencent"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-others",
        kind: PackKind::Pinyin,
        title: "中文补充词库（白霜）",
        desc: "生僻多音、古文与补充杂项词条（GPL-3.0）",
        size_hint: "约 1 MB",
        default_selected: false,
        is_base: false,
        release_asset: "pinyin-others.db.zst",
        source: PackSource::RimeFrost,
        rime_files: &["others"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-zhwiki",
        kind: PackKind::Pinyin,
        title: "中文维基百科词库（zhwiki）",
        desc: "维基百科科技、历史、地理与专有名词扩展（默认推荐，CC-BY-SA）",
        size_hint: "约 12 MB",
        default_selected: true,
        is_base: false,
        release_asset: "pinyin-zhwiki.db.zst",
        source: PackSource::ZhwikiRelease,
        rime_files: &["zhwiki"],
        builtin_text: None,
    },
    PackSpec {
        id: "cn-emoji",
        kind: PackKind::Pinyin,
        title: "中英文表情词包（Emoji）",
        desc: "常用情绪/手势/动物/工作表情（支持全拼/双拼/英文，如 赞/zj/good 出 👍、fire 出 🔥，离线即装，MIT）",
        size_hint: "约 12 KB",
        default_selected: true,
        is_base: false,
        release_asset: "pinyin-emoji.db.zst",
        source: PackSource::PinyinBuiltin,
        rime_files: &[],
        builtin_text: Some(BUILTIN_CN_EMOJI),
    },
    PackSpec {
        id: "en-os",
        kind: PackKind::English,
        title: "英文·系统与硬件",
        desc: "Linux、iOS、macOS、NixOS、Wayland、iPhone、NVIDIA 等",
        size_hint: "约 1 KB",
        default_selected: true,
        is_base: false,
        release_asset: "en-os.txt",
        source: PackSource::EnglishBuiltin,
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
        is_base: false,
        release_asset: "en-dev.txt",
        source: PackSource::EnglishBuiltin,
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
        is_base: false,
        release_asset: "en-ai.txt",
        source: PackSource::EnglishBuiltin,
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
        is_base: false,
        release_asset: "en-acronyms.txt",
        source: PackSource::EnglishBuiltin,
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

/// 显式停用全部本地词包的占位值（写入 `dict.packs = ["none"]` / `english.packs = ["none"]`），
/// 避免与“未配置（空数组 = 自动加载目录内全部已装词包）”语义冲突。
pub const DISABLED_SENTINEL: &str = "none";

/// 按配置解析实际生效的词包路径列表：
/// * `configured` 为空时，自动加载 `packs_dir/{kind}/` 下全部已安装的本地词包；
/// * `configured` 仅含 `"none"` 时，显式停用该类全部词包；
/// * 其余情况严格按配置顺序取存在的本地词包。
pub fn active_pack_paths(packs_dir: &Path, kind: PackKind, configured: &[String]) -> Vec<PathBuf> {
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
        if id.is_empty()
            || id.eq_ignore_ascii_case(DISABLED_SENTINEL)
            || !seen.insert(id.to_string())
        {
            continue;
        }
        let path = pack_path(packs_dir, kind, id);
        if path.is_file() {
            out.push(path);
        }
    }
    out
}

/// 判断已启用的中文词包中是否包含至少一个可独立运行的完整主词库（含基础单字表）。
///
/// * 命中官方 `is_base` 包（`cn-base` / `cn-wanxiang` / `cn-ice`）直接返回 `true`；
/// * 自定义词包检查 `meta.singles >= 3000`（不足则视为增量扩展包，继续保留 `pinyin.db` 兜底）。
pub fn has_standalone_base_pack(packs: &[PathBuf]) -> bool {
    for path in packs {
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && let Some(spec) = find_spec(stem)
        {
            if spec.kind == PackKind::Pinyin && spec.is_base {
                return true;
            }
            continue;
        }
        let singles = Connection::open(path)
            .and_then(|conn| {
                conn.query_row("SELECT value FROM meta WHERE key = 'singles'", (), |r| {
                    r.get::<_, String>(0)
                })
            })
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        if singles >= 3000 {
            return true;
        }
    }
    false
}

/// 统计某个本地词包文件的词条数（英文按合法词数、中文按 SQLite `word` 表行数）
pub fn count_entries(kind: PackKind, path: &Path) -> usize {
    match kind {
        PackKind::English => std::fs::read_to_string(path)
            .map(|text| english::parse_list(&text).len())
            .unwrap_or(0),
        PackKind::Pinyin => Connection::open(path)
            .and_then(|conn| {
                conn.query_row("SELECT count(*) FROM word", (), |r| r.get::<_, i64>(0))
            })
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

/// 将内置中文词包（如 `cn-emoji`）直接离线编译为本地 `packs/pinyin/<id>.db`
pub fn install_builtin_pinyin_pack(packs_dir: &Path, spec: &PackSpec) -> Result<(PathBuf, usize)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let text = spec
        .builtin_text
        .ok_or_else(|| format!("词包 {} 没有内置离线兜底数据", spec.id))?;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!(
        "pliers-builtin-{}-{}-{seq}.txt",
        spec.id,
        std::process::id()
    ));
    std::fs::write(&tmp, text)?;
    let res = import_pinyin_pack(packs_dir, spec.id, std::slice::from_ref(&tmp));
    let _ = std::fs::remove_file(&tmp);
    res
}

/// 导入本地自定义英文词包（纯文本，保留规范大小写、去重、过滤非法项）
pub fn import_english_pack(packs_dir: &Path, id: &str, source: &Path) -> Result<(PathBuf, usize)> {
    validate_id(id)?;
    let raw = std::fs::read_to_string(source)
        .map_err(|e| format!("读不了英文词表 {}：{e}", source.display()))?;
    let words = english::parse_list(&raw);
    if words.is_empty() {
        return Err(format!(
            "{} 里没有找到合法英文词条（每行一个 ≥2 字母的 ASCII 词）",
            source.display()
        )
        .into());
    }
    let dest = pack_path(packs_dir, PackKind::English, id);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = format!("# 导入自 {}\n{}\n", source.display(), words.join("\n"));
    std::fs::write(&dest, body)?;
    Ok((dest, words.len()))
}

/// 归一化一条 Rime 拼音码（空格分隔）：
///
/// * 支持标准 ASCII 拼音（`ni hao`）以及带声调/辅助码的万象拼音（`tiáo lái;xx` → `tiao lai`、`lǚ` → `lv`）；
/// * 拒绝大写英文编码（如 `zhwiki` 里的 `A D N A`）与超过 6 字母的脏音节。
pub fn normalize_pinyin_code(raw: &str) -> Option<String> {
    let mut tokens = Vec::new();
    for part in raw.split_whitespace() {
        let base = part.split(';').next().unwrap_or("");
        if base.is_empty() {
            return None;
        }
        let mut syl = String::with_capacity(base.len());
        for ch in base.chars() {
            let mapped = match ch {
                'a'..='z' => ch,
                'ā' | 'á' | 'ǎ' | 'à' => 'a',
                'ē' | 'é' | 'ě' | 'è' | 'ê' => 'e',
                'ī' | 'í' | 'ǐ' | 'ì' => 'i',
                'ō' | 'ó' | 'ǒ' | 'ò' => 'o',
                'ū' | 'ú' | 'ǔ' | 'ù' => 'u',
                'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' | 'ü' => 'v',
                'ń' | 'ň' | 'ǹ' => 'n',
                'ḿ' => 'm',
                _ => return None,
            };
            syl.push(mapped);
        }
        // j/q/x/y 后的 ü 统一写成 u（如 lǚ 保留 lv，但 qǖ → qu、jüé → jue）
        if matches!(syl.as_bytes().first(), Some(b'j' | b'q' | b'x' | b'y')) && syl.contains('v') {
            syl = syl.replace('v', "u");
        }
        // 万象等词库按《现代汉语词典》把「嗯」标作 ń/ńg（归一为 n/ng），
        // 把「呒/呣」标作 ḿ（归一为 m）；标准全拼与双拼无法直接打出单辅音 n/ng/m，
        // 统一映射为大众实际输入音节 en / heng / mu
        let syl = match syl.as_str() {
            "n" | "ng" => "en".to_string(),
            "hm" | "hng" => "heng".to_string(),
            "m" => "mu".to_string(),
            _ => syl,
        };
        if syl.is_empty() || syl.len() > 6 {
            return None;
        }
        tokens.push(syl);
    }
    (!tokens.is_empty()).then(|| tokens.join(" "))
}

/// 导入本地自定义中文拼音词包（支持标准 Rime `.dict.yaml`、万象带声调 `.dict.yaml`、
/// `词<TAB>拼音[<TAB>权重]` 纯文本，以及 `@en:<英文词>` 英文触发表情条目），
/// 直接编译为标准自包含 SQLite 词包文件 `packs/pinyin/<id>.db`。
pub fn import_pinyin_pack(
    packs_dir: &Path,
    id: &str,
    sources: &[PathBuf],
) -> Result<(PathBuf, usize)> {
    validate_id(id)?;
    let mut entries: Vec<(&'static str, String, String, i64)> = Vec::new();
    let mut syllables: HashSet<String> = crate::pinyin::SYLLABLES
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let mut max_raw_weight = 0i64;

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
            let (scheme, code) = if let Some(en_word) = code_raw.strip_prefix("@en:") {
                let lower = en_word.trim().to_ascii_lowercase();
                if lower.len() < 2
                    || lower.len() > 24
                    || !lower.bytes().all(|b| b.is_ascii_lowercase())
                {
                    continue;
                }
                ("english", lower)
            } else {
                let Some(code) = normalize_pinyin_code(code_raw) else {
                    continue;
                };
                for tok in code.split(' ') {
                    if ["natural", "flypy", "mspy"]
                        .iter()
                        .all(|n| crate::Layout::preset(n).is_some_and(|l| l.encode(tok).is_some()))
                    {
                        syllables.insert(tok.to_string());
                    }
                }
                ("pinyin", code)
            };
            let weight = match parts.next().and_then(|s| s.trim().parse::<i64>().ok()) {
                Some(w) if w > 0 => {
                    max_raw_weight = max_raw_weight.max(w);
                    w
                }
                _ => 500, // 无权重百科词表（如 zhwiki）给温和默认权重，不压过核心日常词
            };
            entries.push((scheme, code, text.to_string(), weight));
        }
    }

    if entries.is_empty() {
        return Err(
            "没有解析到任何合法拼音词条（格式应为 `词<TAB>拼音[<TAB>权重]` 或 Rime `.dict.yaml`）"
                .into(),
        );
    }

    // 仅在最大原始权重超过 8000 万上限时等比下调，避免把扩展词包（如 cn-ext）或小型自定义词表
    // 错误放大到 8000 万而压垮基础单字与常用词权重
    let scale = if max_raw_weight > 80_000_000 {
        80_000_000.0 / (max_raw_weight as f64)
    } else {
        1.0
    };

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
            "INSERT INTO word (scheme, code, text, weight) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(scheme, code, text) DO UPDATE SET weight = MAX(weight, excluded.weight)",
        )?;
        for (scheme, code, text, raw_w) in &entries {
            let scaled = (((*raw_w as f64) * scale).round() as i64).clamp(1, 80_000_000);
            stmt.execute(rusqlite::params![scheme, code, text, scaled])?;
        }
    }
    {
        let mut stmt = conn.prepare("INSERT OR IGNORE INTO syllable (syl) VALUES (?1)")?;
        for syl in &syllables {
            stmt.execute(rusqlite::params![syl])?;
        }
    }
    let count: i64 = conn.query_row("SELECT count(*) FROM word", (), |r| r.get(0))?;
    let singles: i64 = conn.query_row(
        "SELECT count(*) FROM word WHERE length(text) = 1",
        (),
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('pack', ?1), ('words', ?2), ('singles', ?3)",
        rusqlite::params![id, count.to_string(), singles.to_string()],
    )?;
    conn.execute("COMMIT", ())?;
    {
        let mut stmt = conn.prepare("PRAGMA wal_checkpoint(TRUNCATE)")?;
        let mut rows = stmt.query(())?;
        while rows.next()?.is_some() {}
    }
    Ok((dest, count.max(0) as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_packs(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pliers-packs-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 官方词包注册表完整且英文包内置兜底非空() {
        assert!(find_spec("cn-base").is_some());
        assert!(find_spec("cn-ext").is_some());
        assert!(find_spec("cn-tencent").is_some());
        assert!(find_spec("cn-emoji").is_some());
        assert!(find_spec("en-os").is_some());
        assert!(find_spec("en-dev").is_some());
        assert!(find_spec("en-ai").is_some());
        assert!(find_spec("en-acronyms").is_some());
        for spec in CATALOG.iter().filter(|s| s.kind == PackKind::English) {
            let text = spec.builtin_text.expect("英文官方词包应自带内置兜底");
            assert!(
                !english::parse_list(text).is_empty(),
                "{} 不该为空",
                spec.id
            );
        }
        let emoji_spec = find_spec("cn-emoji").expect("应包含 cn-emoji");
        let dir = temp_packs("emoji");
        let (dest, cnt) = install_builtin_pinyin_pack(&dir, emoji_spec).unwrap();
        assert!(dest.is_file());
        assert!(cnt >= 200, "内置表情词包应包含足够多的常用表情，实际 {cnt}");
        let _ = std::fs::remove_dir_all(&dir);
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
        let disabled = active_pack_paths(&dir, PackKind::English, &[DISABLED_SENTINEL.into()]);
        assert!(disabled.is_empty(), "none 占位符应显式停用该类全部词包");
        let filtered = active_pack_paths(&dir, PackKind::English, &["nonexistent".into()]);
        assert!(filtered.is_empty());

        // 仅 2 条词的自定义扩展包不是独立主词库，而 cn-wanxiang 路径会被识别为独立主词库
        assert!(!has_standalone_base_pack(std::slice::from_ref(&cn_dest)));
        assert!(has_standalone_base_pack(&[pack_path(
            &dir,
            PackKind::Pinyin,
            "cn-wanxiang"
        )]));
        assert!(!has_standalone_base_pack(&[pack_path(
            &dir,
            PackKind::Pinyin,
            "cn-zhwiki"
        )]));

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

    #[test]
    fn 支持万象带声调与辅助码拼音归一化并过滤英文大写码() {
        assert_eq!(
            normalize_pinyin_code("tiáo lái tiáo qù").as_deref(),
            Some("tiao lai tiao qu")
        );
        assert_eq!(
            normalize_pinyin_code("lǚ;ab xíng;cd").as_deref(),
            Some("lv xing")
        );
        assert_eq!(normalize_pinyin_code("qǖ yù").as_deref(), Some("qu yu"));
        // 万象鼻音读音 ń / ńg / ḿ 自动映射为标准可输入的 en / mu（如「嗯」「嗯嗯」「嗯哼」）
        assert_eq!(normalize_pinyin_code("ń").as_deref(), Some("en"));
        assert_eq!(normalize_pinyin_code("ńg ńg").as_deref(), Some("en en"));
        assert_eq!(normalize_pinyin_code("ńg hēng").as_deref(), Some("en heng"));
        assert_eq!(normalize_pinyin_code("ḿ").as_deref(), Some("mu"));
        // zhwiki 中的英文大写条目标记（如 A D N A）应跳过，不误当拼音
        assert_eq!(normalize_pinyin_code("A D N A"), None);
        assert_eq!(normalize_pinyin_code("junding"), None);
    }
}
