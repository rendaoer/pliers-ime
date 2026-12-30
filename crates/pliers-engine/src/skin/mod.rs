//! 自定义皮肤系统：支持独立皮肤文件（`~/.config/pliers/skins/<name>.toml`）
//! 与 `config.toml` 中 `[popup]` / `[popup.colors]` 内联覆盖。
//!
//! 优先级从低到高：内置主题基准 → 自定义皮肤文件 → `config.toml` 内联覆盖。

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::{PopupConfig, expand};

#[cfg(test)]
mod tests;
mod themes;

/// 跟随系统配色主题的关键字（浅色系统用 `light`，深色系统自动切 `dark`）
pub const THEME_AUTO: &str = "auto";

/// 系统配色偏好（对应 XDG Desktop Portal `org.freedesktop.appearance.color-scheme`）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SystemColorScheme {
    /// 浅色或未指定偏好（默认回退浅色）
    #[default]
    Light,
    /// 深色偏好（portal `color-scheme == 1`）
    Dark,
}

impl SystemColorScheme {
    /// 解析 XDG Desktop Portal `org.freedesktop.appearance.color-scheme`：
    /// `0` = 无偏好，`1` = 偏好深色，`2` = 偏好浅色。无偏好时默认浅色。
    pub const fn from_portal_value(value: u32) -> Self {
        match value {
            1 => Self::Dark,
            _ => Self::Light,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// 对应的内置主题名
    pub const fn theme_name(self) -> &'static str {
        self.as_str()
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Light => "浅色",
            Self::Dark => "深色",
        }
    }
}

/// 是否为「跟随系统」主题值（兼容 `auto` / `system` / `跟随系统`）
pub fn is_auto_theme(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "auto" | "system" | "跟随系统"
    )
}

/// 内置候选框主题名列表（不含 `auto`）
pub const BUILTIN_THEMES: &[&str] = &[
    "light",
    "dark",
    "catppuccin-mocha",
    "catppuccin-latte",
    "nord",
    "tokyo-night",
    "gruvbox-dark",
];

/// 候选框排列方向
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PopupLayout {
    /// 横排（默认）：候选水平排成一行
    #[default]
    Horizontal,
    /// 竖排：候选逐行纵向排列，选中项铺满整行
    Vertical,
}

impl PopupLayout {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "horizontal" | "h" | "横排" | "横向" => Ok(Self::Horizontal),
            "vertical" | "v" | "竖排" | "纵向" => Ok(Self::Vertical),
            other => Err(format!(
                "不认识的布局 {other:?}（只认 horizontal（横排）/ vertical（竖排））"
            )),
        }
    }
}

/// 皮肤颜色表（直通 RGBA）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkinColors {
    pub bg: [u8; 4],
    pub fg: [u8; 4],
    pub dim: [u8; 4],
    pub sel_bg: [u8; 4],
    pub sel_fg: [u8; 4],
    pub sel_dim: [u8; 4],
    pub border: [u8; 4],
    /// 框内预编辑编码文字颜色（`show_preedit = true` 时）
    pub preedit: [u8; 4],
}

/// 颜色覆盖（TOML 中的 `[colors]` / `[popup.colors]`，每项可选）
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct ColorOverrides {
    pub bg: Option<String>,
    pub fg: Option<String>,
    pub dim: Option<String>,
    pub sel_bg: Option<String>,
    pub sel_fg: Option<String>,
    pub sel_dim: Option<String>,
    pub border: Option<String>,
    pub preedit: Option<String>,
}

impl ColorOverrides {
    pub fn apply(&self, target: &mut SkinColors) -> Result<(), String> {
        if let Some(v) = &self.bg {
            target.bg = parse_hex_color(v).map_err(|e| format!("colors.bg：{e}"))?;
        }
        if let Some(v) = &self.fg {
            target.fg = parse_hex_color(v).map_err(|e| format!("colors.fg：{e}"))?;
        }
        if let Some(v) = &self.dim {
            target.dim = parse_hex_color(v).map_err(|e| format!("colors.dim：{e}"))?;
        }
        if let Some(v) = &self.sel_bg {
            target.sel_bg = parse_hex_color(v).map_err(|e| format!("colors.sel_bg：{e}"))?;
        }
        if let Some(v) = &self.sel_fg {
            target.sel_fg = parse_hex_color(v).map_err(|e| format!("colors.sel_fg：{e}"))?;
        }
        if let Some(v) = &self.sel_dim {
            target.sel_dim = parse_hex_color(v).map_err(|e| format!("colors.sel_dim：{e}"))?;
        }
        if let Some(v) = &self.border {
            target.border = parse_hex_color(v).map_err(|e| format!("colors.border：{e}"))?;
        }
        if let Some(v) = &self.preedit {
            target.preedit = parse_hex_color(v).map_err(|e| format!("colors.preedit：{e}"))?;
        }
        Ok(())
    }
}

/// 解析 `#RGB` / `#RGBA` / `#RRGGBB` / `#RRGGBBAA` 颜色值
pub fn parse_hex_color(raw: &str) -> Result<[u8; 4], String> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    let parse_byte = |s: &str| {
        u8::from_str_radix(s, 16)
            .map_err(|_| format!("颜色格式不对 {raw:?}（支持 #RGB / #RGBA / #RRGGBB / #RRGGBBAA）"))
    };
    match hex.len() {
        3 => {
            let r = parse_byte(&hex[0..1])? * 17;
            let g = parse_byte(&hex[1..2])? * 17;
            let b = parse_byte(&hex[2..3])? * 17;
            Ok([r, g, b, 0xFF])
        }
        4 => {
            let r = parse_byte(&hex[0..1])? * 17;
            let g = parse_byte(&hex[1..2])? * 17;
            let b = parse_byte(&hex[2..3])? * 17;
            let a = parse_byte(&hex[3..4])? * 17;
            Ok([r, g, b, a])
        }
        6 => Ok([
            parse_byte(&hex[0..2])?,
            parse_byte(&hex[2..4])?,
            parse_byte(&hex[4..6])?,
            0xFF,
        ]),
        8 => Ok([
            parse_byte(&hex[0..2])?,
            parse_byte(&hex[2..4])?,
            parse_byte(&hex[4..6])?,
            parse_byte(&hex[6..8])?,
        ]),
        _ => Err(format!(
            "颜色格式不对 {raw:?}（支持 #RGB / #RGBA / #RRGGBB / #RRGGBBAA）"
        )),
    }
}

/// 独立皮肤文件结构（`~/.config/pliers/skins/<name>.toml`）
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SkinFile {
    pub name: Option<String>,
    pub description: Option<String>,
    /// 继承的内置主题基准（默认 `"light"`）
    pub extends: Option<String>,
    pub layout: Option<PopupLayout>,
    pub font: Option<String>,
    pub font_size: Option<f32>,
    pub index_size: Option<f32>,
    pub radius: Option<f32>,
    pub item_radius: Option<f32>,
    pub border_width: Option<f32>,
    pub padding: Option<f32>,
    pub item_padding: Option<f32>,
    pub gap: Option<f32>,
    pub show_preedit: Option<bool>,
    pub preedit_pinyin: Option<bool>,
    pub shadow: Option<bool>,
    #[serde(default)]
    pub colors: ColorOverrides,
}

/// 最终合并好的皮肤渲染参数（供 `pliers-popup::Painter` 使用）
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSkin {
    pub name: String,
    pub colors: SkinColors,
    pub layout: PopupLayout,
    /// 可选自定义字体（文件路径或字体家族名）
    pub font: Option<String>,
    pub font_size: f32,
    pub index_size: f32,
    pub radius: f32,
    pub item_radius: f32,
    pub border_width: f32,
    pub padding: f32,
    pub item_padding: f32,
    pub gap: f32,
    pub show_preedit: bool,
    /// 开启 `show_preedit` 时，在双拼编码栏右侧额外显示解码拼音提示（如 `ni hc · ni hao`）
    pub preedit_pinyin: bool,
    /// 是否绘制候选框外围柔和底部阴影（默认关闭，保持紧凑无外边距；开启后浮起层次更明显）
    pub shadow: bool,
    /// 如果来自外部皮肤文件，记录路径用于热监听
    pub source_path: Option<PathBuf>,
}

impl Default for ResolvedSkin {
    fn default() -> Self {
        Self::from_builtin("light").expect("light 内置主题必存在")
    }
}

impl ResolvedSkin {
    pub fn from_builtin(name: &str) -> Option<Self> {
        let colors = SkinColors::builtin(name)?;
        Some(Self {
            name: name.trim().to_ascii_lowercase(),
            colors,
            layout: PopupLayout::Horizontal,
            font: None,
            font_size: 19.0,
            index_size: 12.0,
            radius: 12.0,
            item_radius: 7.0,
            border_width: 1.0,
            padding: 6.0,
            item_padding: 10.0,
            gap: 4.0,
            show_preedit: false,
            preedit_pinyin: false,
            shadow: false,
            source_path: None,
        })
    }

    fn apply_skin_file(&mut self, file: &SkinFile) -> Result<(), String> {
        if let Some(extends) = &file.extends {
            let base = SkinColors::builtin(extends).ok_or_else(|| {
                format!(
                    "皮肤继承的内置主题 {extends:?} 不存在（可选：{}）",
                    BUILTIN_THEMES.join(" / ")
                )
            })?;
            self.colors = base;
        }
        file.colors.apply(&mut self.colors)?;
        if let Some(layout) = file.layout {
            self.layout = layout;
        }
        if let Some(font) = &file.font {
            self.font = (!font.trim().is_empty()).then(|| font.trim().to_string());
        }
        if let Some(v) = file.font_size {
            self.font_size = v.clamp(10.0, 48.0);
        }
        if let Some(v) = file.index_size {
            self.index_size = v.clamp(8.0, 32.0);
        }
        if let Some(v) = file.radius {
            self.radius = v.clamp(0.0, 32.0);
        }
        if let Some(v) = file.item_radius {
            self.item_radius = v.clamp(0.0, 24.0);
        }
        if let Some(v) = file.border_width {
            self.border_width = v.clamp(0.0, 8.0);
        }
        if let Some(v) = file.padding {
            self.padding = v.clamp(0.0, 32.0);
        }
        if let Some(v) = file.item_padding {
            self.item_padding = v.clamp(2.0, 32.0);
        }
        if let Some(v) = file.gap {
            self.gap = v.clamp(0.0, 24.0);
        }
        if let Some(v) = file.show_preedit {
            self.show_preedit = v;
        }
        if let Some(v) = file.preedit_pinyin {
            self.preedit_pinyin = v;
        }
        if let Some(v) = file.shadow {
            self.shadow = v;
        }
        Ok(())
    }
}

/// 自定义皮肤目录：`~/.config/pliers/skins`
pub fn skins_dir() -> PathBuf {
    crate::config::config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("skins")
}

/// 按名字推算自定义皮肤文件路径
pub fn skin_file_path(name: &str) -> PathBuf {
    let trimmed = name.trim();
    if trimmed.contains('/') || trimmed.ends_with(".toml") || trimmed.starts_with("~/") {
        expand(trimmed)
    } else {
        skins_dir().join(format!("{trimmed}.toml"))
    }
}

/// 皮肤列表条目（给 `pliers skin list` 用）
#[derive(Debug, Clone)]
pub struct SkinEntry {
    pub name: String,
    pub builtin: bool,
    pub description: String,
    pub layout: PopupLayout,
    pub path: Option<PathBuf>,
}

/// 列出所有可用皮肤：跟随系统 + 7 套内置主题 + `~/.config/pliers/skins/*.toml`
pub fn list_skins() -> Vec<SkinEntry> {
    let mut out: Vec<SkinEntry> = [
        ("auto", "跟随系统（默认浅色，系统切深色自动切 dark）"),
        ("light", "清透浅色（柔白底 + 淡冰蓝微光胶囊）"),
        ("dark", "静谧深色（深石墨底 + 星蓝微光胶囊）"),
        (
            "catppuccin-mocha",
            "Catppuccin Mocha（午夜深紫 + 薰衣草高亮）",
        ),
        (
            "catppuccin-latte",
            "Catppuccin Latte（奶油浅白 + 淡紫罗兰胶囊）",
        ),
        ("nord", "Nord（北极蓝灰 + 冰川青高亮）"),
        ("tokyo-night", "Tokyo Night（深靛夜色 + 星辉蓝高亮）"),
        ("gruvbox-dark", "Gruvbox Dark（复古暖棕 + 琥珀金高亮）"),
    ]
    .into_iter()
    .map(|(name, desc)| SkinEntry {
        name: name.to_string(),
        builtin: true,
        description: desc.to_string(),
        layout: PopupLayout::Horizontal,
        path: None,
    })
    .collect();

    let dir = skins_dir();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        files.sort();
        for path in files {
            let fallback_name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if fallback_name.is_empty() {
                continue;
            }
            let parsed = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| toml::from_str::<SkinFile>(&text).ok());
            let (desc, layout) = match parsed {
                Some(file) => (
                    file.description.unwrap_or_else(|| "自定义皮肤".to_string()),
                    file.layout.unwrap_or_default(),
                ),
                None => (
                    "自定义皮肤（解析失败，请检查 TOML）".to_string(),
                    PopupLayout::Horizontal,
                ),
            };
            // 若用户自定义了与内置同名的皮肤文件，替换展示
            if let Some(existing) = out.iter_mut().find(|e| e.name == fallback_name) {
                existing.builtin = false;
                existing.description = format!("{desc}（覆盖内置）");
                existing.layout = layout;
                existing.path = Some(path);
            } else {
                out.push(SkinEntry {
                    name: fallback_name,
                    builtin: false,
                    description: desc,
                    layout,
                    path: Some(path),
                });
            }
        }
    }
    out
}

/// 皮肤名是否有效（`auto`、内置名，或对应的自定义皮肤文件存在）
pub fn skin_exists(name: &str) -> bool {
    is_auto_theme(name) || SkinColors::builtin(name).is_some() || skin_file_path(name).is_file()
}

/// 从 `[popup]` 配置解析出最终渲染用的 [`ResolvedSkin`]（未指定系统主题时默认浅色）
pub fn resolve(popup: &PopupConfig) -> Result<ResolvedSkin, String> {
    resolve_with_system(popup, SystemColorScheme::Light)
}

/// 结合系统配色偏好，从 `[popup]` 配置解析出最终渲染用的 [`ResolvedSkin`]
pub fn resolve_with_system(
    popup: &PopupConfig,
    system: SystemColorScheme,
) -> Result<ResolvedSkin, String> {
    let raw_name = popup.theme.trim();
    let name = if raw_name.is_empty() || is_auto_theme(raw_name) {
        match system {
            SystemColorScheme::Light => popup
                .theme_light
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_auto_theme(s))
                .unwrap_or(system.theme_name()),
            SystemColorScheme::Dark => popup
                .theme_dark
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_auto_theme(s))
                .unwrap_or(system.theme_name()),
        }
    } else {
        raw_name
    };

    // 优先检查是否存在自定义皮肤文件（允许同名覆盖内置），否则找内置主题
    let candidate_file = skin_file_path(name);
    let mut skin = if candidate_file.is_file() {
        let text = std::fs::read_to_string(&candidate_file)
            .map_err(|e| format!("读不了皮肤文件 {}：{e}", candidate_file.display()))?;
        let file: SkinFile = toml::from_str(&text)
            .map_err(|e| format!("皮肤文件 {} 语法有误：{e}", candidate_file.display()))?;
        let mut resolved = ResolvedSkin {
            name: file.name.clone().unwrap_or_else(|| name.to_string()),
            source_path: Some(candidate_file),
            ..ResolvedSkin::default()
        };
        resolved.apply_skin_file(&file)?;
        resolved
    } else if let Some(builtin) = ResolvedSkin::from_builtin(name) {
        builtin
    } else {
        return Err(format!(
            "找不到皮肤 {name:?}（内置：{}；自定义皮肤放在 {}）",
            BUILTIN_THEMES.join(" / "),
            skins_dir().display()
        ));
    };

    // 叠加 config.toml 中 `[popup]` 的内联覆盖
    if let Some(layout) = popup.layout {
        skin.layout = layout;
    }
    if let Some(font) = &popup.font
        && !font.trim().is_empty()
    {
        skin.font = Some(font.trim().to_string());
    }
    if let Some(v) = popup.font_size {
        skin.font_size = v.clamp(10.0, 48.0);
    }
    if let Some(v) = popup.index_size {
        skin.index_size = v.clamp(8.0, 32.0);
    }
    if let Some(v) = popup.radius {
        skin.radius = v.clamp(0.0, 32.0);
    }
    if let Some(v) = popup.item_radius {
        skin.item_radius = v.clamp(0.0, 24.0);
    }
    if let Some(v) = popup.border_width {
        skin.border_width = v.clamp(0.0, 8.0);
    }
    if let Some(v) = popup.padding {
        skin.padding = v.clamp(0.0, 32.0);
    }
    if let Some(v) = popup.item_padding {
        skin.item_padding = v.clamp(2.0, 32.0);
    }
    if let Some(v) = popup.gap {
        skin.gap = v.clamp(0.0, 24.0);
    }
    if let Some(v) = popup.show_preedit {
        skin.show_preedit = v;
    }
    if let Some(v) = popup.preedit_pinyin {
        skin.preedit_pinyin = v;
    }
    if let Some(v) = popup.shadow {
        skin.shadow = v;
    }
    popup.colors.apply(&mut skin.colors)?;

    Ok(skin)
}

/// 生成一份带注释的自定义皮肤模板（`pliers skin create` 用）
pub fn skin_template(name: &str, base: &str, layout: PopupLayout) -> String {
    let c = SkinColors::builtin(base).unwrap_or_else(SkinColors::light);
    let show_preedit = layout == PopupLayout::Vertical;
    format!(
        r#"# pliers 自定义皮肤：{name}
# 启用方式：pliers skin use {name}
# 保存此文件后，运行中的 pliers 会在 1 秒内自动热更新。

name = "{name}"
description = "基于 {base} 定制的皮肤"
extends = "{base}"

# 布局方向：horizontal（横排）| vertical（竖排）
layout = "{layout}"
# 是否在候选框顶部显示当前输入的编码（竖排推荐开启）
show_preedit = {show_preedit}
# 开启编码栏时，双拼模式是否在编码旁附带解码后的全拼提示
# preedit_pinyin = false
# 是否绘制候选框外围柔和底部阴影
# shadow = false

# 可选：指定字体家族名或字体文件路径（如 "Noto Sans CJK SC" 或 "~/.local/share/fonts/xxx.ttf"）
# font = ""

# 尺寸与圆角（逻辑像素）
font_size = 19.0
index_size = 12.0
radius = 12.0
item_radius = 7.0
border_width = 1.0
padding = 6.0
item_padding = 10.0
gap = 4.0

# 配色表（支持 #RGB / #RGBA / #RRGGBB / #RRGGBBAA）
[colors]
bg = "{bg}"
fg = "{fg}"
dim = "{dim}"
sel_bg = "{sel_bg}"
sel_fg = "{sel_fg}"
sel_dim = "{sel_dim}"
border = "{border}"
preedit = "{preedit}"
"#,
        layout = layout.as_str(),
        bg = SkinColors::hex(c.bg),
        fg = SkinColors::hex(c.fg),
        dim = SkinColors::hex(c.dim),
        sel_bg = SkinColors::hex(c.sel_bg),
        sel_fg = SkinColors::hex(c.sel_fg),
        sel_dim = SkinColors::hex(c.sel_dim),
        border = SkinColors::hex(c.border),
        preedit = SkinColors::hex(c.preedit),
    )
}
