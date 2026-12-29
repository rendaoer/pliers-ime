use std::path::PathBuf;

use super::discover::{
    attr, extra_font_dirs, find_emoji_font_files, parse_fontconfig_dirs,
    parse_fontconfig_sans_prefer,
};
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
    // 彩绘表情与 ZWJ 组合表情（安装 Noto Color Emoji 时应优先产出全彩 RGBA 位图而非单色线框）
    if font.covers_text("👍") {
        let rasters = font.glyphs("👍", 20.0);
        assert!(!rasters.is_empty());
    }
    if font.covers_text("😂") {
        let rasters = font.glyphs("😂", 20.0);
        assert!(!rasters.is_empty());
        if !find_emoji_font_files(&extra_font_dirs()).is_empty() {
            assert!(
                rasters
                    .iter()
                    .any(|r| matches!(r.pixels, RasterPixels::Rgba(_))),
                "装有彩色 Emoji 字体时，😂 应渲染为彩色 RGBA 位图"
            );
        }
    }
}

#[test]
fn 解析_fontconfig_无衬线首选字体() {
    let text = r#"<fontconfig>
      <alias binding="same">
        <family>sans-serif</family>
        <prefer>
          <family>Noto Sans CJK SC</family>
          <family>LXGW WenKai</family>
        </prefer>
      </alias>
      <alias>
        <family>monospace</family>
        <prefer>
          <family>JetBrainsMono Nerd Font</family>
        </prefer>
      </alias>
    </fontconfig>"#;
    let mut out = Vec::new();
    parse_fontconfig_sans_prefer(text, &mut out);
    assert_eq!(out, ["Noto Sans CJK SC", "LXGW WenKai"]);
}

#[test]
fn 扫描中文字体列表且默认字体实际命中主家族() {
    let fonts = list_chinese_fonts();
    if fonts.is_empty() {
        return;
    }
    assert!(
        fonts[0].is_default,
        "首项应标为默认推荐字体：{fonts:?}"
    );
    let Some(font) = Font::load_with(Some(&fonts[0].family)) else {
        panic!("应能加载扫描出的默认字体 {}", fonts[0].family);
    };
    assert_eq!(font.name(), fonts[0].family);
    // 验证 cosmic-text 实际整形「你」时命中的就是主字体家族（而非误落到 JP 等宽回退）
    let mut state = font.state.lock().unwrap();
    let mut buffer = Buffer::new(&mut state.font_system, Metrics::new(20.0, 28.0));
    buffer.set_size(None, None);
    buffer.set_text("你好", &font.attrs(), Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut state.font_system, false);
    let run = buffer.layout_runs().next().expect("应产出整形行");
    let face = state
        .font_system
        .db()
        .face(run.glyphs[0].font_id)
        .expect("应找到字面");
    assert!(
        face.families.iter().any(|(f, _)| f == &fonts[0].family),
        "期望命中主家族 {}，实际命中 {:?}",
        fonts[0].family,
        face.families
    );
}
