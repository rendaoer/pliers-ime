//! 将 `pliers config` 的真实 `ratatui` 双栏全屏界面渲染为高清终端预览图：
//!
//! ```text
//! cargo run -p pliers-cli --example dump_tui [输出路径]
//! ```

use std::path::{Path, PathBuf};

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight, fontdb};
use ratatui::style::{Color, Modifier};
use swash::scale::{Render, ScaleContext, Source, StrikeWith, image::Content};
use swash::zeno::{Format, Vector};
use tiny_skia::{Color as SkiaColor, FillRule, Paint, PathBuilder, Pixmap, Transform};

const COLS: u16 = 114;
const ROWS: u16 = 26;

const CELL_W: f32 = 12.0;
const CELL_H: f32 = 24.0;
const FONT_SIZE: f32 = 19.0;

const OUTER_PAD: u32 = 28;
const WIN_PAD_X: u32 = 18;
const WIN_PAD_BOTTOM: u32 = 16;
const TITLEBAR_H: u32 = 42;
const WIN_RADIUS: f32 = 14.0;

fn main() {
    let out_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "docs/assets/tui.png".to_string());

    let buf = pliers_cli::preview_config_tui(COLS, ROWS);

    let grid_w = (COLS as f32 * CELL_W).round() as u32;
    let grid_h = (ROWS as f32 * CELL_H).round() as u32;
    let win_w = grid_w + WIN_PAD_X * 2;
    let win_h = TITLEBAR_H + grid_h + WIN_PAD_BOTTOM;
    let canvas_w = win_w + OUTER_PAD * 2;
    let canvas_h = win_h + OUTER_PAD * 2;

    let mut pixmap = Pixmap::new(canvas_w, canvas_h).expect("pixmap");
    // 柔和深灰蓝衬底
    pixmap.fill(SkiaColor::from_rgba8(0x0E, 0x11, 0x18, 0xFF));

    let wx = OUTER_PAD as f32;
    let wy = OUTER_PAD as f32;
    // 窗口柔阴影
    draw_round_rect(
        &mut pixmap,
        wx - 2.0,
        wy + 6.0,
        win_w as f32 + 4.0,
        win_h as f32 + 4.0,
        WIN_RADIUS + 2.0,
        [0x00, 0x00, 0x00, 0x55],
    );
    // 终端主窗口底色（Catppuccin Mocha / Tokyo Night 风格）
    draw_round_rect(
        &mut pixmap,
        wx,
        wy,
        win_w as f32,
        win_h as f32,
        WIN_RADIUS,
        [0x16, 0x19, 0x22, 0xFF],
    );
    // 窗口描边
    stroke_round_rect(
        &mut pixmap,
        wx + 0.5,
        wy + 0.5,
        win_w as f32 - 1.0,
        win_h as f32 - 1.0,
        WIN_RADIUS,
        1.5,
        [0x2F, 0x36, 0x48, 0xFF],
    );
    // 顶栏三个圆点 + 标题分隔线
    for (i, rgb) in [
        [0xF3, 0x8B, 0xA8, 0xFF],
        [0xF9, 0xE2, 0xAF, 0xFF],
        [0xA6, 0xE3, 0xA1, 0xFF],
    ]
    .into_iter()
    .enumerate()
    {
        draw_circle(
            &mut pixmap,
            wx + 24.0 + i as f32 * 22.0,
            wy + TITLEBAR_H as f32 / 2.0,
            6.0,
            rgb,
        );
    }
    draw_rect(
        &mut pixmap,
        wx + 1.0,
        wy + TITLEBAR_H as f32 - 1.0,
        win_w as f32 - 2.0,
        1.0,
        [0x26, 0x2C, 0x3C, 0xFF],
    );

    let mut font_system = load_terminal_fonts();
    let mut scale_ctx = ScaleContext::new();
    let mono_family = pick_family(
        font_system.db(),
        &[
            "JetBrainsMono Nerd Font",
            "JetBrains Mono",
            "DejaVu Sans Mono",
            "Liberation Mono",
            "Noto Sans Mono CJK SC",
        ],
    );
    let cjk_family = pick_family(
        font_system.db(),
        &[
            "Noto Sans CJK SC",
            "Noto Sans Mono CJK SC",
            "Source Han Sans SC",
            "WenQuanYi Micro Hei",
        ],
    );
    let cjk_match_weight = cjk_family
        .as_deref()
        .and_then(|fam| {
            font_system
                .db()
                .faces()
                .find(|f| {
                    f.style == fontdb::Style::Normal && f.families.iter().any(|(n, _)| n == fam)
                })
                .map(|f| Weight(f.weight.0))
        })
        .unwrap_or(Weight::NORMAL);

    // 顶栏标题
    draw_text_at(
        &mut pixmap,
        &mut font_system,
        &mut scale_ctx,
        "pliers config",
        wx + win_w as f32 / 2.0 - 65.0,
        wy + 10.0,
        16.0,
        [0x9A, 0xA5, 0xCE, 0xFF],
        mono_family.as_deref(),
        Weight::NORMAL,
    );

    let ox = wx + WIN_PAD_X as f32;
    let oy = wy + TITLEBAR_H as f32;

    // 1) 先画所有单元格背景色
    for row in 0..ROWS {
        for col in 0..COLS {
            let cell = &buf[(col, row)];
            let mut bg = map_color(cell.bg, false);
            if cell.modifier.contains(Modifier::REVERSED) {
                bg = map_color(cell.fg, true);
            }
            if let Some(rgba) = bg {
                draw_rect(
                    &mut pixmap,
                    ox + col as f32 * CELL_W,
                    oy + row as f32 * CELL_H,
                    CELL_W,
                    CELL_H,
                    rgba,
                );
            }
        }
    }

    // 2) 画边框线（直接矢量画线，比字体盒线更锐利）与字符
    for row in 0..ROWS {
        for col in 0..COLS {
            let cell = &buf[(col, row)];
            let sym = cell.symbol();
            if sym.is_empty() || sym == " " {
                continue;
            }
            let fg = if cell.modifier.contains(Modifier::REVERSED) {
                map_color(cell.bg, false).unwrap_or([0x16, 0x19, 0x22, 0xFF])
            } else {
                map_color(cell.fg, true).unwrap_or([0xD8, 0xDE, 0xE9, 0xFF])
            };
            let cx = ox + col as f32 * CELL_W;
            let cy = oy + row as f32 * CELL_H;
            if draw_box_char(&mut pixmap, sym, cx, cy, CELL_W, CELL_H, fg) {
                continue;
            }
            let is_wide = sym
                .chars()
                .any(|c| matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF));
            let (fam, wt, size) = if is_wide {
                (cjk_family.as_deref(), cjk_match_weight, FONT_SIZE)
            } else {
                (
                    mono_family.as_deref(),
                    if cell.modifier.contains(Modifier::BOLD) {
                        Weight::BOLD
                    } else {
                        Weight::NORMAL
                    },
                    FONT_SIZE,
                )
            };
            draw_text_at(
                &mut pixmap,
                &mut font_system,
                &mut scale_ctx,
                sym,
                cx,
                cy + 1.0,
                size,
                fg,
                fam,
                wt,
            );
        }
    }

    write_png(&out_path, canvas_w, canvas_h, pixmap.data()).expect("写 PNG");
    println!("已输出 TUI 预览图（{canvas_w}x{canvas_h}）：{out_path}");
}

fn map_color(color: Color, is_fg: bool) -> Option<[u8; 4]> {
    match color {
        Color::Reset => None,
        Color::Black => Some([0x16, 0x19, 0x22, 0xFF]),
        Color::DarkGray => Some(if is_fg {
            [0x6C, 0x76, 0x90, 0xFF]
        } else {
            [0x24, 0x2B, 0x3D, 0xFF]
        }),
        Color::Gray => Some([0x9A, 0xA5, 0xCE, 0xFF]),
        Color::White => Some([0xE5, 0xEA, 0xF5, 0xFF]),
        Color::Cyan | Color::LightCyan => Some([0x7D, 0xCF, 0xFF, 0xFF]),
        Color::Blue | Color::LightBlue => Some([0x7A, 0xA2, 0xF7, 0xFF]),
        Color::Green | Color::LightGreen => Some([0x9E, 0xCE, 0x6A, 0xFF]),
        Color::Yellow | Color::LightYellow => Some([0xE0, 0xAF, 0x68, 0xFF]),
        Color::Red | Color::LightRed => Some([0xF7, 0x76, 0x8E, 0xFF]),
        Color::Magenta | Color::LightMagenta => Some([0xBB, 0x9A, 0xF7, 0xFF]),
        Color::Rgb(r, g, b) => Some([r, g, b, 0xFF]),
        Color::Indexed(_) => Some([0xC0, 0xCA, 0xF5, 0xFF]),
    }
}

fn draw_box_char(
    pixmap: &mut Pixmap,
    sym: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: [u8; 4],
) -> bool {
    let mx = x + (w / 2.0).floor();
    let my = y + (h / 2.0).floor();
    let t = 1.5;
    match sym {
        "─" => draw_rect(pixmap, x, my, w, t, color),
        "│" => draw_rect(pixmap, mx, y, t, h, color),
        "┌" | "╭" => {
            draw_rect(pixmap, mx, my, w - (mx - x), t, color);
            draw_rect(pixmap, mx, my, t, h - (my - y), color);
        }
        "┐" | "╮" => {
            draw_rect(pixmap, x, my, mx - x + t, t, color);
            draw_rect(pixmap, mx, my, t, h - (my - y), color);
        }
        "└" | "╰" => {
            draw_rect(pixmap, mx, my, w - (mx - x), t, color);
            draw_rect(pixmap, mx, y, t, my - y + t, color);
        }
        "┘" | "╯" => {
            draw_rect(pixmap, x, my, mx - x + t, t, color);
            draw_rect(pixmap, mx, y, t, my - y + t, color);
        }
        "├" => {
            draw_rect(pixmap, mx, y, t, h, color);
            draw_rect(pixmap, mx, my, w - (mx - x), t, color);
        }
        "┤" => {
            draw_rect(pixmap, mx, y, t, h, color);
            draw_rect(pixmap, x, my, mx - x + t, t, color);
        }
        "┬" => {
            draw_rect(pixmap, x, my, w, t, color);
            draw_rect(pixmap, mx, my, t, h - (my - y), color);
        }
        "┴" => {
            draw_rect(pixmap, x, my, w, t, color);
            draw_rect(pixmap, mx, y, t, my - y + t, color);
        }
        _ => return false,
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn draw_text_at(
    pixmap: &mut Pixmap,
    font_system: &mut FontSystem,
    scale_ctx: &mut ScaleContext,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    color: [u8; 4],
    family: Option<&str>,
    weight: Weight,
) {
    let mut attrs = Attrs::new().weight(weight);
    if let Some(fam) = family {
        attrs = attrs.family(Family::Name(fam));
    }
    let mut buffer = Buffer::new(font_system, Metrics::new(size, size * 1.25));
    buffer.set_size(None, None);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let Some(run) = buffer.layout_runs().next() else {
        return;
    };
    let baseline = y + run.line_y;
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let pixels = pixmap.data_mut();
    let wght_tag = swash::Tag::from_be_bytes(*b"wght");

    for glyph in run.glyphs {
        let physical = glyph.physical((x, baseline), 1.0);
        let Some(font) =
            font_system.get_font(physical.cache_key.font_id, physical.cache_key.font_weight)
        else {
            continue;
        };
        let swash_font = font.as_swash();
        let mut builder = scale_ctx
            .builder(swash_font)
            .size(f32::from_bits(physical.cache_key.font_size_bits))
            .hint(true);
        if swash_font.variations().find_by_tag(wght_tag).is_some() {
            builder = builder.variations(&[("wght", 400.0)]);
        }
        let mut scaler = builder.build();
        let Some(image) = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .offset(Vector::new(
            physical.cache_key.x_bin.as_float(),
            physical.cache_key.y_bin.as_float(),
        ))
        .render(&mut scaler, physical.cache_key.glyph_id) else {
            continue;
        };
        let gx = physical.x + image.placement.left;
        let gy = physical.y - image.placement.top;
        let gw = image.placement.width as i32;
        let gh = image.placement.height as i32;
        if image.content != Content::Mask {
            continue;
        }
        for row in 0..gh {
            let py = gy + row;
            if py < 0 || py >= ph {
                continue;
            }
            for col in 0..gw {
                let px = gx + col;
                if px < 0 || px >= pw {
                    continue;
                }
                let cov = image.data[(row * gw + col) as usize] as u32;
                if cov == 0 {
                    continue;
                }
                let idx = ((py * pw + px) * 4) as usize;
                let a = (cov * color[3] as u32) / 255;
                let keep = 255 - a;
                for c in 0..3 {
                    pixels[idx + c] =
                        ((color[c] as u32 * a + pixels[idx + c] as u32 * keep) / 255) as u8;
                }
                pixels[idx + 3] = 0xFF;
            }
        }
    }
}

fn load_terminal_fonts() -> FontSystem {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    for dir in font_dirs() {
        db.load_fonts_dir(&dir);
    }
    FontSystem::new_with_locale_and_db("zh-CN".to_string(), db)
}

fn pick_family(db: &fontdb::Database, preferred: &[&str]) -> Option<String> {
    for &fam in preferred {
        if db
            .faces()
            .any(|f| f.style == fontdb::Style::Normal && f.families.iter().any(|(n, _)| n == fam))
        {
            return Some(fam.to_string());
        }
    }
    None
}

fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut confs = vec![PathBuf::from("/etc/fonts/fonts.conf")];
    if let Ok(entries) = std::fs::read_dir("/etc/fonts/conf.d") {
        for e in entries.flatten() {
            if e.path().extension().is_some_and(|x| x == "conf") {
                confs.push(e.path());
            }
        }
    }
    for conf in confs {
        if let Ok(text) = std::fs::read_to_string(&conf) {
            let mut rest = text.as_str();
            while let Some(s) = rest.find("<dir") {
                let after = &rest[s + 4..];
                let Some(gt) = after.find('>') else { break };
                let body = &after[gt + 1..];
                let Some(end) = body.find("</dir>") else {
                    break;
                };
                let val = body[..end].trim();
                rest = &body[end + 6..];
                if !val.is_empty() && Path::new(val).is_dir() {
                    dirs.push(PathBuf::from(val));
                }
            }
        }
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

fn draw_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, rgba: [u8; 4]) {
    let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    pixmap.fill_rect(rect, &paint, Transform::identity(), None);
}

fn draw_circle(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
    let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn draw_round_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, rgba: [u8; 4]) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
fn stroke_round_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    rgba: [u8; 4],
) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    let stroke = tiny_skia::Stroke {
        width,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn write_png(
    path: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(dir) = Path::new(path).parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut encoder = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(path)?),
        width,
        height,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}
