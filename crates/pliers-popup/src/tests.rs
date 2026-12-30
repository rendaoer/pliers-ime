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
        ..Preedit::default()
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
    assert_eq!(painter.skin().name, "light");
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
    let painter = Painter::from_skin(ResolvedSkin::from_builtin("dark").unwrap());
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
    assert!(
        normal[0] < 50 && normal[2] < 50,
        "没选中就是深石墨底：{normal:?}"
    );
}

#[test]
fn 选中项的序号在深色胶囊上看得清() {
    let painter = Painter::from_skin(ResolvedSkin::from_builtin("dark").unwrap());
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
    let painter = Painter::from_skin(ResolvedSkin::from_builtin("dark").unwrap());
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
    assert!(
        pill > 500,
        "右边该有一大块柔蓝胶囊（选中的那个），实际 {pill}"
    );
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
        let skin = ResolvedSkin::from_builtin(name).unwrap_or_else(|| panic!("缺少皮肤 {name}"));
        assert_eq!(skin.name, *name);
    }
    assert!(ResolvedSkin::from_builtin("nonexistent").is_none());

    let input = preedit(&["你好", "世界"], 0);
    let dark = Painter::from_skin(ResolvedSkin::from_builtin("dark").unwrap()).render(&input, 1);
    let light = Painter::from_skin(ResolvedSkin::from_builtin("light").unwrap()).render(&input, 1);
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
    assert_eq!(
        three.pixels.len(),
        (three.width * three.height * 4) as usize
    );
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

#[test]
fn 分数缩放渲染尺寸按比例精确对齐() {
    let painter = Painter::new();
    let base = painter.render_scaled(&preedit(&["你好", "世界"], 0), 1.0);
    let frac = painter.render_scaled(&preedit(&["你好", "世界"], 0), 1.5);
    assert!(frac.width > base.width && frac.width < base.width * 2);
    assert!(frac.height > base.height && frac.height < base.height * 2);
    assert_eq!(frac.logical_height, HEIGHT as i32);
    assert_eq!(frac.pixels.len(), (frac.width * frac.height * 4) as usize);
}

#[test]
fn 开启阴影后增加柔和投影外边距且四角保持透明() {
    let base = ResolvedSkin::from_builtin("light").unwrap();
    let mut with_shadow = base.clone();
    with_shadow.shadow = true;

    let input = preedit(&["你好", "世界"], 0);
    let plain = Painter::from_skin(base).render(&input, 1);
    let shadowed = Painter::from_skin(with_shadow).render(&input, 1);
    assert!(shadowed.width > plain.width);
    assert!(shadowed.height > plain.height);
    assert_eq!(at(&shadowed, 0, 0)[3], 0, "阴影画布最外角仍应透明");
    // 底部投影区应有柔和半透明暗影像素
    let bottom_shadow = at(&shadowed, shadowed.width / 2, shadowed.height - 4);
    assert!(
        bottom_shadow[3] > 0 && bottom_shadow[3] < 120,
        "底部应有克制的半透明阴影：{bottom_shadow:?}"
    );
}

#[test]
fn 超长候选截断时追加省略号且双拼编码提示正常渲染() {
    assert_eq!(
        layout::truncate_with_ellipsis("一二三四五六七八九十", 6),
        "一二三四五…"
    );
    assert_eq!(layout::truncate_with_ellipsis("你好", 6), "你好");

    let mut skin = ResolvedSkin::from_builtin("dark").unwrap();
    skin.show_preedit = true;
    skin.preedit_pinyin = true;
    let painter = Painter::from_skin(skin);

    let mut p = preedit(&["你好", "拟好"], 0);
    p.text = "nihc".to_string();
    p.display_text = Some("ni hc".to_string());
    p.display_cursor_byte = Some(5);
    p.pinyin_hint = Some("ni hao".to_string());

    let plain_p = Preedit {
        pinyin_hint: None,
        ..p.clone()
    };
    let with_hint = painter.render(&p, 1);
    let without_hint = painter.render(&plain_p, 1);
    assert!(
        with_hint.width >= without_hint.width,
        "开启双拼全拼提示后编码栏可容纳提示"
    );
}
