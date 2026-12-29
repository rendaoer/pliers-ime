//! 候选框横向 / 竖向排版、高亮胶囊与背景框绘制。

use pliers_engine::skin::SkinColors;

use crate::font::{Raster, ink_bounds};
use crate::paint::Canvas;
use crate::{HEIGHT, INDEX_GAP, ITEM_INSET, Image, MAX_CHARS, PAGE_GAP, Painter};

impl Painter {
    /// 横排绘制（可选顶部预编辑编码栏）
    pub(crate) fn draw_horizontal(
        &self,
        items: Vec<Item>,
        page: Option<(usize, usize)>,
        preedit_info: Option<(&str, usize)>,
        scale: f32,
    ) -> Image {
        let px = |logical: f32| logical * scale;
        if items.is_empty() {
            return Image {
                width: 0,
                height: 0,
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

        let page_rasters = page.map(|(page, pages)| {
            self.rasterize(&format!("{}/{}", page + 1, pages), index_size, scale)
        });
        let page_width = page_rasters
            .as_ref()
            .map_or(0.0, |(_, width)| width + (PAGE_GAP + 4.0) * scale);

        let preedit_font_size = (self.skin.font_size * 0.78).max(11.0);
        let preedit_rasters = preedit_info.map(|(text, cursor_byte)| {
            let trimmed: String = text.chars().take(MAX_CHARS * 2).collect();
            let clamped = cursor_byte.min(trimmed.len());
            let prefix = trimmed.get(..clamped).unwrap_or(&trimmed);
            let (_, caret_x) = self.rasterize(prefix, preedit_font_size, scale);
            let (rasters, width) = self.rasterize(&trimmed, preedit_font_size, scale);
            (rasters, width, caret_x, clamped < trimmed.len())
        });
        let header_h = if preedit_rasters.is_some() {
            px((self.skin.font_size * 0.78 + 10.0).max(22.0)).round()
        } else {
            0.0
        };

        // 默认字号 19.0 时行高恰好是 HEIGHT (42.0)，保持像素级兼容
        let row_logical_h = (self.skin.font_size + 23.0).max(HEIGHT);
        let row_h = px(row_logical_h).round();
        let height = header_h + row_h;

        let items_width: f32 = px(2.0 * pad)
            + items.iter().map(|item| item.width).sum::<f32>()
            + px(gap) * (items.len() - 1) as f32
            + page_width;
        let preedit_min_width = preedit_rasters
            .as_ref()
            .map_or(0.0, |(_, w, _, _)| px(2.0 * pad) + w + px(8.0));
        let width = items_width.max(preedit_min_width);

        let top = items.iter().map(|item| item.ink.0).fold(f32::MAX, f32::min);
        let bottom = items.iter().map(|item| item.ink.1).fold(f32::MIN, f32::max);
        let baseline = header_h + (row_h - (bottom - top)) / 2.0 - top;

        let scale_i = scale as i32;
        let align = |v: f32| (v / scale).ceil() as i32 * scale_i;
        let canvas_width = align(width);
        let canvas_height = align(height);
        let mut canvas = Canvas::new(canvas_width, canvas_height);
        draw_frame(
            &mut canvas,
            canvas_width,
            canvas_height,
            px(radius),
            px(border_width),
            colors,
        );

        if let Some((rasters, _, caret_x, in_middle)) = &preedit_rasters {
            let (ptop, pbottom) = ink_bounds(rasters);
            let pbaseline = (header_h - (pbottom - ptop)) / 2.0 - ptop + px(1.0);
            canvas.glyphs(rasters, px(pad + 6.0), pbaseline, colors.preedit);
            if *in_middle {
                let caret_h = (header_h - px(8.0)).max(px(10.0));
                let caret_y = (header_h - caret_h) / 2.0;
                canvas.round_rect(
                    px(pad + 6.0) + *caret_x,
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
                px(pad + 2.0),
                header_h,
                canvas_width as f32 - px(2.0 * (pad + 2.0)),
                px(1.0),
                divider,
            );
        }

        let mut x = px(pad);
        for item in &items {
            if item.selected {
                draw_selected_pill(
                    &mut canvas,
                    x,
                    header_h + px(ITEM_INSET),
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
            let pbaseline = header_h + (row_h - (pbottom - ptop)) / 2.0 - ptop;
            canvas.glyphs(
                rasters,
                width - px(pad + 4.0) - raster_width,
                pbaseline,
                colors.dim,
            );
        }

        Image {
            width: canvas.width,
            height: canvas.height,
            pixels: canvas.into_bgra(),
        }
    }

    /// 竖排绘制：候选逐行排布，选中项高亮条铺满整行；顶部按需显示编码与页码
    pub(crate) fn draw_vertical(
        &self,
        items: Vec<Item>,
        page: Option<(usize, usize)>,
        preedit_info: Option<(&str, usize)>,
        scale: f32,
    ) -> Image {
        let px = |logical: f32| logical * scale;
        if items.is_empty() {
            return Image {
                width: 0,
                height: 0,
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

        let page_rasters = page.map(|(page, pages)| {
            self.rasterize(&format!("{}/{}", page + 1, pages), index_size, scale)
        });
        let preedit_font_size = (self.skin.font_size * 0.78).max(11.0);
        let preedit_rasters = preedit_info.map(|(text, cursor_byte)| {
            let trimmed: String = text.chars().take(MAX_CHARS * 2).collect();
            let clamped = cursor_byte.min(trimmed.len());
            let prefix = trimmed.get(..clamped).unwrap_or(&trimmed);
            let (_, caret_x) = self.rasterize(prefix, preedit_font_size, scale);
            let (rasters, width) = self.rasterize(&trimmed, preedit_font_size, scale);
            (rasters, width, caret_x, clamped < trimmed.len())
        });

        let has_header = preedit_rasters.is_some() || page_rasters.is_some();
        let header_h = if has_header {
            px((self.skin.font_size * 0.78 + 12.0).max(24.0)).round()
        } else {
            0.0
        };
        let header_gap = if has_header { px(6.0).round() } else { 0.0 };

        let row_h = px((self.skin.font_size + 14.0).max(30.0)).round();
        let max_item_w = items.iter().map(|i| i.width).fold(0.0f32, f32::max);
        let header_w = preedit_rasters.as_ref().map_or(0.0, |(_, w, _, _)| *w)
            + page_rasters.as_ref().map_or(0.0, |(_, w)| *w + px(14.0));
        let inner_w = max_item_w.max(header_w).max(px(140.0));
        let width = px(2.0 * pad) + inner_w;
        let height = px(2.0 * pad)
            + header_h
            + header_gap
            + row_h * items.len() as f32
            + px(gap) * items.len().saturating_sub(1) as f32;

        let scale_i = scale as i32;
        let align = |v: f32| (v / scale).ceil() as i32 * scale_i;
        let canvas_width = align(width);
        let canvas_height = align(height);
        let mut canvas = Canvas::new(canvas_width, canvas_height);
        draw_frame(
            &mut canvas,
            canvas_width,
            canvas_height,
            px(radius),
            px(border_width),
            colors,
        );

        let mut y = px(pad);
        if has_header {
            if let Some((rasters, _, caret_x, in_middle)) = &preedit_rasters {
                let (ptop, pbottom) = ink_bounds(rasters);
                let pbaseline = y + (header_h - (pbottom - ptop)) / 2.0 - ptop;
                canvas.glyphs(rasters, px(pad + 6.0), pbaseline, colors.preedit);
                if *in_middle {
                    let caret_h = (header_h - px(8.0)).max(px(10.0));
                    let caret_y = y + (header_h - caret_h) / 2.0;
                    canvas.round_rect(
                        px(pad + 6.0) + *caret_x,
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
                    canvas_width as f32 - px(pad + 6.0) - pw,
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
                px(pad + 2.0),
                y + header_h + px(1.0),
                canvas_width as f32 - px(2.0 * (pad + 2.0)),
                px(1.0),
                divider,
            );
            y += header_h + header_gap;
        }

        let x = px(pad);
        let row_w = canvas_width as f32 - px(2.0 * pad);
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
            pixels: canvas.into_bgra(),
        }
    }

    /// 排一个候选：`[序号] [词]`。`number` 给空串就是不带序号（模式提示用）
    pub(crate) fn item(&self, number: &str, text: &str, selected: bool, scale: f32) -> Item {
        let text: String = text.chars().take(MAX_CHARS).collect();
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

/// 绘制外框描边 + 背景底色（精确 SDF 互补环带，避免半透明底叠画发灰）
fn draw_frame(
    canvas: &mut Canvas,
    width: i32,
    height: i32,
    radius: f32,
    edge: f32,
    colors: SkinColors,
) {
    canvas.round_rect_framed(
        0.0,
        0.0,
        width as f32,
        height as f32,
        radius,
        edge,
        colors.bg,
        colors.border,
    );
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
