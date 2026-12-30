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
mod layout;
mod paint;
#[cfg(test)]
mod tests;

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

use font::{Font, ink_bounds};
pub use font::{FontInfo, default_chinese_font, list_chinese_fonts};
use layout::Item;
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

/// 一帧画好的候选框，`pixels` 就是 `wl_shm` 里要的那块字节
pub struct Image {
    /// 物理像素宽度（`wl_shm` buffer 宽）
    pub width: i32,
    /// 物理像素高度（`wl_shm` buffer 高）
    pub height: i32,
    /// 逻辑像素宽度（供 `wp_viewporter.set_destination` 与 `wl_surface.damage` 使用）
    pub logical_width: i32,
    /// 逻辑像素高度
    pub logical_height: i32,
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
        Self { font, skin }
    }

    /// 应用新皮肤（若字体项发生变化会自动重新加载字体）
    pub fn apply_skin(&mut self, skin: ResolvedSkin) {
        if self.skin.font != skin.font {
            self.font = Font::load_with(skin.font.as_deref()).map(Arc::new);
        }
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
        self.font
            .as_deref()
            .is_none_or(|font| font.covers_text(text))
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

    /// 画一帧（整数倍缩放兼容入口）。`scale` 是屏幕缩放：2 表示每个逻辑像素画成 2×2 个物理像素
    /// （合成器那边配 `wl_surface.set_buffer_scale`，不然会被当成两倍大）
    pub fn render(&self, preedit: &Preedit, scale: i32) -> Image {
        self.render_scaled(preedit, scale.clamp(1, 4) as f32)
    }

    /// 画一帧（支持 1.25 / 1.5 / 1.75 等任意浮点分数缩放，配合 Wayland `wp_fractional_scale_v1` + `wp_viewporter`）
    pub fn render_scaled(&self, preedit: &Preedit, scale: f32) -> Image {
        let scale = scale.clamp(1.0, 4.0);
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
        let preedit_info = (self.skin.show_preedit && !preedit.text.is_empty()).then(|| {
            let text = preedit
                .display_text
                .as_deref()
                .unwrap_or(preedit.text.as_str());
            let cursor_byte = preedit
                .display_cursor_byte
                .unwrap_or(preedit.cursor_byte)
                .min(text.len());
            let hint = self
                .skin
                .preedit_pinyin
                .then_some(preedit.pinyin_hint.as_deref())
                .flatten();
            layout::PreeditHeader {
                text,
                cursor_byte,
                hint,
            }
        });
        match self.skin.layout {
            PopupLayout::Horizontal => self.draw_horizontal(items, page, preedit_info, scale),
            PopupLayout::Vertical => self.draw_vertical(items, page, preedit_info, scale),
        }
    }

    /// 中英文模式提示（就一个「中」/「英」）：不带序号，始终以紧凑单行胶囊渲染
    pub fn render_notice(&self, label: &str, scale: i32) -> Image {
        self.render_notice_scaled(label, scale.clamp(1, 4) as f32)
    }

    /// 中英文模式提示（支持浮点分数缩放）
    pub fn render_notice_scaled(&self, label: &str, scale: f32) -> Image {
        let scale = scale.clamp(1.0, 4.0);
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
            logical_width: size,
            logical_height: size,
            pixels: canvas.into_bgra(),
        }
    }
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
