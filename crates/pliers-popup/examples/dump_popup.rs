//! 把候选框画成 PNG —— 不开输入法、不用合成器，直接看长相：
//!
//! ```text
//! cargo run -p pliers-popup --example dump_popup [输出路径]
//! ```
//!
//! 默认写到 `target/popup.png`。输出会放大 3 倍，底下垫棋盘格：
//! 能一眼看出哪里是透明的（圆角、框底那点半透明）。

use pliers_popup::{Image, Painter, PopupLayout, Preedit, ResolvedSkin};

/// 输出放大几倍
const ZOOM: u32 = 3;
/// 棋盘格边长（放大后的像素）
const CHECKER: u32 = 12;
/// 每行之间留多少空隙
const MARGIN: u32 = 16;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--themes") {
        let path = args
            .get(1)
            .cloned()
            .unwrap_or_else(|| "target/themes.png".to_string());
        dump_all_themes(&path);
        return;
    }
    if args.first().map(String::as_str) == Some("--hero") {
        let path = args
            .get(1)
            .cloned()
            .unwrap_or_else(|| "docs/assets/popup.png".to_string());
        dump_hero(&path);
        return;
    }

    let path = args
        .first()
        .cloned()
        .unwrap_or_else(|| "target/popup.png".to_string());

    let painter = Painter::new();
    println!("找到字体：{}", painter.has_font());

    // 几组典型输入：主候选、换了候选、只有原文、候选多到快满
    let cases: Vec<(&str, Preedit)> = vec![
        (
            "nihao（主候选）",
            composition("nihao", &["你好", "尼好", "妮好", "拟好"], 0),
        ),
        (
            "nihao（选中第 3 个）",
            composition("nihao", &["你好", "尼好", "妮好", "拟好"], 2),
        ),
        (
            "ni（5 个候选）",
            composition("ni", &["你", "尼", "泥", "拟", "逆"], 0),
        ),
        ("ni（第 2 页 / 共 7 页，右下角是页码）", {
            let mut preedit = composition("ni", &["你", "尼", "泥", "拟", "逆"], 2);
            preedit.page = 1;
            preedit.pages = 7;
            preedit
        }),
        (
            "aaaa（查不到，只显示原文）",
            composition("aaaa", &["aaaa"], 0),
        ),
    ];

    let mut images: Vec<Image> = cases
        .iter()
        .map(|(_, preedit)| painter.render(preedit, 1))
        .collect();
    // 最后两行是中英文切换提示（不带序号的那种）
    let images_notice: Vec<(&str, Image)> = vec![
        ("切到中文的提示", painter.render_notice("中", 1)),
        ("切到英文的提示", painter.render_notice("英", 1)),
    ];
    let labels: Vec<&str> = cases
        .iter()
        .map(|(label, _)| *label)
        .chain(images_notice.iter().map(|(label, _)| *label))
        .collect();
    images.extend(images_notice.into_iter().map(|(_, image)| image));

    let width = images.iter().map(|i| i.width as u32).max().unwrap_or(1) * ZOOM + 2 * MARGIN;
    let height = images.iter().map(|i| i.height as u32).sum::<u32>() * ZOOM
        + MARGIN * (images.len() as u32 + 1);

    let mut canvas = checkerboard(width, height);
    let mut y = MARGIN;
    for (image, label) in images.iter().zip(&labels) {
        composite(&mut canvas, width, MARGIN, y, image);
        println!("{label}: {}x{} 逻辑像素", image.width, image.height);
        y += image.height as u32 * ZOOM + MARGIN;
    }

    write_png(&path, width, height, &canvas).expect("写 PNG");
    println!("写到 {path}");
}

/// 首页主预览图（2x HiDPI）：上下分栏展示浅色 / 深色默认主题，覆盖汉字 + 彩色 Emoji、
/// 内联计算器 + 金融大写、快捷符号、竖排带编码栏与中英文切换提示
fn dump_hero(path: &str) {
    let build_band = |theme_name: &str,
                      top_row: Preedit,
                      mid_row: Preedit,
                      bot_extra: Preedit,
                      vert_row: Preedit,
                      notice_a: &str,
                      notice_b: &str| {
        let skin_h = ResolvedSkin::from_builtin(theme_name).unwrap();
        let painter_h = Painter::from_skin(skin_h.clone());
        let img_top = painter_h.render(&top_row, 2);
        let img_mid = painter_h.render(&mid_row, 2);
        let img_extra = painter_h.render(&bot_extra, 2);
        let img_na = painter_h.render_notice(notice_a, 2);
        let img_nb = painter_h.render_notice(notice_b, 2);

        let mut skin_v = skin_h;
        skin_v.layout = PopupLayout::Vertical;
        skin_v.show_preedit = true;
        let painter_v = Painter::from_skin(skin_v);
        let img_vert = painter_v.render(&vert_row, 2);
        (img_top, img_mid, img_na, img_nb, img_extra, img_vert)
    };

    // 浅色半区：彩绘 Emoji + 内联计算器（带金融大写）+ 中英混输 + 竖排编码栏 + 中/英提示
    let light_top = {
        let mut p = composition("zan", &["赞", "👍", "暂", "攒", "咱", "簪", "昝"], 0);
        p.page = 0;
        p.pages = 3;
        p
    };
    let light_mid = composition(
        "=128*36",
        &["4608", "128*36=4608", "肆仟陆佰零捌元整"],
        0,
    );
    let light_extra = composition("nix", &["nix", "NixOS", "nginx", "nixpkgs"], 0);
    let light_vert = composition("nihao", &["你好", "拟好", "尼好", "妮好"], 0);
    let light = build_band(
        "light",
        light_top,
        light_mid,
        light_extra,
        light_vert,
        "中",
        "英",
    );

    // 深色半区：整句联想 + 快捷符号面板 + 动态时间 + 竖排彩绘 Emoji + 中/英提示
    let dark_top = {
        let mut p = composition(
            "jtq",
            &["今天天气真好", "今天", "今日", "今", "金", "进"],
            0,
        );
        p.page = 0;
        p.pages = 4;
        p
    };
    let dark_mid = {
        let mut p = composition("/jt", &["→", "←", "↑", "↓", "↔", "↕", "⇒", "⇐"], 0);
        p.page = 0;
        p.pages = 2;
        p
    };
    let dark_extra = composition("shijian", &["时间", "12:30:45", "2026-12-27"], 0);
    let dark_vert = composition("xiaoku", &["笑哭", "😂", "小酷", "小裤"], 1);
    let dark = build_band(
        "dark",
        dark_top,
        dark_mid,
        dark_extra,
        dark_vert,
        "中",
        "英",
    );

    let pad_x = 40u32;
    let pad_y = 36u32;
    let row_gap = 22u32;
    let col_gap = 32u32;
    let notice_gap = 16u32;

    let band_dims = |b: &(Image, Image, Image, Image, Image, Image)| {
        let bot_w = b.2.width as u32 + notice_gap + b.3.width as u32 + notice_gap + b.4.width as u32;
        let left_w = (b.0.width as u32).max(b.1.width as u32).max(bot_w);
        let left_h =
            b.0.height as u32 + row_gap + b.1.height as u32 + row_gap + (b.2.height as u32).max(b.4.height as u32);
        let right_w = b.5.width as u32;
        let right_h = b.5.height as u32;
        (
            pad_x * 2 + left_w + col_gap + right_w,
            pad_y * 2 + left_h.max(right_h),
            left_w,
        )
    };

    let (lw, lh, l_left_w) = band_dims(&light);
    let (dw, dh, d_left_w) = band_dims(&dark);
    let width = lw.max(dw);
    let total_height = lh + dh;
    let shared_left_w = l_left_w.max(d_left_w);

    let mut canvas = vec![0u8; (width * total_height * 4) as usize];
    let bands = [
        ([0xEB, 0xF0, 0xF7, 0xFF], 0u32, lh, &light),
        ([0x12, 0x15, 0x1D, 0xFF], lh, dh, &dark),
    ];

    for (backdrop, y0, bh, b) in bands {
        for y in y0..(y0 + bh) {
            for x in 0..width {
                let j = ((y * width + x) * 4) as usize;
                canvas[j..j + 4].copy_from_slice(&backdrop);
            }
        }
        // 中间一条极淡分割线
        if y0 > 0 {
            for x in 0..width {
                let j = ((y0 * width + x) * 4) as usize;
                canvas[j..j + 4].copy_from_slice(&[0x28, 0x2E, 0x3C, 0xFF]);
            }
        }
        let bot_h = (b.2.height as u32).max(b.4.height as u32);
        let left_h = b.0.height as u32 + row_gap + b.1.height as u32 + row_gap + bot_h;
        let ly = y0 + (bh - left_h) / 2;
        composite_1x(&mut canvas, width, pad_x, ly, &b.0);
        composite_1x(
            &mut canvas,
            width,
            pad_x,
            ly + b.0.height as u32 + row_gap,
            &b.1,
        );
        let ny = ly + b.0.height as u32 + row_gap + b.1.height as u32 + row_gap;
        composite_1x(&mut canvas, width, pad_x, ny, &b.2);
        let nb_x = pad_x + b.2.width as u32 + notice_gap;
        composite_1x(&mut canvas, width, nb_x, ny, &b.3);
        let ex_x = nb_x + b.3.width as u32 + notice_gap;
        composite_1x(&mut canvas, width, ex_x, ny, &b.4);

        let rx = pad_x + shared_left_w + col_gap;
        let ry = y0 + (bh - b.5.height as u32) / 2;
        composite_1x(&mut canvas, width, rx, ry, &b.5);
    }

    write_png(path, width, total_height, &canvas).expect("写 PNG");
    println!("已输出首页主预览图（{width}x{total_height}）：{path}");
}

/// 一次性渲染全部 7 套内置主题（横排 2x + 竖排带编码栏 2x），放在柔和中灰底上直观对比
fn dump_all_themes(path: &str) {
    let sample = {
        let mut p = composition("zan", &["赞", "👍", "暂", "攒", "咱"], 0);
        p.page = 0;
        p.pages = 5;
        p
    };
    let themes = [
        ("light", [0xEA, 0xEE, 0xF5, 0xFF]),
        ("catppuccin-latte", [0xE6, 0xE9, 0xEF, 0xFF]),
        ("dark", [0x11, 0x13, 0x18, 0xFF]),
        ("catppuccin-mocha", [0x11, 0x11, 0x1B, 0xFF]),
        ("nord", [0x1D, 0x22, 0x2B, 0xFF]),
        ("tokyo-night", [0x10, 0x12, 0x1C, 0xFF]),
        ("gruvbox-dark", [0x18, 0x16, 0x14, 0xFF]),
    ];

    let mut rows: Vec<([u8; 4], Image, Image, Image)> = Vec::new();
    for (name, backdrop) in &themes {
        let skin_h = ResolvedSkin::from_builtin(name).unwrap();
        let painter_h = Painter::from_skin(skin_h.clone());
        let img_h = painter_h.render(&sample, 2);
        let img_n = painter_h.render_notice("中", 2);

        let mut skin_v = skin_h;
        skin_v.layout = PopupLayout::Vertical;
        skin_v.show_preedit = true;
        let painter_v = Painter::from_skin(skin_v);
        let img_v = painter_v.render(&composition("nihao", &["你好", "尼好", "妮好"], 0), 2);
        rows.push((*backdrop, img_h, img_n, img_v));
    }

    let pad = 28u32;
    let gap = 24u32;
    let width = rows
        .iter()
        .map(|(_, h, n, v)| pad * 2 + h.width as u32 + gap + n.width as u32 + gap + v.width as u32)
        .max()
        .unwrap_or(1);
    let band_heights: Vec<u32> = rows
        .iter()
        .map(|(_, h, n, v)| (h.height.max(n.height).max(v.height) as u32) + pad * 2)
        .collect();
    let total_height: u32 = band_heights.iter().sum();

    let mut canvas = vec![0u8; (width * total_height * 4) as usize];
    let mut y0 = 0u32;
    for ((backdrop, img_h, img_n, img_v), band_h) in rows.iter().zip(&band_heights) {
        for y in y0..(y0 + *band_h) {
            for x in 0..width {
                let j = ((y * width + x) * 4) as usize;
                canvas[j..j + 4].copy_from_slice(backdrop);
            }
        }
        let cy = |img: &Image| y0 + (*band_h - img.height as u32) / 2;
        let x_h = pad;
        let x_n = x_h + img_h.width as u32 + gap;
        let x_v = x_n + img_n.width as u32 + gap;
        composite_1x(&mut canvas, width, x_h, cy(img_h), img_h);
        composite_1x(&mut canvas, width, x_n, cy(img_n), img_n);
        composite_1x(&mut canvas, width, x_v, cy(img_v), img_v);
        y0 += *band_h;
    }

    write_png(path, width, total_height, &canvas).expect("写 PNG");
    println!("已输出 7 套内置主题预览：{path}");
}

fn composite_1x(canvas: &mut [u8], canvas_width: u32, x0: u32, y0: u32, image: &Image) {
    for y in 0..image.height as u32 {
        for x in 0..image.width as u32 {
            let i = ((y * image.width as u32 + x) * 4) as usize;
            let (b, g, r, a) = (
                image.pixels[i] as u32,
                image.pixels[i + 1] as u32,
                image.pixels[i + 2] as u32,
                image.pixels[i + 3] as u32,
            );
            let keep = 255 - a;
            let j = (((y0 + y) * canvas_width + (x0 + x)) * 4) as usize;
            for (channel, src) in [r, g, b].into_iter().enumerate() {
                canvas[j + channel] = (src + canvas[j + channel] as u32 * keep / 255) as u8;
            }
            canvas[j + 3] = 0xFF;
        }
    }
}

fn composition(text: &str, candidates: &[&str], selected: usize) -> Preedit {
    Preedit {
        text: text.to_string(),
        cursor_byte: text.len(),
        candidates: candidates.iter().map(|s| s.to_string()).collect(),
        selected,
        page: 0,
        pages: 1,
    }
}

/// 灰白棋盘格当底：候选框哪里透明，这里就能透出来
fn checkerboard(width: u32, height: u32) -> Vec<u8> {
    let mut px = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let dark = (x / CHECKER + y / CHECKER).is_multiple_of(2);
            let v = if dark { 0x66 } else { 0x99 };
            let i = ((y * width + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[v, v, v, 0xFF]);
        }
    }
    px
}

/// 把候选框贴到棋盘格上（放大 ZOOM 倍）。
/// 候选框的像素是**预乘**过的 BGRA，所以直接用 over 公式叠上去就行
fn composite(canvas: &mut [u8], canvas_width: u32, x0: u32, y0: u32, image: &Image) {
    for y in 0..image.height as u32 {
        for x in 0..image.width as u32 {
            let i = ((y * image.width as u32 + x) * 4) as usize;
            let (b, g, r, a) = (
                image.pixels[i] as u32,
                image.pixels[i + 1] as u32,
                image.pixels[i + 2] as u32,
                image.pixels[i + 3] as u32,
            );
            let keep = 255 - a;
            for dy in 0..ZOOM {
                for dx in 0..ZOOM {
                    let (px, py) = (x0 + x * ZOOM + dx, y0 + y * ZOOM + dy);
                    let j = ((py * canvas_width + px) * 4) as usize;
                    // 画布是 RGBA，候选框像素是 BGRA，这里要换回来
                    for (channel, src) in [r, g, b].into_iter().enumerate() {
                        canvas[j + channel] = (src + canvas[j + channel] as u32 * keep / 255) as u8;
                    }
                    canvas[j + 3] = 0xFF;
                }
            }
        }
    }
}

/// 存成 PNG（用 png crate，dev-dependency，不进正式二进制）
fn write_png(
    path: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(dir) = std::path::Path::new(path).parent() {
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
