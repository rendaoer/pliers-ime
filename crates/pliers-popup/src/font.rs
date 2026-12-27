//! 基于 `cosmic-text` 的字体发现、HarfBuzz 整形与 `swash` 光栅化（含彩色 Emoji 与 ZWJ 组合表情）。
//!
//! 延续 NixOS 兼容策略：除 `fontdb::load_system_fonts()` 外，还解析 `/etc/fonts/conf.d/*.conf`
//! 中的 `<dir>` 标签补扫 `/nix/store` 字体目录，无需动态链接 `libfontconfig`。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent, Weight,
    fontdb,
};

/// 主选字体家族，越靠前越优先（覆盖主流 Linux 发行版的中文字体）
const FAMILIES: &[&str] = &[
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Source Han Sans SC",
    "Noto Sans CJK TC",
    "Noto Sans CJK HK",
    "Noto Sans CJK JP",
    "WenQuanYi Micro Hei",
    "Droid Sans Fallback",
    "Microsoft YaHei",
    "PingFang SC",
];

/// 家族名模糊提示（兜底挑选支持中文的字体）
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
    "sarasa",
    "lxgw",
    "droid sans fallback",
    "unifont",
];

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

struct FontState {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

/// 候选框字体引擎（封装 `cosmic-text` 的 `FontSystem` + `SwashCache`，线程安全）
pub struct Font {
    name: String,
    primary_family: String,
    state: Mutex<FontState>,
}

impl Font {
    /// 默认扫描系统字体（遵守 `PLIERS_FONT` 环境变量）
    #[cfg(test)]
    pub fn load() -> Option<Self> {
        Self::load_with(None)
    }

    /// 加载字体：优先 `PLIERS_FONT` 环境变量 → `preferred`（皮肤指定路径或家族名）→ 系统 CJK 字体
    pub fn load_with(preferred: Option<&str>) -> Option<Self> {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        for dir in extra_font_dirs() {
            db.load_fonts_dir(&dir);
        }

        // 若通过环境变量或皮肤指定了具体字体文件路径，也直接加载进 fontdb
        let env_font = std::env::var("PLIERS_FONT").ok();
        let override_spec = env_font
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| preferred.filter(|s| !s.trim().is_empty()));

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

        let (primary_family, name) = pick_primary_family(&db, preferred_family.as_deref())?;
        // 设为 fontdb 默认无衬线家族，确保 cosmic-text 默认回退链优先走中文字体
        db.set_sans_serif_family(&primary_family);

        let font_system = FontSystem::new_with_locale_and_db("zh-CN".to_string(), db);
        let swash_cache = SwashCache::new();
        let font = Self {
            name,
            primary_family,
            state: Mutex::new(FontState {
                font_system,
                swash_cache,
            }),
        };

        if !font.covers('你') {
            eprintln!(
                "pliers: 选中的字体没有中文字形（装个 noto-fonts-cjk，\
                 或者用 PLIERS_FONT=/path/to/font.ttc 指定一套）"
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
            .weight(Weight::NORMAL)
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
            swash_cache,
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
                let Some(image) = swash_cache.get_image(font_system, physical.cache_key) else {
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

fn pick_primary_family(
    db: &fontdb::Database,
    preferred: Option<&str>,
) -> Option<(String, String)> {
    // 1. 用户指定家族优先
    if let Some(family) = preferred
        && let Some(id) = best_face_for(db, family)
        && let Some(face) = db.face(id)
    {
        return Some((family.to_string(), face.post_script_name.clone()));
    }
    // 2. 内置 CJK 优先级列表
    for family in FAMILIES {
        if let Some(id) = best_face_for(db, family)
            && let Some(face) = db.face(id)
        {
            return Some(((*family).to_string(), face.post_script_name.clone()));
        }
    }
    // 3. 模糊匹配带 CJK 提示词的字体家族
    for face in db.faces() {
        if face.style != fontdb::Style::Normal {
            continue;
        }
        if let Some((fam, _)) = face.families.iter().find(|(f, _)| {
            let low = f.to_lowercase();
            CJK_HINTS.iter().any(|hint| low.contains(hint))
        }) {
            return Some((fam.clone(), face.post_script_name.clone()));
        }
    }
    // 4. 任意可用字体兜底
    db.faces().next().and_then(|face| {
        let fam = face.families.first()?.0.clone();
        Some((fam, face.post_script_name.clone()))
    })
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
        // 彩绘表情与 ZWJ 组合表情（安装 Noto Color Emoji 时应正常产出光栅）
        if font.covers_text("👍") {
            let rasters = font.glyphs("👍", 20.0);
            assert!(!rasters.is_empty());
        }
    }
}
