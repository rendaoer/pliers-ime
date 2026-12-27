//! 基于 `cosmic-text` 的字体发现、HarfBuzz 整形与 `swash` 光栅化（含可变字体字重轴与彩色 Emoji）。
//!
//! 延续 NixOS 兼容策略：除 `fontdb::load_system_fonts()` 外，还解析 `/etc/fonts/conf.d/*.conf`
//! 中的 `<dir>` 与 `sans-serif` `<prefer>` 规则，无需动态链接 `libfontconfig`。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Family, FontSystem, Metrics, Shaping, Weight, fontdb,
};
use swash::scale::{
    Render, ScaleContext, Source, StrikeWith,
    image::{Content as SwashContent, Image as SwashImage},
};
use swash::zeno::{Angle, Format, Transform, Vector};

/// 默认目标字重（Regular = 400）。
/// Noto Sans CJK 等 CFF2 可变字体（`NotoSansCJK-VF.otf.ttc`）的默认轮廓母版是 Thin (100)，
/// 必须在 `swash` 光栅化时显式传入 `wght = 400` 才能得到清晰均衡的常规黑体笔画。
const DEFAULT_VF_WEIGHT: f32 = 400.0;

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

/// 系统可用中文字体摘要（供 `pliers config` 交互切换与托盘菜单使用）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontInfo {
    /// 字体家族名（可直接写入 `popup.font`）
    pub family: String,
    /// 中文风格简述（如 "无衬线 · 简体" / "衬线 · 简体" / "等宽 · 简体"）
    pub style_hint: String,
    /// 是否为当前自动选择的默认中文字体
    pub is_default: bool,
}

/// 光栅像素数据：普通文字为单通道抗锯齿覆盖率，彩色表情为直通 RGBA 位图
pub enum RasterPixels {
    Alpha(Vec<u8>),
    Rgba(Vec<u8>),
}

/// 一个字光栅化之后的样子（`(left, top)` 相对基线原点，x 向右、y 向下）
pub struct Raster {
    pub x: f32,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: RasterPixels,
}

/// 一组字画出来占的竖直范围 `(上, 下)`，相对基线，上小下大
pub fn ink_bounds(rasters: &[Raster]) -> (f32, f32) {
    let mut top = f32::MAX;
    let mut bottom = f32::MIN;
    for raster in rasters {
        top = top.min(raster.top as f32);
        bottom = bottom.max((raster.top + raster.height as i32) as f32);
    }
    if top > bottom {
        (0.0, 0.0)
    } else {
        (top, bottom)
    }
}

struct GlyphCache {
    context: ScaleContext,
    images: HashMap<CacheKey, Option<SwashImage>>,
}

impl GlyphCache {
    fn new() -> Self {
        Self {
            context: ScaleContext::new(),
            images: HashMap::new(),
        }
    }

    fn get_image(
        &mut self,
        font_system: &mut FontSystem,
        cache_key: CacheKey,
    ) -> &Option<SwashImage> {
        self.images.entry(cache_key).or_insert_with(|| {
            let font = font_system.get_font(cache_key.font_id)?;
            let swash_font = font.as_swash();
            let mut builder = self
                .context
                .builder(swash_font)
                .size(f32::from_bits(cache_key.font_size_bits))
                .hint(true);
            // 对含 `wght` 轴的可变字体（如 NixOS 默认的 NotoSansCJK-VF.otf.ttc，其默认母版为 Thin 100），
            // 显式插值到常规字重（400），避免汉字笔画细如发丝
            let wght_tag = swash::Tag::from_be_bytes(*b"wght");
            if swash_font.variations().find_by_tag(wght_tag).is_some() {
                builder = builder.variations(&[("wght", DEFAULT_VF_WEIGHT)]);
            }
            let mut scaler = builder.build();
            let offset = Vector::new(cache_key.x_bin.as_float(), cache_key.y_bin.as_float());
            Render::new(&[
                Source::ColorOutline(0),
                Source::ColorBitmap(StrikeWith::BestFit),
                Source::Outline,
            ])
            .format(Format::Alpha)
            .offset(offset)
            .transform(if cache_key.flags.contains(CacheKeyFlags::FAKE_ITALIC) {
                Some(Transform::skew(
                    Angle::from_degrees(14.0),
                    Angle::from_degrees(0.0),
                ))
            } else {
                None
            })
            .render(&mut scaler, cache_key.glyph_id)
        })
    }
}

struct FontState {
    font_system: FontSystem,
    glyph_cache: GlyphCache,
}

/// 候选框字体引擎（封装 `cosmic-text` 的 `FontSystem` + 支持可变字重轴的 `swash` 缓存，线程安全）
pub struct Font {
    name: String,
    primary_family: String,
    /// `fontdb` 中主字体常规字面登记的 `OS/2` 字重。
    /// CFF2 可变字体（如 `NotoSansCJK-VF.otf.ttc`）的母版字重可能是 100 (Thin) 或 200 (ExtraLight)，
    /// `cosmic-text 0.14` 匹配主家族时要求 `font_weight_diff == 0`，因此整形查询必须使用该登记字重，
    /// 再由 `GlyphCache` 在 `swash` 光栅化阶段按 `wght = 400` 插值成标准常规字重。
    match_weight: Weight,
    state: Mutex<FontState>,
}

/// 构建加载了系统及 NixOS fontconfig 目录的字体数据库。
/// 先加载彩色 Emoji 字体文件（如 `NotoColorEmoji.ttf`），确保其在 `fontdb` 中拥有最小 ID，
/// 避免 `😂` / `😊` / `❤️` 等 Emoji 在回退时被 `DejaVu Sans` 的单色线框字形抢先命中。
fn load_font_database() -> fontdb::Database {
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

/// 在系统字体目录中浅层查找文件名包含 `emoji` 的彩色表情字体文件（优先加载）
fn find_emoji_font_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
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
                if low.contains("emoji")
                    && (low.ends_with(".ttf") || low.ends_with(".otf") || low.ends_with(".ttc"))
                {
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

impl Font {
    /// 默认扫描系统字体（遵守 `PLIERS_FONT` 环境变量）
    #[cfg(test)]
    pub fn load() -> Option<Self> {
        Self::load_with(None)
    }

    /// 加载字体：优先 `PLIERS_FONT` 环境变量 → `preferred`（皮肤/配置指定路径或家族名）→ 系统默认中文字体
    pub fn load_with(preferred: Option<&str>) -> Option<Self> {
        let mut db = load_font_database();

        // 若通过环境变量或皮肤指定了具体字体文件路径，也直接加载进 fontdb
        let env_font = std::env::var("PLIERS_FONT").ok();
        let override_spec = env_font
            .as_deref()
            .filter(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("auto"))
            .or_else(|| {
                preferred.filter(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("auto"))
            });

        let mut preferred_family: Option<String> = None;
        if let Some(spec) = override_spec {
            let expanded = expand_tilde(spec.trim());
            if expanded.is_file() {
                if let Ok(ids) = db.load_font_file(&expanded).map(|()| {
                    db.faces()
                        .filter(|f| matches!(&f.source, fontdb::Source::File(p) if p == &expanded))
                        .map(|f| f.id)
                        .collect::<Vec<_>>()
                }) && let Some(&id) = ids.first()
                    && let Some(face) = db.face(id)
                    && let Some((fam, _)) = face.families.first()
                {
                    preferred_family = Some(fam.clone());
                }
            } else {
                preferred_family = Some(spec.trim().to_string());
            }
        }

        if db.is_empty() {
            return None;
        }

        let fallback_cjk = pick_default_cjk_family(&db);
        let primary_family =
            pick_primary_family(&db, preferred_family.as_deref(), fallback_cjk.as_deref())?;
        let name = primary_family.clone();
        let match_weight = best_face_for(&db, &primary_family)
            .and_then(|id| db.face(id))
            .map_or(Weight::NORMAL, |face| Weight(face.weight.0));

        // 始终把系统最佳无衬线中文字体设为 fontdb 默认 sans-serif 回退，
        // 这样即使用户选了纯英文字体，汉字也会干净回退到优质简体无衬线字体（而非点阵 Unifont）
        let sans_fallback = if best_face_for(&db, &primary_family)
            .is_some_and(|id| face_covers_char(&db, id, '你'))
        {
            primary_family.as_str()
        } else {
            fallback_cjk.as_deref().unwrap_or(primary_family.as_str())
        };
        db.set_sans_serif_family(sans_fallback);

        let font_system = FontSystem::new_with_locale_and_db("zh-CN".to_string(), db);
        let glyph_cache = GlyphCache::new();
        let font = Self {
            name,
            primary_family,
            match_weight,
            state: Mutex::new(FontState {
                font_system,
                glyph_cache,
            }),
        };

        if !font.covers('你') {
            eprintln!(
                "pliers: 选中的字体没有中文字形（装个 noto-fonts-cjk，\
                 或者用 pliers config set popup.font <字体名> 指定一套）"
            );
        }
        Some(font)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn attrs(&self) -> Attrs<'_> {
        Attrs::new()
            .family(Family::Name(&self.primary_family))
            .weight(self.match_weight)
    }

    /// 当前字体系统（含所有回退与彩色 Emoji 字体）能否渲染单个字符
    pub fn covers(&self, ch: char) -> bool {
        if is_variation_selector(ch) || ch.is_whitespace() || ch.is_control() {
            return true;
        }
        let mut s = [0u8; 4];
        self.covers_text(ch.encode_utf8(&mut s))
    }

    /// 整段文本（含 ZWJ 组合 Emoji、生僻字等）能否完整整形出有效字形（不含 `.notdef` 缺字框）
    pub fn covers_text(&self, text: &str) -> bool {
        let visible: String = text
            .chars()
            .filter(|ch| !ch.is_whitespace() && !ch.is_control())
            .collect();
        if visible.is_empty() {
            return true;
        }
        // 私用区与 Unicode 永久非字符不视为合法可渲染文字（避免被 Nerd Font 图标误判）
        if visible.chars().any(is_private_or_nonchar) {
            return false;
        }
        let Ok(mut state) = self.state.lock() else {
            return true;
        };
        let mut buffer = Buffer::new(&mut state.font_system, Metrics::new(20.0, 28.0));
        buffer.set_size(&mut state.font_system, None, None);
        buffer.set_text(
            &mut state.font_system,
            &visible,
            &self.attrs(),
            Shaping::Advanced,
        );
        buffer.shape_until_scroll(&mut state.font_system, false);

        let mut covered = vec![false; visible.len()];
        let mut glyph_count = 0usize;
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                if glyph.glyph_id == 0 {
                    return false;
                }
                let start = glyph.start.min(visible.len());
                let end = glyph.end.min(visible.len());
                for slot in &mut covered[start..end] {
                    *slot = true;
                }
                glyph_count += 1;
            }
        }
        glyph_count > 0 && covered.into_iter().all(|ok| ok)
    }

    /// 一行字整形后的逻辑宽度（含字距与组合字形）
    pub fn width(&self, text: &str, size: f32) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let Ok(mut state) = self.state.lock() else {
            return 0.0;
        };
        let mut buffer = Buffer::new(&mut state.font_system, Metrics::new(size, size * 1.4));
        buffer.set_size(&mut state.font_system, None, None);
        buffer.set_text(
            &mut state.font_system,
            text,
            &self.attrs(),
            Shaping::Advanced,
        );
        buffer.shape_until_scroll(&mut state.font_system, false);
        buffer
            .layout_runs()
            .next()
            .map_or(0.0, |run| run.line_w)
    }

    /// 一次性整形并光栅化整行文字，返回 `(所有字形光栅, 整行宽度)`
    pub fn rasterize(&self, text: &str, size: f32) -> (Vec<Raster>, f32) {
        if text.is_empty() {
            return (Vec::new(), 0.0);
        }
        let Ok(mut state) = self.state.lock() else {
            return (Vec::new(), 0.0);
        };
        let FontState {
            font_system,
            glyph_cache,
        } = &mut *state;

        let mut buffer = Buffer::new(font_system, Metrics::new(size, size * 1.4));
        buffer.set_size(font_system, None, None);
        buffer.set_text(font_system, text, &self.attrs(), Shaping::Advanced);
        buffer.shape_until_scroll(font_system, false);

        let mut rasters = Vec::new();
        let mut line_w = 0.0f32;
        if let Some(run) = buffer.layout_runs().next() {
            line_w = run.line_w;
            for glyph in run.glyphs {
                let physical = glyph.physical((0.0, 0.0), 1.0);
                let Some(image) = glyph_cache.get_image(font_system, physical.cache_key) else {
                    continue;
                };
                let w = image.placement.width;
                let h = image.placement.height;
                if w == 0 || h == 0 {
                    continue;
                }
                let pixels = match image.content {
                    SwashContent::Mask => RasterPixels::Alpha(image.data.clone()),
                    SwashContent::Color => RasterPixels::Rgba(image.data.clone()),
                    SwashContent::SubpixelMask => {
                        let cov = image
                            .data
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|c| ((c[0] as u16 + c[1] as u16 + c[2] as u16) / 3) as u8)
                            .collect();
                        RasterPixels::Alpha(cov)
                    }
                };
                rasters.push(Raster {
                    x: physical.x as f32,
                    left: image.placement.left,
                    // cosmic-text / swash 的 placement.top 以基线向上为正；
                    // 我们的 Raster::top 以基线向下为正，因此取反
                    top: -image.placement.top,
                    width: w,
                    height: h,
                    pixels,
                });
            }
        }
        (rasters, line_w)
    }

    /// 便捷方法：仅返回光栅列表
    pub fn glyphs(&self, text: &str, size: f32) -> Vec<Raster> {
        self.rasterize(text, size).0
    }
}

fn is_variation_selector(ch: char) -> bool {
    matches!(ch as u32, 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
}

fn is_private_or_nonchar(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0xE000..=0xF8FF
            | 0xFDD0..=0xFDEF
            | 0xF0000..=0xFFFFF
            | 0x100000..=0x10FFFF
    ) || (cp & 0xFFFE) == 0xFFFE
}

/// 检查 `fontdb` 中指定字面是否真实包含字符 `ch` 的字形（走 O(1) cmap 查询，零光栅开销）
fn face_covers_char(db: &fontdb::Database, id: fontdb::ID, ch: char) -> bool {
    db.with_face_data(id, |data, index| {
        swash::FontRef::from_index(data, index as usize)
            .is_some_and(|f| f.charmap().map(ch) != 0)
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
fn pick_default_cjk_family(db: &fontdb::Database) -> Option<String> {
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

fn pick_primary_family(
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

fn parse_fontconfig_sans_prefer(text: &str, out: &mut Vec<String>) {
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

fn best_face_for(db: &fontdb::Database, family: &str) -> Option<fontdb::ID> {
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

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home()
    {
        return home.join(rest);
    }
    Path::new(raw).to_path_buf()
}

/// 扫描 fontconfig 配置与常见 NixOS/XDG 字体目录（无需动态链接 `libfontconfig`）
fn extra_font_dirs() -> Vec<PathBuf> {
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

fn parse_fontconfig_dirs(text: &str, out: &mut Vec<PathBuf>) {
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

fn attr(attrs: &str, name: &str) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> Option<Font> {
        Font::load()
    }

    #[test]
    fn 汉字比字母宽() {
        let Some(font) = font() else { return };
        let han = font.width("你", 20.0);
        let latin = font.width("n", 20.0);
        assert!(han > latin, "汉字 {han} 应该比字母 {latin} 宽");
        assert!((han - 20.0).abs() < 3.0, "20 号汉字宽 {han}，应该差不多 20");
    }

    #[test]
    fn 光栅化出来的字有墨() {
        let Some(font) = font() else { return };
        let rasters = font.glyphs("你好", 20.0);
        assert_eq!(rasters.len(), 2);
        for raster in &rasters {
            assert!(raster.width > 0 && raster.height > 0);
            match &raster.pixels {
                RasterPixels::Alpha(cov) => {
                    assert_eq!(cov.len(), (raster.width * raster.height) as usize);
                    assert!(cov.iter().any(|&c| c > 200), "应该有实心的笔画");
                }
                RasterPixels::Rgba(_) => panic!("普通汉字应为灰度抗锯齿轮廓"),
            }
        }
        assert!(rasters[1].x >= rasters[0].x + 15.0);
    }

    #[test]
    fn 空格没有轮廓但也有宽度() {
        let Some(font) = font() else { return };
        assert!(font.glyphs(" ", 20.0).is_empty());
        assert!(font.width(" ", 20.0) > 0.0);
    }

    #[test]
    fn 墨迹范围贴着字() {
        let Some(font) = font() else { return };
        let rasters = font.glyphs("你好", 20.0);
        let (top, bottom) = ink_bounds(&rasters);
        assert!(top < -10.0 && top > -22.0, "上边界 {top}");
        assert!(bottom > -2.0 && bottom < 8.0, "下边界 {bottom}");
        assert_eq!(ink_bounds(&[]), (0.0, 0.0));
    }

    #[test]
    fn 认得_fontconfig_里的目录() {
        let text = r#"<fontconfig>
          <dir>/nix/store/xxx-noto-fonts-cjk/share/fonts</dir>
          <dir prefix="xdg">fonts</dir>
          <cachedir>/nix/store/yyy-fc-cache</cachedir>
        </fontconfig>"#;
        let mut dirs = Vec::new();
        parse_fontconfig_dirs(text, &mut dirs);
        assert_eq!(dirs.len(), 2, "{dirs:?}");
        assert_eq!(
            dirs[0],
            PathBuf::from("/nix/store/xxx-noto-fonts-cjk/share/fonts")
        );
        assert!(dirs[1].ends_with("fonts"), "{:?}", dirs[1]);
    }

    #[test]
    fn xml_属性单双引号都认() {
        assert_eq!(attr(r#" prefix="xdg""#, "prefix").as_deref(), Some("xdg"));
        assert_eq!(attr(r#" prefix='xdg'"#, "prefix").as_deref(), Some("xdg"));
        assert_eq!(attr(" prefix=xdg", "prefix"), None);
        assert_eq!(attr("", "prefix"), None);
    }

    #[test]
    fn 能判断整段文本字形覆盖并识别缺字() {
        let Some(font) = font() else { return };
        assert!(font.covers_text("恩摁你好"));
        assert!(font.covers_text("nix NixOS"));
        assert!(!font.covers_text("恩\u{E000}"));
        assert!(!font.covers_text("恩\u{FDD0}"));
        // 彩绘表情与 ZWJ 组合表情（安装 Noto Color Emoji 时应优先产出全彩 RGBA 位图而非单色线框）
        if font.covers_text("👍") {
            let rasters = font.glyphs("👍", 20.0);
            assert!(!rasters.is_empty());
        }
        if font.covers_text("😂") {
            let rasters = font.glyphs("😂", 20.0);
            assert!(!rasters.is_empty());
            if !find_emoji_font_files(&extra_font_dirs()).is_empty() {
                assert!(
                    rasters
                        .iter()
                        .any(|r| matches!(r.pixels, RasterPixels::Rgba(_))),
                    "装有彩色 Emoji 字体时，😂 应渲染为彩色 RGBA 位图"
                );
            }
        }
    }

    #[test]
    fn 解析_fontconfig_无衬线首选字体() {
        let text = r#"<fontconfig>
          <alias binding="same">
            <family>sans-serif</family>
            <prefer>
              <family>Noto Sans CJK SC</family>
              <family>LXGW WenKai</family>
            </prefer>
          </alias>
          <alias>
            <family>monospace</family>
            <prefer>
              <family>JetBrainsMono Nerd Font</family>
            </prefer>
          </alias>
        </fontconfig>"#;
        let mut out = Vec::new();
        parse_fontconfig_sans_prefer(text, &mut out);
        assert_eq!(out, ["Noto Sans CJK SC", "LXGW WenKai"]);
    }

    #[test]
    fn 扫描中文字体列表且默认字体实际命中主家族() {
        let fonts = list_chinese_fonts();
        if fonts.is_empty() {
            return;
        }
        assert!(
            fonts[0].is_default,
            "首项应标为默认推荐字体：{fonts:?}"
        );
        let Some(font) = Font::load_with(Some(&fonts[0].family)) else {
            panic!("应能加载扫描出的默认字体 {}", fonts[0].family);
        };
        assert_eq!(font.name(), fonts[0].family);
        // 验证 cosmic-text 实际整形「你」时命中的就是主字体家族（而非误落到 JP 等宽回退）
        let mut state = font.state.lock().unwrap();
        let mut buffer = Buffer::new(&mut state.font_system, Metrics::new(20.0, 28.0));
        buffer.set_size(&mut state.font_system, None, None);
        buffer.set_text(
            &mut state.font_system,
            "你好",
            &font.attrs(),
            Shaping::Advanced,
        );
        buffer.shape_until_scroll(&mut state.font_system, false);
        let run = buffer.layout_runs().next().expect("应产出整形行");
        let face = state
            .font_system
            .db()
            .face(run.glyphs[0].font_id)
            .expect("应找到字面");
        assert!(
            face.families.iter().any(|(f, _)| f == &fonts[0].family),
            "期望命中主家族 {}，实际命中 {:?}",
            fonts[0].family,
            face.families
        );
    }
}
