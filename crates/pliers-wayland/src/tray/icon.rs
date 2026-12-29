//! 托盘单色文字图标渲染（22/33/44px，浅色/深色两套配色）及 BGRA → SNI ARGB 转换。

use ksni::Icon;
use pliers_engine::skin::SystemColorScheme;

use super::{CHINESE, ENGLISH};

/// 浅色状态栏前景：深墨色字 + 柔和浅描边
const LIGHT_INK: [u8; 4] = [0x1F, 0x23, 0x28, 0xFF];
const LIGHT_OUTLINE: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x70];

/// 深色状态栏前景：柔白字 + 半透明深描边
const DARK_INK: [u8; 4] = [0xEC, 0xEC, 0xF0, 0xFF];
const DARK_OUTLINE: [u8; 4] = [0x00, 0x00, 0x00, 0x90];

/// 一组单色图标（1x / 1.5x / 2x）
pub(super) struct GlyphSet {
    pub(super) unknown: Vec<Icon>,
    pub(super) chinese: Vec<Icon>,
    pub(super) english: Vec<Icon>,
}

impl GlyphSet {
    pub(super) fn for_mode(&self, mode: u8) -> &[Icon] {
        match mode {
            CHINESE => &self.chinese,
            ENGLISH => &self.english,
            _ => &self.unknown,
        }
    }
}

/// 浅色/深色两套托盘图标，随系统配色自动切换
pub(super) struct Icons {
    pub(super) light: GlyphSet,
    pub(super) dark: GlyphSet,
}

impl Icons {
    pub(super) fn for_state(&self, mode: u8, system_theme: SystemColorScheme) -> &[Icon] {
        match system_theme {
            SystemColorScheme::Light => self.light.for_mode(mode),
            SystemColorScheme::Dark => self.dark.for_mode(mode),
        }
    }
}

pub(super) fn render_icons() -> Icons {
    let painter = pliers_popup::Painter::new();
    Icons {
        light: GlyphSet {
            unknown: glyphs(&painter, "?", LIGHT_INK, LIGHT_OUTLINE),
            chinese: glyphs(&painter, "中", LIGHT_INK, LIGHT_OUTLINE),
            english: glyphs(&painter, "英", LIGHT_INK, LIGHT_OUTLINE),
        },
        dark: GlyphSet {
            unknown: glyphs(&painter, "?", DARK_INK, DARK_OUTLINE),
            chinese: glyphs(&painter, "中", DARK_INK, DARK_OUTLINE),
            english: glyphs(&painter, "英", DARK_INK, DARK_OUTLINE),
        },
    }
}

/// 同一套图标画 22px / 33px / 44px 三份，托盘按自己的尺寸挑。
/// 透明底、不填背景色 —— 仅文字与轻微描边，浅色/深色状态栏各用一套配色。
fn glyphs(
    painter: &pliers_popup::Painter,
    text: &str,
    ink: [u8; 4],
    outline: [u8; 4],
) -> Vec<Icon> {
    // 22 = 1x，33 = 1.5x，44 = 2x。给 1.5x 屏一张整数倍的图，避免被缩放糊掉
    [22, 33, 44]
        .into_iter()
        .map(|size| to_icon(&painter.render_glyph_styled(text, size, ink, outline)))
        .collect()
}

/// 候选框那套 BGRA **预乘** → SNI 要的 ARGB（网络字节序、非预乘）
pub(super) fn to_icon(image: &pliers_popup::Image) -> Icon {
    let mut data = Vec::with_capacity(image.pixels.len());
    for pixel in image.pixels.as_chunks::<4>().0 {
        let (b, g, r, a) = (pixel[0], pixel[1], pixel[2], pixel[3]);
        let un = |channel: u8| -> u8 {
            if a == 0 {
                0
            } else {
                ((channel as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8
            }
        };
        data.extend_from_slice(&[a, un(r), un(g), un(b)]);
    }
    Icon {
        width: image.width,
        height: image.height,
        data,
    }
}
