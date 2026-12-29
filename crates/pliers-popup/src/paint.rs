//! 基于 `tiny-skia` 的候选框 2D 抗锯齿画布。
//!
//! 内部使用 `tiny_skia::Pixmap`（预乘 RGBA）进行圆角矩形、互补描边环与字形混合；
//! 输出给 Wayland `wl_shm` ARGB8888 时通过 [`Canvas::into_bgra`] 原地将 RGBA 换序为 BGRA。

use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Rect, Transform};

use crate::font::{Raster, RasterPixels};

/// 四分之一圆弧的三次贝塞尔控制点系数：`4 * (sqrt(2) - 1) / 3`
const KAPPA: f32 = 0.552_284_8;

/// 一块基于 `tiny-skia` 的 2D 画布
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pixmap: Pixmap,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        let w = width.max(1) as u32;
        let h = height.max(1) as u32;
        let pixmap = Pixmap::new(w, h).expect("候选框尺寸应合法");
        Self {
            width,
            height,
            pixmap,
        }
    }

    /// 将内部预乘 RGBA 像素原地转换为 Wayland `wl_shm` ARGB8888（小端字节序 BGRA）
    pub fn into_bgra(self) -> Vec<u8> {
        let mut bytes = self.pixmap.take();
        for px in bytes.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        bytes
    }

    /// 用 `tiny-skia` 绘制抗锯齿圆角矩形
    pub fn round_rect(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        color: [u8; 4],
    ) {
        if width <= 0.0 || height <= 0.0 || color[3] == 0 {
            return;
        }
        let Some(path) = build_round_rect(x, y, width, height, radius) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color(to_skia_color(color));
        self.pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    /// 绘制带精确互补描边环的圆角矩形：
    /// 内部底色与外部描边环用 `EvenOdd` 严格分离，避免半透明底色叠画发灰。
    #[allow(clippy::too_many_arguments)]
    pub fn round_rect_framed(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        edge: f32,
        bg: [u8; 4],
        border: [u8; 4],
    ) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        if edge <= 0.0 || border[3] == 0 {
            self.round_rect(x, y, width, height, radius, bg);
            return;
        }

        let outer_r = radius.min(width / 2.0).min(height / 2.0).max(0.0);
        let inner_w = (width - 2.0 * edge).max(0.0);
        let inner_h = (height - 2.0 * edge).max(0.0);
        let inner_r = (outer_r - edge)
            .min(inner_w / 2.0)
            .min(inner_h / 2.0)
            .max(0.0);

        // 1. 填充内部底色
        if inner_w > 0.0 && inner_h > 0.0 && bg[3] > 0 {
            self.round_rect(x + edge, y + edge, inner_w, inner_h, inner_r, bg);
        }

        // 2. 用 EvenOdd 构造外圆角减去内圆角的精确环带并填充描边色
        let mut pb = PathBuilder::new();
        push_round_rect(&mut pb, x, y, width, height, outer_r);
        if inner_w > 0.0 && inner_h > 0.0 {
            push_round_rect(&mut pb, x + edge, y + edge, inner_w, inner_h, inner_r);
        }
        if let Some(ring_path) = pb.finish() {
            let mut paint = Paint {
                anti_alias: true,
                ..Paint::default()
            };
            paint.set_color(to_skia_color(border));
            self.pixmap.fill_path(
                &ring_path,
                &paint,
                FillRule::EvenOdd,
                Transform::identity(),
                None,
            );
        }
    }

    /// 画一条水平细线（用于编码栏与候选区之间的柔和分隔）
    pub fn hline(&mut self, x: f32, y: f32, width: f32, thickness: f32, color: [u8; 4]) {
        if width <= 0.0 || thickness <= 0.0 || color[3] == 0 {
            return;
        }
        let Some(rect) = Rect::from_xywh(x, y, width, thickness) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: false,
            ..Paint::default()
        };
        paint.set_color(to_skia_color(color));
        self.pixmap
            .fill_rect(rect, &paint, Transform::identity(), None);
    }

    /// 贴一行已经光栅化好的字（`Alpha` 抗锯齿轮廓或 `Rgba` 彩色 Emoji）：source-over 预乘混合
    pub fn glyphs(&mut self, rasters: &[Raster], rax: f32, baseline: f32, color: [u8; 4]) {
        let global_alpha = color[3] as f32 / 255.0;
        let width = self.width;
        let height = self.height;
        let data = self.pixmap.data_mut();

        for raster in rasters {
            let gx = (rax + raster.x).round() as i32 + raster.left;
            let gy = baseline.round() as i32 + raster.top;
            match &raster.pixels {
                RasterPixels::Alpha(cov) => {
                    for row in 0..raster.height as i32 {
                        let py = gy + row;
                        if py < 0 || py >= height {
                            continue;
                        }
                        for col in 0..raster.width as i32 {
                            let px = gx + col;
                            if px < 0 || px >= width {
                                continue;
                            }
                            let c = cov[(row * raster.width as i32 + col) as usize] as f32 / 255.0;
                            blend_rgba_premul(data, width, px, py, color, c);
                        }
                    }
                }
                RasterPixels::Rgba(rgba) => {
                    for row in 0..raster.height as i32 {
                        let py = gy + row;
                        if py < 0 || py >= height {
                            continue;
                        }
                        for col in 0..raster.width as i32 {
                            let px = gx + col;
                            if px < 0 || px >= width {
                                continue;
                            }
                            let i = ((row * raster.width as i32 + col) * 4) as usize;
                            let src = [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]];
                            blend_rgba_premul(data, width, px, py, src, global_alpha);
                        }
                    }
                }
            }
        }
    }
}

fn to_skia_color(c: [u8; 4]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], c[3])
}

/// 将直通 RGBA 颜色按覆盖率 source-over 预乘混合到 `Pixmap`（内部顺序 R G B A）
fn blend_rgba_premul(data: &mut [u8], width: i32, x: i32, y: i32, color: [u8; 4], coverage: f32) {
    let src_a = color[3] as f32 / 255.0 * coverage.clamp(0.0, 1.0);
    if src_a <= 0.0 {
        return;
    }
    let keep = 1.0 - src_a;
    let i = ((y * width + x) * 4) as usize;
    let dst = &mut data[i..i + 4];
    dst[0] = (color[0] as f32 * src_a + dst[0] as f32 * keep).round() as u8;
    dst[1] = (color[1] as f32 * src_a + dst[1] as f32 * keep).round() as u8;
    dst[2] = (color[2] as f32 * src_a + dst[2] as f32 * keep).round() as u8;
    dst[3] = (255.0 * src_a + dst[3] as f32 * keep).round() as u8;
}

fn build_round_rect(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    push_round_rect(&mut pb, x, y, width, height, radius);
    pb.finish()
}

fn push_round_rect(pb: &mut PathBuilder, x: f32, y: f32, width: f32, height: f32, radius: f32) {
    let r = radius.min(width / 2.0).min(height / 2.0).max(0.0);
    if r <= 0.0 {
        if let Some(rect) = Rect::from_xywh(x, y, width, height) {
            pb.push_rect(rect);
        }
        return;
    }
    let k = r * KAPPA;
    let x1 = x + width;
    let y1 = y + height;

    pb.move_to(x + r, y);
    pb.line_to(x1 - r, y);
    pb.cubic_to(x1 - r + k, y, x1, y + r - k, x1, y + r);
    pb.line_to(x1, y1 - r);
    pb.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
    pb.line_to(x + r, y1);
    pb.cubic_to(x + r - k, y1, x, y1 - r + k, x, y1 - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [0xFF, 0x00, 0x00, 0xFF];

    fn at_bgra(pixels: &[u8], width: i32, x: i32, y: i32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    }

    #[test]
    fn 新建的画布是全透明的() {
        let canvas = Canvas::new(8, 4);
        let pixels = canvas.into_bgra();
        assert_eq!(pixels.len(), 8 * 4 * 4);
        assert!(pixels.iter().all(|&b| b == 0));
    }

    #[test]
    fn 实心矩形存的是预乘过的_bgra() {
        let mut canvas = Canvas::new(10, 10);
        canvas.round_rect(0.0, 0.0, 10.0, 10.0, 0.0, RED);
        let pixels = canvas.into_bgra();
        assert_eq!(at_bgra(&pixels, 10, 5, 5), [0x00, 0x00, 0xFF, 0xFF]);
    }

    #[test]
    fn 半透明会被预乘() {
        let mut canvas = Canvas::new(4, 4);
        canvas.round_rect(0.0, 0.0, 4.0, 4.0, 0.0, [0xFF, 0xFF, 0xFF, 0x80]);
        let pixels = canvas.into_bgra();
        let [b, g, r, a] = at_bgra(&pixels, 4, 2, 2);
        assert_eq!(a, 128);
        assert!(
            r.abs_diff(a) <= 1 && g == r && b == r,
            "预乘错了：{r} {g} {b} {a}"
        );
    }

    #[test]
    fn 圆角把四个角削掉了() {
        let mut canvas = Canvas::new(20, 20);
        canvas.round_rect(0.0, 0.0, 20.0, 20.0, 8.0, RED);
        let pixels = canvas.into_bgra();
        assert_eq!(at_bgra(&pixels, 20, 10, 10)[3], 255);
        assert_eq!(at_bgra(&pixels, 20, 0, 0)[3], 0);
        assert_eq!(at_bgra(&pixels, 20, 19, 0)[3], 0);
        assert_eq!(at_bgra(&pixels, 20, 10, 0)[3], 255);
    }

    #[test]
    fn 重叠的地方不会越界写() {
        let mut canvas = Canvas::new(6, 6);
        canvas.round_rect(-4.0, -4.0, 20.0, 20.0, 2.0, RED);
        canvas.glyphs(&[], -100.0, -100.0, RED);
        assert_eq!(canvas.into_bgra().len(), 6 * 6 * 4);
    }
}
