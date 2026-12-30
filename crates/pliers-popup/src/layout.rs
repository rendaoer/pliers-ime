//! 候选框横向 / 竖向排版、高亮胶囊、可选柔和阴影与背景框绘制。

use pliers_engine::skin::SkinColors;

use crate::font::{Raster, ink_bounds};
use crate::paint::Canvas;
use crate::{HEIGHT, INDEX_GAP, ITEM_INSET, Image, MAX_CHARS, PAGE_GAP, Painter};

/// 顶部预编辑编码栏的输入信息
pub(crate) struct PreeditHeader<'a> {
    pub text: &'a str,
    pub cursor_byte: usize,
    /// 可选解码拼音提示（如双拼 `ni hc` 旁边的 `ni hao`）
    pub hint: Option<&'a str>,
}

/// 阴影边距（逻辑像素，仅在 `skin.shadow = true` 时启用）
struct ShadowMargins {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl ShadowMargins {
    fn for_skin(shadow: bool) -> Self {
        if shadow {
            Self {
                left: 8.0,
                top: 4.0,
                right: 8.0,
                bottom: 12.0,
            }
        } else {
            Self {
                left: 0.0,
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
            }
        }
    }
}

struct PreeditRender {
    rasters: Vec<Raster>,
    width: f32,
    caret_x: f32,
    in_middle: bool,
    hint_rasters: Vec<Raster>,
    hint_width: f32,
}

impl PreeditRender {
    fn total_width(&self) -> f32 {
        self.width + self.hint_width
    }
}

/// 计算逻辑像素与物理像素尺寸：整数倍缩放与原先保持像素级一致，分数缩放按四舍五入物理像素对齐
fn canvas_dims(physical_w: f32, physical_h: f32, scale: f32) -> (i32, i32, i32, i32) {
    let logical_w = (physical_w / scale).ceil().max(1.0) as i32;
    let logical_h = (physical_h / scale).ceil().max(1.0) as i32;
    let is_int_scale = (scale - scale.round()).abs() < 1e-4;
    let (cw, ch) = if is_int_scale {
        let s = scale.round() as i32;
        (logical_w * s, logical_h * s)
    } else {
        (
            (logical_w as f32 * scale).round().max(1.0) as i32,
            (logical_h as f32 * scale).round().max(1.0) as i32,
        )
    };
    (cw, ch, logical_w, logical_h)
}

impl Painter {
    fn prepare_preedit(&self, info: PreeditHeader<'_>, scale: f32) -> PreeditRender {
        let preedit_font_size = (self.skin.font_size * 0.78).max(11.0);
        let trimmed: String = info.text.chars().take(MAX_CHARS * 2).collect();
        let clamped = info.cursor_byte.min(trimmed.len());
        let prefix = trimmed.get(..clamped).unwrap_or(&trimmed);
        let (_, caret_x) = self.rasterize(prefix, preedit_font_size, scale);
        let (rasters, width) = self.rasterize(&trimmed, preedit_font_size, scale);

        let (hint_rasters, hint_width) = match info.hint {
            Some(hint) if !hint.is_empty() => {
                let hint_text = format!("  ·  {}", truncate_with_ellipsis(hint, MAX_CHARS * 2));
                self.rasterize(&hint_text, (preedit_font_size * 0.92).max(10.0), scale)
            }
            _ => (Vec::new(), 0.0),
        };
        PreeditRender {
            rasters,
            width,
            caret_x,
            in_middle: clamped < trimmed.len(),
            hint_rasters,
            hint_width,
        }
    }

    /// 横排绘制（可选顶部预编辑编码栏与柔和阴影）
    pub(crate) fn draw_horizontal(
        &self,
        items: Vec<Item>,
        page: Option<(usize, usize)>,
        preedit_info: Option<PreeditHeader<'_>>,
        scale: f32,
    ) -> Image {
        let px = |logical: f32| logical * scale;
        if items.is_empty() {
            return Image {
                width: 0,
                height: 0,
                logical_width: 0,
                logical_height: 0,
                pixels: Vec::new(),
            };
        }

        let colors = self.skin.colors;
        let pad = self.skin.padding;
        let item_pad = self.skin.item_padding;
        let gap = self.skin.gap;
        let radius = self.skin.radius;
        let item_radius = self.skin.item_radius;
        let border_width = self.skin.border_width;
        let index_size = self.skin.index_size;
        let margins = ShadowMargins::for_skin(self.skin.shadow);

        let page_rasters = page.map(|(page, pages)| {
            self.rasterize(&format!("{}/{}", page + 1, pages), index_size, scale)
        });
        let page_width = page_rasters
            .as_ref()
            .map_or(0.0, |(_, width)| width + (PAGE_GAP + 4.0) * scale);

        let preedit_render = preedit_info.map(|info| self.prepare_preedit(info, scale));
        let header_h = if preedit_render.is_some() {
            px((self.skin.font_size * 0.78 + 10.0).max(22.0)).round()
        } else {
            0.0
        };

        // 默认字号 19.0 时行高恰好是 HEIGHT (42.0)，保持像素级兼容
        let row_logical_h = (self.skin.font_size + 23.0).max(HEIGHT);
        let row_h = px(row_logical_h).round();
        let box_h = header_h + row_h;

        let items_width: f32 = px(2.0 * pad)
            + items.iter().map(|item| item.width).sum::<f32>()
            + px(gap) * (items.len() - 1) as f32
            + page_width;
        let preedit_min_width = preedit_render
            .as_ref()
            .map_or(0.0, |p| px(2.0 * pad) + p.total_width() + px(12.0));
        let box_w = items_width.max(preedit_min_width);

        let ox = px(margins.left);
        let oy = px(margins.top);
        let total_w = box_w + px(margins.left + margins.right);
        let total_h = box_h + px(margins.top + margins.bottom);

        let top = items.iter().map(|item| item.ink.0).fold(f32::MAX, f32::min);
        let bottom = items.iter().map(|item| item.ink.1).fold(f32::MIN, f32::max);
        let baseline = oy + header_h + (row_h - (bottom - top)) / 2.0 - top;

        let (canvas_width, canvas_height, logical_width, logical_height) =
            canvas_dims(total_w, total_h, scale);
        let frame_w = canvas_width as f32 - px(margins.left + margins.right);
        let frame_h = canvas_height as f32 - px(margins.top + margins.bottom);
        let mut canvas = Canvas::new(canvas_width, canvas_height);

        if self.skin.shadow {
            draw_shadow(
                &mut canvas,
                ox,
                oy,
                frame_w,
                frame_h,
                px(radius),
                scale,
                colors,
            );
        }
        draw_frame(
            &mut canvas,
            ox,
            oy,
            frame_w,
            frame_h,
            px(radius),
            px(border_width),
            colors,
        );

        if let Some(p) = &preedit_render {
            let (ptop, pbottom) = ink_bounds(&p.rasters);
            let pbaseline = oy + (header_h - (pbottom - ptop)) / 2.0 - ptop + px(1.0);
            let px0 = ox + px(pad + 6.0);
            canvas.glyphs(&p.rasters, px0, pbaseline, colors.preedit);
            if !p.hint_rasters.is_empty() {
                canvas.glyphs(&p.hint_rasters, px0 + p.width, pbaseline, colors.dim);
            }
            if p.in_middle {
                let caret_h = (header_h - px(8.0)).max(px(10.0));
                let caret_y = oy + (header_h - caret_h) / 2.0;
                canvas.round_rect(
                    px0 + p.caret_x,
                    caret_y,
                    px(1.5),
                    caret_h,
                    px(0.5),
                    colors.preedit,
                );
            }
            // 编码栏与候选行之间加一条极淡分割线
            let divider = [
                colors.border[0],
                colors.border[1],
                colors.border[2],
                (colors.border[3] as f32 * 0.55) as u8,
            ];
            canvas.hline(
                ox + px(pad + 2.0),
                oy + header_h,
                frame_w - px(2.0 * (pad + 2.0)),
                px(1.0),
                divider,
            );
        }

        let mut x = ox + px(pad);
        for item in &items {
            if item.selected {
                draw_selected_pill(
                    &mut canvas,
                    x,
                    oy + header_h + px(ITEM_INSET),
                    item.width,
                    row_h - px(2.0 * ITEM_INSET),
                    px(item_radius),
                    px(1.0),
                    colors,
                );
            }
            canvas.glyphs(
                &item.index,
                x + px(item_pad),
                baseline,
                if item.selected {
                    colors.sel_dim
                } else {
                    colors.dim
                },
            );
            let text_x = x
                + px(item_pad)
                + item.index_width
                + if item.index_width > 0.0 {
                    px(INDEX_GAP)
                } else {
                    0.0
                };
            canvas.glyphs(
                &item.text,
                text_x,
                baseline,
                if item.selected {
                    colors.sel_fg
                } else {
                    colors.fg
                },
            );
            x += item.width + px(gap);
        }

        if let Some((rasters, raster_width)) = &page_rasters {
            let (ptop, pbottom) = ink_bounds(rasters);
            let pbaseline = oy + header_h + (row_h - (pbottom - ptop)) / 2.0 - ptop;
            canvas.glyphs(
                rasters,
                ox + frame_w - px(pad + 4.0) - raster_width,
                pbaseline,
                colors.dim,
            );
        }

        Image {
            width: canvas.width,
            height: canvas.height,
            logical_width,
            logical_height,
            pixels: canvas.into_bgra(),
        }
    }

    /// 竖排绘制：候选逐行排布，选中项高亮条铺满整行；顶部按需显示编码与页码
    pub(crate) fn draw_vertical(
        &self,
        items: Vec<Item>,
        page: Option<(usize, usize)>,
        preedit_info: Option<PreeditHeader<'_>>,
        scale: f32,
    ) -> Image {
        let px = |logical: f32| logical * scale;
        if items.is_empty() {
            return Image {
                width: 0,
                height: 0,
                logical_width: 0,
                logical_height: 0,
                pixels: Vec::new(),
            };
        }

        let colors = self.skin.colors;
        let pad = self.skin.padding;
        let item_pad = self.skin.item_padding;
        let gap = (self.skin.gap * 0.5).max(2.0);
        let radius = self.skin.radius;
        let item_radius = self.skin.item_radius;
        let border_width = self.skin.border_width;
        let index_size = self.skin.index_size;
        let margins = ShadowMargins::for_skin(self.skin.shadow);

        let page_rasters = page.map(|(page, pages)| {
            self.rasterize(&format!("{}/{}", page + 1, pages), index_size, scale)
        });
        let preedit_render = preedit_info.map(|info| self.prepare_preedit(info, scale));

        let has_header = preedit_render.is_some() || page_rasters.is_some();
        let header_h = if has_header {
            px((self.skin.font_size * 0.78 + 12.0).max(24.0)).round()
        } else {
            0.0
        };
        let header_gap = if has_header { px(6.0).round() } else { 0.0 };

        let row_h = px((self.skin.font_size + 14.0).max(30.0)).round();
        let max_item_w = items.iter().map(|i| i.width).fold(0.0f32, f32::max);
        let header_w = preedit_render
            .as_ref()
            .map_or(0.0, |p| p.total_width() + px(12.0))
            + page_rasters.as_ref().map_or(0.0, |(_, w)| *w + px(14.0));
        let inner_w = max_item_w.max(header_w).max(px(140.0));
        let box_w = px(2.0 * pad) + inner_w;
        let box_h = px(2.0 * pad)
            + header_h
            + header_gap
            + row_h * items.len() as f32
            + px(gap) * items.len().saturating_sub(1) as f32;

        let ox = px(margins.left);
        let oy = px(margins.top);
        let total_w = box_w + px(margins.left + margins.right);
        let total_h = box_h + px(margins.top + margins.bottom);

        let (canvas_width, canvas_height, logical_width, logical_height) =
            canvas_dims(total_w, total_h, scale);
        let frame_w = canvas_width as f32 - px(margins.left + margins.right);
        let frame_h = canvas_height as f32 - px(margins.top + margins.bottom);
        let mut canvas = Canvas::new(canvas_width, canvas_height);

        if self.skin.shadow {
            draw_shadow(
                &mut canvas,
                ox,
                oy,
                frame_w,
                frame_h,
                px(radius),
                scale,
                colors,
            );
        }
        draw_frame(
            &mut canvas,
            ox,
            oy,
            frame_w,
            frame_h,
            px(radius),
            px(border_width),
            colors,
        );

        let mut y = oy + px(pad);
        if has_header {
            if let Some(p) = &preedit_render {
                let (ptop, pbottom) = ink_bounds(&p.rasters);
                let pbaseline = y + (header_h - (pbottom - ptop)) / 2.0 - ptop;
                let px0 = ox + px(pad + 6.0);
                canvas.glyphs(&p.rasters, px0, pbaseline, colors.preedit);
                if !p.hint_rasters.is_empty() {
                    canvas.glyphs(&p.hint_rasters, px0 + p.width, pbaseline, colors.dim);
                }
                if p.in_middle {
                    let caret_h = (header_h - px(8.0)).max(px(10.0));
                    let caret_y = y + (header_h - caret_h) / 2.0;
                    canvas.round_rect(
                        px0 + p.caret_x,
                        caret_y,
                        px(1.5),
                        caret_h,
                        px(0.5),
                        colors.preedit,
                    );
                }
            }
            if let Some((rasters, pw)) = &page_rasters {
                let (ptop, pbottom) = ink_bounds(rasters);
                let pbaseline = y + (header_h - (pbottom - ptop)) / 2.0 - ptop;
                canvas.glyphs(
                    rasters,
                    ox + frame_w - px(pad + 6.0) - pw,
                    pbaseline,
                    colors.dim,
                );
            }
            let divider = [
                colors.border[0],
                colors.border[1],
                colors.border[2],
                (colors.border[3] as f32 * 0.55) as u8,
            ];
            canvas.hline(
                ox + px(pad + 2.0),
                y + header_h + px(1.0),
                frame_w - px(2.0 * (pad + 2.0)),
                px(1.0),
                divider,
            );
            y += header_h + header_gap;
        }

        let x = ox + px(pad);
        let row_w = frame_w - px(2.0 * pad);
        for item in &items {
            if item.selected {
                draw_selected_pill(
                    &mut canvas,
                    x,
                    y,
                    row_w,
                    row_h,
                    px(item_radius),
                    px(1.0),
                    colors,
                );
            }
            let baseline = y + (row_h - (item.ink.1 - item.ink.0)) / 2.0 - item.ink.0;
            canvas.glyphs(
                &item.index,
                x + px(item_pad),
                baseline,
                if item.selected {
                    colors.sel_dim
                } else {
                    colors.dim
                },
            );
            let text_x = x
                + px(item_pad)
                + item.index_width
                + if item.index_width > 0.0 {
                    px(INDEX_GAP)
                } else {
                    0.0
                };
            canvas.glyphs(
                &item.text,
                text_x,
                baseline,
                if item.selected {
                    colors.sel_fg
                } else {
                    colors.fg
                },
            );
            y += row_h + px(gap);
        }

        Image {
            width: canvas.width,
            height: canvas.height,
            logical_width,
            logical_height,
            pixels: canvas.into_bgra(),
        }
    }

    /// 排一个候选：`[序号] [词]`。`number` 给空串就是不带序号（模式提示用）
    pub(crate) fn item(&self, number: &str, text: &str, selected: bool, scale: f32) -> Item {
        let text = truncate_with_ellipsis(text, MAX_CHARS);
        let (number_rasters, number_width) = self.rasterize(number, self.skin.index_size, scale);
        let (text_rasters, text_width) = self.rasterize(&text, self.skin.font_size, scale);
        let gap = if number.is_empty() {
            0.0
        } else {
            INDEX_GAP * scale
        };
        let width = 2.0 * self.skin.item_padding * scale + number_width + gap + text_width;
        let ink = union(ink_bounds(&number_rasters), ink_bounds(&text_rasters));
        Item {
            index: number_rasters,
            text: text_rasters,
            index_width: number_width,
            width,
            ink,
            selected,
        }
    }

    /// 光栅化一小段字，返回 `(每个字的灰度/彩色图, 这段字多宽)`
    fn rasterize(&self, text: &str, size: f32, scale: f32) -> (Vec<Raster>, f32) {
        match &self.font {
            Some(font) => font.rasterize(text, size * scale),
            None => (Vec::new(), estimate_width(text, size * scale)),
        }
    }
}

/// 超出最大字符数时截断并追加省略号 `…`
pub(crate) fn truncate_with_ellipsis(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

pub(crate) struct Item {
    /// 序号的光栅（x 相对本项左边）
    index: Vec<Raster>,
    /// 词的光栅（x 相对序号右边那段留白的起点）
    text: Vec<Raster>,
    index_width: f32,
    /// 整个候选占多宽
    width: f32,
    /// 字的墨迹范围，相对基线
    ink: (f32, f32),
    selected: bool,
}

fn union(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    (a.0.min(b.0), a.1.max(b.1))
}

/// 绘制多层克制柔阴影：无需额外模糊库，用 5 层渐隐扩散圆角矩形模拟原生桌面悬浮投影
#[allow(clippy::too_many_arguments)]
fn draw_shadow(
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    scale: f32,
    colors: SkinColors,
) {
    // 粗略区分浅色/深色主题：深色底需要略深一点的阴影才有层次，浅色底极轻柔即可
    let luma =
        (colors.bg[0] as u32 * 299 + colors.bg[1] as u32 * 587 + colors.bg[2] as u32 * 114) / 1000;
    let base_alpha: f32 = if luma > 128 { 1.0 } else { 1.65 };
    let layers: [(f32, f32, f32); 5] = [
        (6.0, 4.0, 6.0),
        (4.5, 3.2, 8.0),
        (3.0, 2.4, 10.0),
        (1.6, 1.5, 13.0),
        (0.5, 0.8, 16.0),
    ];
    for (spread, dy, alpha) in layers {
        let s = spread * scale;
        let a = (alpha * base_alpha).round().clamp(1.0, 64.0) as u8;
        canvas.round_rect(
            x - s,
            y + dy * scale - s * 0.5,
            width + 2.0 * s,
            height + 1.5 * s,
            radius + s * 0.6,
            [0x00, 0x00, 0x00, a],
        );
    }
}

/// 绘制外框描边 + 背景底色（精确 SDF 互补环带，避免半透明底叠画发灰）
#[allow(clippy::too_many_arguments)]
fn draw_frame(
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    edge: f32,
    colors: SkinColors,
) {
    canvas.round_rect_framed(x, y, width, height, radius, edge, colors.bg, colors.border);
}

/// 绘制选中项柔光胶囊：填充 `sel_bg`，并叠加极细腻的强调色微边框增强层次感
#[allow(clippy::too_many_arguments)]
fn draw_selected_pill(
    canvas: &mut Canvas,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    edge: f32,
    colors: SkinColors,
) {
    let subtle_border = [
        colors.sel_fg[0],
        colors.sel_fg[1],
        colors.sel_fg[2],
        0x26, // ~15% 透明度，让柔光胶囊边界精致而不突兀
    ];
    canvas.round_rect_framed(
        x,
        y,
        width,
        height,
        radius,
        edge,
        colors.sel_bg,
        subtle_border,
    );
}

/// 没有字体时的宽度估算
fn estimate_width(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|ch| if ch.is_ascii() { size * 0.55 } else { size })
        .sum()
}
