//! 系统字体发现、中文无衬线字体优先级排序与 fontconfig XML 配置解析。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use cosmic_text::fontdb;

use super::FontInfo;

/// 主选中文界面无衬线字体家族，越靠前越优先（覆盖主流 Linux / macOS / Windows 优秀中文字体）
const FAMILIES: &[&str] = &[
    "PingFang SC",
    "HarmonyOS Sans SC",
    "MiSans",
    "Source Han Sans SC",
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Sarasa UI SC",
    "Sarasa Gothic SC",
    "LXGW WenKai Screen",
    "LXGW WenKai",
    "Microsoft YaHei",
    "WenQuanYi Micro Hei",
    "Noto Serif CJK SC",
    "Source Han Serif SC",
    "Noto Sans CJK TC",
    "Noto Sans CJK HK",
    "Noto Sans CJK JP",
    "Droid Sans Fallback",
];

/// 家族名模糊提示（兜底挑选矢量中文字体；故意不含 Unifont，避免误选点阵兜底字库）
const CJK_HINTS: &[&str] = &[
    "cjk",
    "source han",
    "noto sans sc",
    "noto serif sc",
    "wenquanyi",
    "wqy",
    "hei",
    "song",
    "kai",
    "ming",
    "yahei",
    "pingfang",
    "harmonyos",
    "misans",
    "sarasa",
    "lxgw",
    "droid sans fallback",
];

/// 构建加载了系统及 NixOS fontconfig 目录的字体数据库。
/// 先加载彩色 Emoji 字体文件（如 `NotoColorEmoji.ttf`），确保其在 `fontdb` 中拥有最小 ID，
/// 避免 `😂` / `😊` / `❤️` 等 Emoji 在回退时被 `DejaVu Sans` 的单色线框字形抢先命中。
pub(super) fn load_font_database() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    let dirs = extra_font_dirs();
    for emoji_file in find_emoji_font_files(&dirs) {
        let _ = db.load_font_file(&emoji_file);
    }
    db.load_system_fonts();
    for dir in &dirs {
        db.load_fonts_dir(dir);
    }
    db
}

/// 判断字体文件名是否属于彩色 Emoji 字体（排除纯单色线框字体如 `NotoEmoji-Regular.ttf`）
fn is_color_emoji_font(low: &str) -> bool {
    let is_font = low.ends_with(".ttf") || low.ends_with(".otf") || low.ends_with(".ttc");
    if !is_font {
        return false;
    }
    (low.contains("color") && low.contains("emoji"))
        || low.contains("twemoji")
        || low.contains("joypixels")
        || low.contains("emojione")
        || low.contains("seguiemj")
        || low.contains("fluentemoji")
}

/// 在系统字体目录中浅层查找彩色表情字体文件（优先加载，避免单色字体抢占 Emoji）
pub(super) fn find_emoji_font_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, u8)> = dirs.iter().cloned().map(|d| (d, 0)).collect();
    let mut seen = HashSet::new();
    while let Some((dir, depth)) = stack.pop() {
        if depth > 4 || !seen.insert(dir.clone()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push((path, depth + 1));
            } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                let low = name.to_ascii_lowercase();
                if is_color_emoji_font(&low) {
                    out.push(path);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// 扫描系统已安装的可用中文字体家族（按推荐顺序排好、去重，标出默认推荐项）
pub fn list_chinese_fonts() -> Vec<FontInfo> {
    let db = load_font_database();
    if db.is_empty() {
        return Vec::new();
    }
    let default_family = pick_default_cjk_family(&db);

    // 收集所有支持汉字「你」的去重家族名
    let mut seen = HashSet::new();
    let mut candidates: Vec<String> = Vec::new();
    let mut checked_faces: HashMap<fontdb::ID, bool> = HashMap::new();

    for face in db.faces() {
        if face.style != fontdb::Style::Normal {
            continue;
        }
        let Some((family, _)) = face.families.first() else {
            continue;
        };
        if seen.contains(family) || is_hidden_fallback_variant(family) {
            continue;
        }
        let covers = *checked_faces
            .entry(face.id)
            .or_insert_with(|| face_covers_char(&db, face.id, '你'));
        if covers {
            seen.insert(family.clone());
            candidates.push(family.clone());
        }
    }

    candidates.sort_by(|a, b| {
        let rank_a = font_sort_key(a, default_family.as_deref());
        let rank_b = font_sort_key(b, default_family.as_deref());
        rank_a.cmp(&rank_b).then_with(|| a.cmp(b))
    });

    candidates
        .into_iter()
        .map(|family| {
            let is_default = default_family.as_deref() == Some(family.as_str());
            let style_hint = describe_font_family(&family, is_default);
            FontInfo {
                family,
                style_hint,
                is_default,
            }
        })
        .collect()
}

/// 返回自动选择时会使用的默认中文字体家族名（无可用字体时为 `None`）
pub fn default_chinese_font() -> Option<String> {
    let db = load_font_database();
    if db.is_empty() {
        return None;
    }
    pick_default_cjk_family(&db)
}

/// 检查 `fontdb` 中指定字面是否真实包含字符 `ch` 的字形（走 O(1) cmap 查询，零光栅开销）
pub(super) fn face_covers_char(db: &fontdb::Database, id: fontdb::ID, ch: char) -> bool {
    db.with_face_data(id, |data, index| {
        swash::FontRef::from_index(data, index as usize).is_some_and(|f| f.charmap().map(ch) != 0)
    })
    .unwrap_or(false)
}

fn is_bitmap_or_fallback_font(family: &str) -> bool {
    let low = family.to_ascii_lowercase();
    low.contains("unifont") || low.contains("fixed")
}

fn is_hidden_fallback_variant(family: &str) -> bool {
    let low = family.to_ascii_lowercase();
    low.starts_with("unifont") && low != "unifont"
}

fn is_mono_font(family: &str) -> bool {
    let low = family.to_ascii_lowercase();
    low.contains("mono") || low.contains("code") || low.contains("term")
}

/// 挑选当前系统最适合作为默认候选框字体的中文字体：
/// 1. 优先尊重系统 fontconfig 的 `sans-serif` `<prefer>`（前提是含中文字形且非点阵/等宽）；
/// 2. 其次按内置高质量中文界面无衬线优先级表 [`FAMILIES`] 选取；
/// 3. 再模糊匹配带 CJK 提示词的非等宽矢量中文字体；
/// 4. 最后回退到任意覆盖中文的矢量字体或系统首字体。
pub(super) fn pick_default_cjk_family(db: &fontdb::Database) -> Option<String> {
    for family in fontconfig_preferred_sans() {
        if is_bitmap_or_fallback_font(&family) || is_mono_font(&family) {
            continue;
        }
        if let Some(id) = best_face_for(db, &family)
            && face_covers_char(db, id, '你')
        {
            return Some(family);
        }
    }
    for family in FAMILIES {
        if let Some(id) = best_face_for(db, family)
            && face_covers_char(db, id, '你')
        {
            return Some((*family).to_string());
        }
    }
    // 优先比例中文字体，再允许等宽中文字体
    for allow_mono in [false, true] {
        for face in db.faces() {
            if face.style != fontdb::Style::Normal {
                continue;
            }
            if let Some((fam, _)) = face.families.iter().find(|(f, _)| {
                let low = f.to_lowercase();
                !is_bitmap_or_fallback_font(f)
                    && (allow_mono || !is_mono_font(f))
                    && CJK_HINTS.iter().any(|hint| low.contains(hint))
            }) && face_covers_char(db, face.id, '你')
            {
                return Some(fam.clone());
            }
        }
    }
    // 任意真正覆盖中文的字体（含 Unifont 最终兜底）
    for face in db.faces() {
        if face.style != fontdb::Style::Normal {
            continue;
        }
        if let Some((fam, _)) = face.families.first()
            && face_covers_char(db, face.id, '你')
        {
            return Some(fam.clone());
        }
    }
    None
}

pub(super) fn pick_primary_family(
    db: &fontdb::Database,
    preferred: Option<&str>,
    default_cjk: Option<&str>,
) -> Option<String> {
    // 1. 用户显式指定的家族优先（支持精确匹配与忽略大小写匹配）
    if let Some(family) = preferred {
        if best_face_for(db, family).is_some() {
            return Some(family.to_string());
        }
        if let Some(matched) = find_family_case_insensitive(db, family) {
            return Some(matched);
        }
    }
    // 2. 系统默认最佳中文字体
    if let Some(family) = default_cjk {
        return Some(family.to_string());
    }
    // 3. 任意可用字体兜底
    db.faces()
        .next()
        .and_then(|face| face.families.first().map(|(fam, _)| fam.clone()))
}

fn find_family_case_insensitive(db: &fontdb::Database, needle: &str) -> Option<String> {
    let target = needle.trim().to_ascii_lowercase();
    if target.is_empty() {
        return None;
    }
    for face in db.faces() {
        for (name, _) in &face.families {
            if name.to_ascii_lowercase() == target {
                return Some(name.clone());
            }
        }
    }
    None
}

fn font_sort_key(family: &str, default_family: Option<&str>) -> (u8, usize, u8) {
    if default_family == Some(family) {
        return (0, 0, 0);
    }
    if let Some(pos) = FAMILIES.iter().position(|&f| f == family) {
        return (1, pos, 0);
    }
    if is_bitmap_or_fallback_font(family) {
        return (5, usize::MAX, 0);
    }
    let low = family.to_ascii_lowercase();
    let region_rank = if low.ends_with(" sc") || low.contains(" sc ") || low.contains("gb") {
        0
    } else if low.ends_with(" tc") || low.ends_with(" hk") {
        1
    } else if low.ends_with(" jp") || low.ends_with(" kr") {
        2
    } else {
        0
    };
    let style_tier = if is_mono_font(family) {
        4
    } else if low.contains("serif") || low.contains("song") || low.contains("ming") {
        3
    } else {
        2
    };
    (style_tier, usize::MAX, region_rank)
}

fn describe_font_family(family: &str, is_default: bool) -> String {
    let low = family.to_ascii_lowercase();
    let style = if is_bitmap_or_fallback_font(family) {
        "点阵兜底"
    } else if is_mono_font(family) {
        "等宽字体"
    } else if low.contains("wenkai") || low.contains("kai") {
        "楷体"
    } else if low.contains("serif") || low.contains("song") || low.contains("ming") {
        "衬线宋体"
    } else if low.contains("sans")
        || low.contains("hei")
        || low.contains("yahei")
        || low.contains("pingfang")
        || low.contains("sarasa")
        || low.contains("misans")
        || low.contains("harmony")
    {
        "无衬线黑体"
    } else {
        "中文字体"
    };

    let region = if low.ends_with(" sc") || low.contains(" sc ") {
        Some("简体")
    } else if low.ends_with(" tc") {
        Some("繁体台湾")
    } else if low.ends_with(" hk") {
        Some("繁体香港")
    } else if low.ends_with(" jp") {
        Some("日文字形")
    } else if low.ends_with(" kr") {
        Some("韩文字形")
    } else {
        None
    };

    let mut desc = match region {
        Some(r) => format!("{style} · {r}"),
        None => style.to_string(),
    };
    if is_default {
        desc.push_str("（默认推荐）");
    }
    desc
}

/// 从 fontconfig 配置里解析 `<alias><family>sans-serif</family><prefer><family>...</family></prefer></alias>`
fn fontconfig_preferred_sans() -> Vec<String> {
    let mut out = Vec::new();
    for conf in fontconfig_files() {
        if let Ok(text) = std::fs::read_to_string(&conf) {
            parse_fontconfig_sans_prefer(&text, &mut out);
        }
    }
    let mut seen = HashSet::new();
    out.retain(|f| seen.insert(f.clone()));
    out
}

pub(super) fn parse_fontconfig_sans_prefer(text: &str, out: &mut Vec<String>) {
    let mut rest = text;
    while let Some(start) = rest.find("<alias") {
        let after = &rest[start + 6..];
        let Some(end) = after.find("</alias>") else {
            break;
        };
        let block = &after[..end];
        rest = &after[end + "</alias>".len()..];

        let Some(prefer_pos) = block.find("<prefer>") else {
            continue;
        };
        let head = &block[..prefer_pos];
        let mut is_sans = false;
        extract_xml_tags(head, "family", |val| {
            if val.eq_ignore_ascii_case("sans-serif") {
                is_sans = true;
            }
        });
        if !is_sans {
            continue;
        }
        let prefer_body = &block[prefer_pos + "<prefer>".len()..];
        let Some(prefer_end) = prefer_body.find("</prefer>") else {
            continue;
        };
        extract_xml_tags(&prefer_body[..prefer_end], "family", |val| {
            if !val.is_empty() && !val.eq_ignore_ascii_case("sans-serif") {
                out.push(val.to_string());
            }
        });
    }
}

fn extract_xml_tags(text: &str, tag: &str, mut on_val: impl FnMut(&str)) {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut rest = text;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(gt) = after.find('>') else { break };
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else { break };
        on_val(body[..end].trim());
        rest = &body[end + close.len()..];
    }
}

pub(super) fn best_face_for(db: &fontdb::Database, family: &str) -> Option<fontdb::ID> {
    let mut best: Option<(fontdb::ID, u16)> = None;
    for face in db.faces() {
        if face.style != fontdb::Style::Normal {
            continue;
        }
        if !face.families.iter().any(|(name, _)| name == family) {
            continue;
        }
        let distance = face.weight.0.abs_diff(fontdb::Weight::NORMAL.0);
        if best.is_none_or(|(_, closest)| distance < closest) {
            best = Some((face.id, distance));
        }
    }
    best.map(|(id, _)| id).or_else(|| {
        db.query(&fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            weight: fontdb::Weight::NORMAL,
            stretch: fontdb::Stretch::Normal,
            style: fontdb::Style::Normal,
        })
    })
}

pub(super) fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home()
    {
        return home.join(rest);
    }
    Path::new(raw).to_path_buf()
}

/// 扫描 fontconfig 配置与常见 NixOS/XDG 字体目录（无需动态链接 `libfontconfig`）
pub(super) fn extra_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for conf in fontconfig_files() {
        if let Ok(text) = std::fs::read_to_string(&conf) {
            parse_fontconfig_dirs(&text, &mut dirs);
        }
    }
    for dir in [
        "/usr/share/fonts",
        "/usr/local/share/fonts",
        "/run/current-system/sw/share/fonts",
    ] {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(value) = std::env::var_os("NIX_PROFILES") {
        for base in std::env::split_paths(&value) {
            dirs.push(base.join("share/fonts"));
        }
    }
    if let Some(value) = std::env::var_os("XDG_DATA_DIRS") {
        for base in std::env::split_paths(&value) {
            dirs.push(base.join("fonts"));
        }
    }
    if let Some(home) = home() {
        dirs.push(home.join(".nix-profile/share/fonts"));
        dirs.push(home.join(".local/state/nix/profile/share/fonts"));
        dirs.push(home.join(".local/share/fonts"));
        dirs.push(home.join(".fonts"));
    }

    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| dir.is_dir() && seen.insert(dir.clone()));
    dirs
}

fn fontconfig_files() -> Vec<PathBuf> {
    let mut files = vec![PathBuf::from("/etc/fonts/fonts.conf")];
    if let Ok(entries) = std::fs::read_dir("/etc/fonts/conf.d") {
        let mut extra: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "conf"))
            .collect();
        extra.sort();
        files.extend(extra);
    }
    if let Some(home) = home() {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        files.push(config.join("fontconfig/fonts.conf"));
    }
    files
}

pub(super) fn parse_fontconfig_dirs(text: &str, out: &mut Vec<PathBuf>) {
    let mut rest = text;
    while let Some(start) = rest.find("<dir") {
        let after = &rest[start + 4..];
        let Some(gt) = after.find('>') else { break };
        let attrs = &after[..gt];
        let body = &after[gt + 1..];
        let Some(end) = body.find("</dir>") else {
            break;
        };
        let value = body[..end].trim();
        rest = &body[end + "</dir>".len()..];
        if value.is_empty() {
            continue;
        }
        let path = match attr(attrs, "prefix").as_deref() {
            Some("xdg") => xdg_data_home().join(value),
            Some(_) => continue,
            None => match value.strip_prefix("~/") {
                Some(rest) => match home() {
                    Some(home) => home.join(rest),
                    None => continue,
                },
                None => PathBuf::from(value),
            },
        };
        out.push(path);
    }
}

pub(super) fn attr(attrs: &str, name: &str) -> Option<String> {
    let key = format!("{name}=");
    let start = attrs.find(&key)?;
    let rest = &attrs[start + key.len()..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &rest[quote.len_utf8()..];
    let end = rest.find(quote)?;
    Some(rest[..end].to_string())
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn xdg_data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/usr/share"))
}
