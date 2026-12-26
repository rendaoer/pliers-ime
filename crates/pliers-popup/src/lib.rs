//! 候选框的"内容"：找字体、排版、画像素、给共享内存。完全不碰 Wayland。
//!
//! 之所以把这层单独拆出来：**画什么**和**怎么贴到合成器上**是两件事。以后想换成
//! egui / Slint / tiny-skia 来画同一个框，只要还吐出同样格式的像素，协议那侧一行都不用改。
//!
//! 对外只有一个入口：[`Painter::render`] 把引擎给的 [`Preedit`] 变成一块
//! ARGB8888 像素（`wl_shm` 能直接用的那种），再加一个 [`shm_file`] 负责弄块内存。
//!
//! 想看画出来什么样、又不想开输入法：
//!
//! ```text
//! cargo run -p pliers-popup --example dump_popup        # 存成 PNG
//! ```

mod font;
mod paint;

use std::sync::Arc;

#[cfg(unix)]
use std::fs::File;
#[cfg(unix)]
use std::io;
#[cfg(unix)]
use std::os::unix::fs::FileExt;

// 候选框要显示的就是引擎给的那份组词状态，原样重导出一份，
// 免得用的人还得同时依赖 pliers-engine
pub use pliers_engine::Preedit;
pub use pliers_engine::skin::{PopupLayout, ResolvedSkin, SkinColors};

use font::{Font, Raster, ink_bounds};
use paint::Canvas;

// ---- 版面默认常量（逻辑像素；真正画的时候统一乘屏幕缩放）---------------------

/// 横排默认高度（当 font_size = 19 时正好是 42）
const HEIGHT: f32 = 42.0;
/// 整框左右留白（测试常量）
#[cfg(test)]
const PAD: f32 = 6.0;
/// 每个候选自己的左右留白（测试常量）
#[cfg(test)]
const ITEM_PAD: f32 = 10.0;
/// 序号和词之间的间隔
const INDEX_GAP: f32 = 6.0;
/// 候选和右下角 "2/9" 之间的间隔
const PAGE_GAP: f32 = 10.0;
/// 选中项"药丸"上下比整框缩进多少（与默认 padding=6、radius=12 形成同心圆角）
const ITEM_INSET: f32 = 5.0;
/// 最多显示几个候选
const MAX_ITEMS: usize = 9;
/// 单个候选最多画几个字（防止某个词特别长把框撑爆）
const MAX_CHARS: usize = 24;

// ---- 配色主题（直通 alpha，画的时候才预乘）----------------------------------
// 字节序是 R G B A，跟像素里的 B G R A 不一样，paint 模块负责倒过来

/// 候选框配色主题（所有颜色均为直通 RGBA）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub name: &'static str,
    /// 框底
    pub bg: [u8; 4],
    /// 普通候选字
    pub fg: [u8; 4],
    /// 普通序号和页码
    pub dim: [u8; 4],
    /// 选中项背景
    pub sel_bg: [u8; 4],
    /// 选中项字
    pub sel_fg: [u8; 4],
    /// 选中项序号
    pub sel_dim: [u8; 4],
    /// 框的描边
    pub border: [u8; 4],
}

impl Default for Theme {
    fn default() -> Self {
        Self::light()
    }
}

impl Theme {
    const fn from_skin_colors(name: &'static str, c: SkinColors) -> Self {
        Self {
            name,
            bg: c.bg,
            fg: c.fg,
            dim: c.dim,
            sel_bg: c.sel_bg,
            sel_fg: c.sel_fg,
            sel_dim: c.sel_dim,
            border: c.border,
        }
    }

    /// 静谧深色：深石墨底 + 星蓝微光胶囊
    pub const fn dark() -> Self {
        Self::from_skin_colors("dark", SkinColors::dark())
    }

    /// 清透浅色：柔白底 + 淡冰蓝微光胶囊
    pub const fn light() -> Self {
        Self::from_skin_colors("light", SkinColors::light())
    }

    /// Catppuccin Mocha
    pub const fn catppuccin_mocha() -> Self {
        Self::from_skin_colors("catppuccin-mocha", SkinColors::catppuccin_mocha())
    }

    /// Catppuccin Latte
    pub const fn catppuccin_latte() -> Self {
        Self::from_skin_colors("catppuccin-latte", SkinColors::catppuccin_latte())
    }

    /// Nord
    pub const fn nord() -> Self {
        Self::from_skin_colors("nord", SkinColors::nord())
    }

    /// Tokyo Night
    pub const fn tokyo_night() -> Self {
        Self::from_skin_colors("tokyo-night", SkinColors::tokyo_night())
    }

    /// Gruvbox Dark
    pub const fn gruvbox_dark() -> Self {
        Self::from_skin_colors("gruvbox-dark", SkinColors::gruvbox_dark())
    }

    /// 按名字找主题（忽略大小写）；不认识的名字返回 `None`
    pub fn by_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Self::dark()),
            "light" => Some(Self::light()),
            "catppuccin-mocha" => Some(Self::catppuccin_mocha()),
            "catppuccin-latte" => Some(Self::catppuccin_latte()),
            "nord" => Some(Self::nord()),
            "tokyo-night" => Some(Self::tokyo_night()),
            "gruvbox-dark" => Some(Self::gruvbox_dark()),
            _ => None,
        }
    }

    /// 按名字找主题，找不到则回退到默认浅色
    pub fn from_name(name: &str) -> Self {
        Self::by_name(name).unwrap_or_else(Self::light)
    }
}

/// 一帧画好的候选框，`pixels` 就是 `wl_shm` 里要的那块字节
pub struct Image {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}

impl Image {
    /// 每行多少字节（ARGB8888 = 每像素 4 字节）
    pub fn stride(&self) -> i32 {
        self.width * 4
    }
}

/// 画候选框的东西：一套字体 + 一套皮肤规格（配色 + 布局 + 尺寸），画一帧用一次
pub struct Painter {
    font: Option<Arc<Font>>,
    theme: Theme,
    skin: ResolvedSkin,
}

impl Default for Painter {
    fn default() -> Self {
        Self::new()
    }
}

impl Painter {
    /// 找字体要扫一遍系统字体目录（本机 30ms 左右），所以整个进程只做一次
    pub fn new() -> Self {
        Self::from_skin(ResolvedSkin::default())
    }

    /// 按已解析皮肤构建 Painter（支持自定义字体、配色、横/竖排布局与尺寸）
    pub fn from_skin(skin: ResolvedSkin) -> Self {
        let font = Font::load_with(skin.font.as_deref()).map(Arc::new);
        if std::env::var_os("PLIERS_DEBUG").is_some() {
            match &font {
                Some(font) => eprintln!(
                    "pliers: 候选框字体 = {}（汉字{}）",
                    font.name(),
                    if font.covers('你') {
                        "有"
                    } else {
                        "没有！"
                    }
                ),
                None => eprintln!("pliers: 没找到字体，候选框只能画个空框"),
            }
        }
        let theme = theme_from_skin(&skin);
        Self { font, theme, skin }
    }

    /// 应用新皮肤（若字体项发生变化会自动重新加载字体）
    pub fn apply_skin(&mut self, skin: ResolvedSkin) {
        if self.skin.font != skin.font {
            self.font = Font::load_with(skin.font.as_deref()).map(Arc::new);
        }
        self.theme = theme_from_skin(&skin);
        self.skin = skin;
    }

    /// 链式设置皮肤
    pub fn with_skin(mut self, skin: ResolvedSkin) -> Self {
        self.apply_skin(skin);
        self
    }

    /// 当前皮肤规格
    pub fn skin(&self) -> &ResolvedSkin {
        &self.skin
    }

    /// 切换候选框内置主题（保留兼容）
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.skin.name = theme.name.to_string();
        self.skin.colors = SkinColors {
            bg: theme.bg,
            fg: theme.fg,
            dim: theme.dim,
            sel_bg: theme.sel_bg,
            sel_fg: theme.sel_fg,
            sel_dim: theme.sel_dim,
            border: theme.border,
            preedit: theme.sel_bg,
        };
    }

    /// 链式设置主题（保留兼容）
    pub fn with_theme(mut self, theme: Theme) -> Self {
        self.set_theme(theme);
        self
    }

    /// 当前主题
    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// 找到字体了吗（没找到的话框里没字，只有底和选中色块）
    pub fn has_font(&self) -> bool {
        self.font.is_some()
    }

    /// 用的是哪套字体（`pliers doctor` 报给人看；没找到就是 None）
    pub fn font_name(&self) -> Option<&str> {
        self.font.as_deref().map(Font::name)
    }

    /// 当前字体（含矢量回退字体）能否完整渲染这段文本（不出现缺字框）
    pub fn can_render(&self, text: &str) -> bool {
        self.font.as_deref().is_none_or(|font| font.covers_text(text))
    }

    /// 构造一个可注入到 `pliers-engine` 的字形覆盖判定器，用于过滤当前字体完全画不出来的极生僻字
    pub fn glyph_checker(&self) -> Option<pliers_engine::GlyphFilter> {
        let font = self.font.clone()?;
        if !font.covers('你') {
            return None;
        }
        Some(Box::new(move |text: &str| font.covers_text(text)))
    }

    /// 这套字体能画出汉字吗（字体在、但缺中文字形时是 false）
    pub fn covers_chinese(&self) -> bool {
        self.font.as_ref().is_some_and(|font| font.covers('你'))
    }

    /// 画一帧。`scale` 是屏幕缩放：2 表示每个逻辑像素画成 2×2 个物理像素
    /// （合成器那边配 `wl_surface.set_buffer_scale`，不然会被当成两倍大）
    pub fn render(&self, preedit: &Preedit, scale: i32) -> Image {
        let scale = scale.clamp(1, 4) as f32;
        let items: Vec<Item> = preedit
            .candidates
            .iter()
            .take(MAX_ITEMS)
            .enumerate()
            .map(|(index, text)| {
                self.item(
                    &(index + 1).to_string(),
                    text,
                    index == preedit.selected,
                    scale,
                )
            })
            .collect();
        let page = (preedit.pages > 1).then_some((preedit.page, preedit.pages));
        let preedit_info = (self.skin.show_preedit && !preedit.text.is_empty())
            .then_some((preedit.text.as_str(), preedit.cursor_byte));
        match self.skin.layout {
            PopupLayout::Horizontal => self.draw_horizontal(items, page, preedit_info, scale),
            PopupLayout::Vertical => self.draw_vertical(items, page, preedit_info, scale),
        }
    }

    /// 中英文模式提示（就一个「中」/「英」）：不带序号，始终以紧凑单行胶囊渲染
    pub fn render_notice(&self, label: &str, scale: i32) -> Image {
        let scale = scale.clamp(1, 4) as f32;
        self.draw_horizontal(vec![self.item("", label, true, scale)], None, None, scale)
    }

    /// 画一个**单色**托盘图标：透明底 + 居中一个**加粗**的字 + 一圈描边。
    ///
    /// 22px 的汉字用正常字重会显得发虚，所以这里用多画几遍的方式合成加粗
    ///（偏移半像素，ab_glyph 的抗锯齿会把它叠实）。描边让深/浅 bar 上都看得见；
    /// 不做彩色底 —— 中/英靠字区分，颜色留给桌面主题。
    pub fn render_glyph(&self, text: &str, size: i32, fg: [u8; 4]) -> Image {
        self.render_glyph_styled(text, size, fg, [0x00, 0x00, 0x00, 0x90])
    }

    /// 画一个带自定义描边色的单色托盘图标（用于分别适配浅色/深色系统状态栏）。
    pub fn render_glyph_styled(
        &self,
        text: &str,
        size: i32,
        fg: [u8; 4],
        outline_color: [u8; 4],
    ) -> Image {
        let size = size.clamp(8, 256);
        let side = size as f32;
        let mut canvas = Canvas::new(size, size);
        if let Some(font) = &self.font {
            let font_size = side * 0.80;
            let rasters = font.glyphs(text, font_size);
            let width = font.width(text, font_size);
            let (top, bottom) = ink_bounds(&rasters);
            let baseline = (side - (bottom - top)) / 2.0 - top;
            let x = (side - width) / 2.0;
            let unit = (side / 22.0).max(1.0);
            let outline = unit;
            // 先铺一圈描边（四个方向），再叠 2x2 的加粗字
            if outline_color[3] > 0 {
                for (dx, dy) in [
                    (outline, 0.0),
                    (-outline, 0.0),
                    (0.0, outline),
                    (0.0, -outline),
                ] {
                    canvas.glyphs(&rasters, x + dx, baseline + dy, outline_color);
                }
            }
            let bold = unit * 0.55;
            for (dx, dy) in [(0.0, 0.0), (bold, 0.0), (0.0, bold), (bold, bold)] {
                canvas.glyphs(&rasters, x + dx, baseline + dy, fg);
            }
        }
        Image {
            width: size,
            height: size,
            pixels: canvas.pixels,
        }
    }

    /// 横排绘制（可选顶部预编辑编码栏）
    fn draw_horizontal(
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
        let align = |v: f32| {
            let n = v.round() as i32;
            (n + scale_i - 1) / scale_i * scale_i
        };
        let canvas_width = align(width);
        let canvas_height = align(height);
        let mut canvas = Canvas::new(canvas_width, canvas_height);
        draw_frame(&mut canvas, canvas_width, canvas_height, px(radius), px(border_width), colors);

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
            pixels: canvas.pixels,
        }
    }

    /// 竖排绘制：候选逐行排布，选中项高亮条铺满整行；顶部按需显示编码与页码
    fn draw_vertical(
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
        let align = |v: f32| {
            let n = v.round() as i32;
            (n + scale_i - 1) / scale_i * scale_i
        };
        let canvas_width = align(width);
        let canvas_height = align(height);
        let mut canvas = Canvas::new(canvas_width, canvas_height);
        draw_frame(&mut canvas, canvas_width, canvas_height, px(radius), px(border_width), colors);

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
            pixels: canvas.pixels,
        }
    }

    /// 排一个候选：`[序号] [词]`。`number` 给空串就是不带序号（模式提示用）
    fn item(&self, number: &str, text: &str, selected: bool, scale: f32) -> Item {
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

    /// 光栅化一小段字，返回 `(每个字的灰度图, 这段字多宽)`
    fn rasterize(&self, text: &str, size: f32, scale: f32) -> (Vec<Raster>, f32) {
        match &self.font {
            Some(font) => {
                let size = size * scale;
                (font.glyphs(text, size), font.width(text, size))
            }
            // 没字体也得能画：按"汉字一个字宽、字母半个字宽"估宽度，
            // 光栅是空的 —— 于是框的形状是对的，只是里面没字
            None => (Vec::new(), estimate_width(text, size * scale)),
        }
    }
}

/// 一个候选在版面里的样子
struct Item {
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

fn theme_from_skin(skin: &ResolvedSkin) -> Theme {
    let base_name = Theme::by_name(&skin.name).map_or("custom", |t| t.name);
    Theme {
        name: base_name,
        bg: skin.colors.bg,
        fg: skin.colors.fg,
        dim: skin.colors.dim,
        sel_bg: skin.colors.sel_bg,
        sel_fg: skin.colors.sel_fg,
        sel_dim: skin.colors.sel_dim,
        border: skin.colors.border,
    }
}

/// 没有字体时的宽度估算
fn estimate_width(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|ch| if ch.is_ascii() { size * 0.55 } else { size })
        .sum()
}

/// 把一帧像素写进共享内存文件的 `offset` 处（Wayland `wl_shm` 专用）
#[cfg(unix)]
pub fn write(file: &File, offset: u64, image: &Image) -> io::Result<()> {
    file.write_all_at(&image.pixels, offset)
}

/// 建一块共享内存文件当 wl_shm pool 的后备存储（Unix / Wayland 专用）。
/// `/dev/shm` 是 tmpfs，性能最好；沙箱/容器里没有就退回临时目录。
/// 返回的 fd 一直开着，所以路径当场就删掉了，不会留垃圾文件。
#[cfg(unix)]
pub fn shm_file(size: usize) -> io::Result<File> {
    let name = format!("pliers-popup-{}", std::process::id());
    let mut last_err = None;
    for dir in ["/dev/shm", "/tmp"] {
        let path = std::path::Path::new(dir).join(&name);
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path);
        match opened {
            Ok(file) => {
                file.set_len(size as u64)?;
                let _ = std::fs::remove_file(&path);
                return Ok(file);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.expect("至少试过一个目录"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一份组词状态
    fn preedit(candidates: &[&str], selected: usize) -> Preedit {
        Preedit {
            text: "nihao".to_string(),
            cursor_byte: 5,
            candidates: candidates.iter().map(|s| s.to_string()).collect(),
            selected,
            page: 0,
            pages: 1,
        }
    }

    /// 某个像素
    fn at(image: &Image, x: i32, y: i32) -> [u8; 4] {
        let i = ((y * image.width + x) * 4) as usize;
        [
            image.pixels[i],
            image.pixels[i + 1],
            image.pixels[i + 2],
            image.pixels[i + 3],
        ]
    }

    #[test]
    fn 没候选就是空图() {
        let image = Painter::new().render(&Preedit::default(), 1);
        assert_eq!(image.width, 0);
        assert!(image.pixels.is_empty());
    }

    #[test]
    fn 托盘图标是透明底的单色字() {
        let painter = Painter::new();
        let image = painter.render_glyph("中", 22, [0xE8, 0xE8, 0xE8, 0xFF]);
        assert_eq!((image.width, image.height), (22, 22));
        assert_eq!(image.pixels.len(), 22 * 22 * 4);
        assert_eq!(at(&image, 0, 0)[3], 0, "没有底色，角落是透明的");
        if painter.has_font() {
            assert!(
                image.pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                "中间该有字"
            );
        }
    }

    #[test]
    fn 框随候选个数变宽() {
        let painter = Painter::new();
        let one = painter.render(&preedit(&["你好"], 0), 1);
        let three = painter.render(&preedit(&["你好", "尼好", "妮好"], 0), 1);
        assert!(three.width > one.width);
        assert_eq!(one.height, three.height);
        assert_eq!(one.height, HEIGHT as i32);
    }

    #[test]
    fn 像素缓冲大小跟宽高对得上() {
        let image = Painter::new().render(&preedit(&["你好", "尼好"], 0), 1);
        assert_eq!(
            image.pixels.len(),
            (image.width * image.height * 4) as usize
        );
        assert_eq!(image.stride(), image.width * 4);
    }

    #[test]
    fn 四角是透明的圆角() {
        let image = Painter::new().render(&preedit(&["你好"], 0), 1);
        assert_eq!(at(&image, 0, 0)[3], 0, "左上角该被圆角削掉");
        assert_eq!(at(&image, image.width - 1, 0)[3], 0);
        // 框中间是不透明的深灰底
        let middle = at(&image, image.width / 2, image.height - 2);
        assert!(middle[3] > 200, "框底该是不透明的：{middle:?}");
    }

    #[test]
    fn 默认浅色主题选中项是淡冰蓝胶囊() {
        let painter = Painter::new();
        assert_eq!(painter.theme(), Theme::light());
        let first = painter.render(&preedit(&["你好", "尼好"], 0), 1);
        let second = painter.render(&preedit(&["你好", "尼好"], 1), 1);
        assert_eq!(first.width, second.width);
        assert_ne!(first.pixels, second.pixels);

        // 第一个候选所在的位置：选中时是淡冰蓝胶囊（B > R），没选中时是纯净白底（B≈G≈R）
        let x = 10;
        let y = first.height / 2;
        let sel = at(&first, x, y);
        let normal = at(&second, x, y);
        assert!(sel[0] > sel[2] + 10, "浅色选中项该带冰蓝色调：{sel:?}");
        assert!(
            normal[0] > 235 && normal[1] > 235 && normal[2] > 235,
            "没选中就是通透白底：{normal:?}"
        );
    }

    #[test]
    fn 深色主题选中项是星蓝微光胶囊() {
        let painter = Painter::new().with_theme(Theme::dark());
        let first = painter.render(&preedit(&["你好", "尼好"], 0), 1);
        let second = painter.render(&preedit(&["你好", "尼好"], 1), 1);
        assert_eq!(first.width, second.width);
        assert_ne!(first.pixels, second.pixels);

        // 第一个候选所在的位置：选中时是深邃柔蓝胶囊（B 明显高于 R），没选中时是石墨底
        let x = 10;
        let y = first.height / 2;
        let sel = at(&first, x, y);
        let normal = at(&second, x, y);
        assert!(sel[0] > sel[2] + 25, "深色选中项该是柔蓝胶囊：{sel:?}");
        assert!(normal[0] < 50 && normal[2] < 50, "没选中就是深石墨底：{normal:?}");
    }

    #[test]
    fn 选中项的序号在深色胶囊上看得清() {
        let painter = Painter::new().with_theme(Theme::dark());
        if !painter.has_font() {
            return; // 没字体就没有序号字形可数
        }
        let image = painter.render(&preedit(&["你好", "尼好"], 0), 1);
        // 序号 "1" 在第一项里：框左边留白 + 项左边留白之后的几列
        let from = (PAD + ITEM_PAD) as i32;
        let bright = count(&image, from, from + 8, |_, _, b| b > 0x80);
        assert!(bright > 0, "深蓝胶囊上该有清晰柔和的亮蓝序号字形");
    }

    #[test]
    fn 框有一圈描边() {
        let image = Painter::new().render(&preedit(&["你好"], 0), 1);
        // 上边缘中间那一行是描边色，再往里几行才是框底
        let edge = at(&image, image.width / 2, 0);
        let inner = at(&image, image.width / 2, 3);
        assert_ne!(edge, inner, "描边该与框底有区分：{edge:?} vs {inner:?}");
    }

    /// 数一数某个横向区间里满足条件的像素
    fn count(image: &Image, from_x: i32, to_x: i32, ok: impl Fn(u8, u8, u8) -> bool) -> usize {
        let mut n = 0;
        for y in 0..image.height {
            for x in from_x..to_x {
                let [b, g, r, _] = at(image, x, y);
                if ok(r, g, b) {
                    n += 1;
                }
            }
        }
        n
    }

    #[test]
    fn 框里真的画了字() {
        let painter = Painter::new().with_theme(Theme::dark());
        if !painter.has_font() {
            return; // 没中文字体的机器上跳过
        }
        // 两个候选、选中第二个：左半边是"深底柔白字"，右半边是柔蓝胶囊
        let image = painter.render(&preedit(&["你好", "尼好"], 1), 1);
        let half = image.width / 2;
        let strokes = count(&image, 0, half, |r, g, b| r > 150 && g > 150 && b > 150);
        let pill = count(&image, half, image.width, |r, g, b| {
            b > r.saturating_add(25) && g > r
        });
        assert!(
            strokes > 100,
            "左边候选该有上百个浅色笔画像素，实际 {strokes}"
        );
        assert!(pill > 500, "右边该有一大块柔蓝胶囊（选中的那个），实际 {pill}");
    }

    #[test]
    fn 缩放两倍像素翻倍() {
        let painter = Painter::new();
        let one = painter.render(&preedit(&["你好"], 0), 1);
        let two = painter.render(&preedit(&["你好"], 0), 2);
        assert_eq!(two.width, one.width * 2);
        assert_eq!(two.height, one.height * 2);
    }

    #[test]
    fn 多页的时候右下角画页码() {
        let painter = Painter::new();
        let mut many = preedit(&["你好", "尼好"], 0);
        many.pages = 7;
        many.page = 2;
        let paged = painter.render(&many, 1);

        let mut one = preedit(&["你好", "尼好"], 0);
        one.pages = 1;
        let single = painter.render(&one, 1);

        // 多了一小块页码，框会宽一点
        assert!(
            paged.width > single.width,
            "{} vs {}",
            paged.width,
            single.width
        );
        assert_eq!(paged.height, single.height);

        if !painter.has_font() {
            return; // 没字体的话页码也画不出来（宽度估算还在）
        }

        // 右下角那块确实画了东西（浅色主题页码是灰暗色，比背景暗）
        let right = count(&paged, paged.width - 30, paged.width, |r, g, b| {
            r < 200 && g < 200 && b < 200
        });
        assert!(right > 20, "右下角该有页码，实际 {right} 个像素");
    }

    #[cfg(unix)]
    #[test]
    fn 能写进共享内存文件() {
        let image = Painter::new().render(&preedit(&["你好"], 0), 1);
        let file = shm_file(image.pixels.len() + 64).expect("建共享内存文件");
        write(&file, 64, &image).expect("写像素");

        let mut back = vec![0u8; image.pixels.len()];
        file.read_exact_at(&mut back, 64).expect("读回来");
        assert_eq!(back, image.pixels);
    }

    #[test]
    fn 全部内置主题名都能解析且切换主题会改变背景色() {
        for name in pliers_engine::skin::BUILTIN_THEMES {
            let theme = Theme::by_name(name).unwrap_or_else(|| panic!("缺少主题 {name}"));
            assert_eq!(theme.name, *name);
        }
        assert!(Theme::by_name("nonexistent").is_none());
        assert_eq!(Theme::from_name("nonexistent"), Theme::light());

        let input = preedit(&["你好", "世界"], 0);
        let dark = Painter::new()
            .with_theme(Theme::dark())
            .render(&input, 1);
        let light = Painter::new()
            .with_theme(Theme::light())
            .render(&input, 1);
        assert_ne!(dark.pixels, light.pixels, "深色与浅色主题像素应该不同");
    }

    #[test]
    fn 竖排皮肤与框内编码栏正常渲染() {
        let mut skin = ResolvedSkin::from_builtin("nord").unwrap();
        skin.layout = PopupLayout::Vertical;
        skin.show_preedit = true;
        skin.border_width = 0.0;
        let painter = Painter::from_skin(skin);

        let one = painter.render(&preedit(&["你好"], 0), 1);
        let three = painter.render(&preedit(&["你好", "世界", "再见"], 1), 1);
        assert!(
            three.height > one.height,
            "竖排候选变多时高度应增加：{} vs {}",
            three.height,
            one.height
        );
        assert_eq!(three.pixels.len(), (three.width * three.height * 4) as usize);
    }

    #[test]
    fn 横排开启框内编码栏会增加高度() {
        let base = ResolvedSkin::from_builtin("dark").unwrap();
        let mut with_header = base.clone();
        with_header.show_preedit = true;

        let input = preedit(&["你好", "世界"], 0);
        let plain = Painter::from_skin(base).render(&input, 1);
        let headed = Painter::from_skin(with_header).render(&input, 1);
        assert!(headed.height > plain.height);
    }
}
