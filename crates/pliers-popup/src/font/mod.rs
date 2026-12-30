//! 基于 `cosmic-text` 的字体发现、HarfBuzz 整形与 `swash` 光栅化（含可变字体字重轴与彩色 Emoji）。
//!
//! 延续 NixOS 兼容策略：除 `fontdb::load_system_fonts()` 外，还解析 `/etc/fonts/conf.d/*.conf`
//! 中的 `<dir>` 与 `sans-serif` `<prefer>` 规则，无需动态链接 `libfontconfig`。

use std::collections::HashMap;
use std::sync::Mutex;

use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Fallback, Family, FontSystem, Metrics,
    PlatformFallback, Shaping, Weight, fontdb,
};
use swash::scale::{
    Render, ScaleContext, Source, StrikeWith,
    image::{Content as SwashContent, Image as SwashImage},
};
use swash::zeno::{Angle, Format, Transform, Vector};

mod discover;

#[cfg(test)]
mod tests;

use discover::{
    best_face_for, expand_tilde, face_covers_char, load_font_database, pick_default_cjk_family,
    pick_primary_family,
};
pub use discover::{default_chinese_font, list_chinese_fonts};

/// 默认目标字重（Regular = 400）。
/// Noto Sans CJK 等 CFF2 可变字体（`NotoSansCJK-VF.otf.ttc`）的默认轮廓母版是 Thin (100)，
/// 必须在 `swash` 光栅化时显式传入 `wght = 400` 才能得到清晰均衡的常规黑体笔画。
const DEFAULT_VF_WEIGHT: f32 = 400.0;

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

/// 光栅位图缓存上限（防止长期驻留进程缓存无限增长）
const MAX_GLYPH_CACHE: usize = 4_096;
/// 单字符字形覆盖结果缓存上限
const MAX_CHAR_COVERAGE_CACHE: usize = 8_192;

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
        if self.images.len() >= MAX_GLYPH_CACHE && !self.images.contains_key(&cache_key) {
            self.images.clear();
        }
        self.images.entry(cache_key).or_insert_with(|| {
            let font = font_system.get_font(cache_key.font_id, cache_key.font_weight)?;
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

/// 自定义字体回退顺序：将彩色 Emoji 字体置于 `DejaVu Sans` / `FreeSans` / `Noto Sans Symbols` 之前，
/// 避免 Ubuntu / Arch 等同时装有 DejaVu Sans 与 Noto Color Emoji 的系统把 `😂` / `👍` 渲染成单色线框。
struct EmojiFirstFallback;

impl Fallback for EmojiFirstFallback {
    fn common_fallback(&self) -> &[&'static str] {
        &[
            "Noto Sans",
            "Noto Color Emoji",
            "Apple Color Emoji",
            "Twemoji",
            "JoyPixels",
            "Segoe UI Emoji",
            "DejaVu Sans",
            "FreeSans",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
            "FreeMono",
            "Noto Sans Symbols",
            "Noto Sans Symbols2",
        ]
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        PlatformFallback.forbidden_fallback()
    }

    fn script_fallback(&self, script: unicode_script::Script, locale: &str) -> &[&'static str] {
        PlatformFallback.script_fallback(script, locale)
    }
}

struct FontState {
    font_system: FontSystem,
    glyph_cache: GlyphCache,
    /// 单字符覆盖结果缓存：避免每次按键对候选池 50~90 个词重复走 HarfBuzz 完整整形
    char_coverage: HashMap<char, bool>,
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

        let font_system = FontSystem::new_with_locale_and_db_and_fallback(
            "zh-CN".to_string(),
            db,
            EmojiFirstFallback,
        );
        let glyph_cache = GlyphCache::new();
        let font = Self {
            name,
            primary_family,
            match_weight,
            state: Mutex::new(FontState {
                font_system,
                glyph_cache,
                char_coverage: HashMap::new(),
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

    /// 整段文本（含 ZWJ 组合 Emoji、生僻字等）能否完整整形出有效字形（不含 `.notdef` 缺字框）。
    /// 对不含复杂组合序列（ZWJ / 变体选择符 / 肤色修饰符 / 区域指示符 / 组合附标）的常见中英文串，
    /// 走单字符 `char_coverage` O(1) 缓存，大幅降低每次按键过滤候选池的 CPU 开销。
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
        let attrs = self.attrs();
        if !needs_cluster_shaping(&visible) {
            for ch in visible.chars() {
                if let Some(&ok) = state.char_coverage.get(&ch) {
                    if !ok {
                        return false;
                    }
                    continue;
                }
                let mut buf = [0u8; 4];
                let ok = shape_is_covered(&mut state.font_system, ch.encode_utf8(&mut buf), &attrs);
                if state.char_coverage.len() >= MAX_CHAR_COVERAGE_CACHE {
                    state.char_coverage.clear();
                }
                state.char_coverage.insert(ch, ok);
                if !ok {
                    return false;
                }
            }
            return true;
        }
        shape_is_covered(&mut state.font_system, &visible, &attrs)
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
        buffer.set_size(None, None);
        buffer.set_text(text, &self.attrs(), Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut state.font_system, false);
        buffer.layout_runs().next().map_or(0.0, |run| run.line_w)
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
            ..
        } = &mut *state;

        let mut buffer = Buffer::new(font_system, Metrics::new(size, size * 1.4));
        buffer.set_size(None, None);
        buffer.set_text(text, &self.attrs(), Shaping::Advanced, None);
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

fn shape_is_covered(font_system: &mut FontSystem, text: &str, attrs: &Attrs<'_>) -> bool {
    let mut buffer = Buffer::new(font_system, Metrics::new(20.0, 28.0));
    buffer.set_size(None, None);
    buffer.set_text(text, attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let mut covered = vec![false; text.len()];
    let mut glyph_count = 0usize;
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            if glyph.glyph_id == 0 {
                return false;
            }
            let start = glyph.start.min(text.len());
            let end = glyph.end.min(text.len());
            for slot in &mut covered[start..end] {
                *slot = true;
            }
            glyph_count += 1;
        }
    }
    glyph_count > 0 && covered.into_iter().all(|ok| ok)
}

/// 判断文本是否包含需要整串整形的组合序列（ZWJ 表情、变体选择符、肤色修饰、国旗区域码、组合附标）
fn needs_cluster_shaping(text: &str) -> bool {
    text.chars().any(|ch| {
        let cp = ch as u32;
        cp == 0x200D
            || cp == 0x20E3
            || is_variation_selector(ch)
            || matches!(
                cp,
                0x0300..=0x036F | 0x1F1E6..=0x1F1FF | 0x1F3FB..=0x1F3FF
            )
    })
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
