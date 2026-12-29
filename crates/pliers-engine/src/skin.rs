//! 自定义皮肤系统：支持独立皮肤文件（`~/.config/pliers/skins/<name>.toml`）
//! 与 `config.toml` 中 `[popup]` / `[popup.colors]` 内联覆盖。
//!
//! 优先级从低到高：内置主题基准 → 自定义皮肤文件 → `config.toml` 内联覆盖。

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::{PopupConfig, expand};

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

impl SkinColors {
    /// 静谧石墨深色（系统深色模式默认）：温润深石墨底 + 柔蓝微光选中胶囊
    pub const fn dark() -> Self {
        Self {
            bg: [0x1B, 0x1E, 0x24, 0xF5],
            fg: [0xE6, 0xEB, 0xF2, 0xFF],
            dim: [0x6F, 0x78, 0x89, 0xFF],
            sel_bg: [0x28, 0x39, 0x54, 0xFF],
            sel_fg: [0x8D, 0xC2, 0xFF, 0xFF],
            sel_dim: [0x5E, 0x90, 0xCC, 0xFF],
            border: [0x34, 0x3A, 0x46, 0xF0],
            preedit: [0x8D, 0xC2, 0xFF, 0xFF],
        }
    }

    /// 清透云白浅色（默认）：纯净柔白底 + 淡冰蓝微光选中胶囊
    pub const fn light() -> Self {
        Self {
            bg: [0xFF, 0xFF, 0xFF, 0xF8],
            fg: [0x1E, 0x24, 0x2C, 0xFF],
            dim: [0x94, 0xA0, 0xB2, 0xFF],
            sel_bg: [0xEB, 0xF3, 0xFF, 0xFF],
            sel_fg: [0x14, 0x5E, 0xE6, 0xFF],
            sel_dim: [0x6E, 0xA2, 0xF5, 0xFF],
            border: [0xD8, 0xE0, 0xEB, 0xF0],
            preedit: [0x14, 0x5E, 0xE6, 0xFF],
        }
    }

    /// Catppuccin Mocha：午夜暗蓝底 + 柔紫薰衣草胶囊
    pub const fn catppuccin_mocha() -> Self {
        Self {
            bg: [0x1E, 0x1E, 0x2E, 0xF5],
            fg: [0xCD, 0xD6, 0xF4, 0xFF],
            dim: [0x70, 0x75, 0x8E, 0xFF],
            sel_bg: [0x34, 0x2D, 0x4D, 0xFF],
            sel_fg: [0xCB, 0xA6, 0xF7, 0xFF],
            sel_dim: [0x93, 0x78, 0xC4, 0xFF],
            border: [0x3B, 0x3E, 0x54, 0xF0],
            preedit: [0xF5, 0xC2, 0xE7, 0xFF],
        }
    }

    /// Catppuccin Latte：柔和奶油浅白底 + 淡紫罗兰薄雾胶囊
    pub const fn catppuccin_latte() -> Self {
        Self {
            bg: [0xF7, 0xF8, 0xFC, 0xF8],
            fg: [0x4C, 0x4F, 0x69, 0xFF],
            dim: [0x9C, 0xA0, 0xB0, 0xFF],
            sel_bg: [0xEE, 0xE6, 0xFC, 0xFF],
            sel_fg: [0x7C, 0x3A, 0xED, 0xFF],
            sel_dim: [0xA5, 0x85, 0xF5, 0xFF],
            border: [0xD6, 0xDA, 0xE8, 0xF0],
            preedit: [0x7C, 0x3A, 0xED, 0xFF],
        }
    }

    /// Nord：北极冰川蓝灰底 + 极光冰青胶囊
    pub const fn nord() -> Self {
        Self {
            bg: [0x26, 0x2C, 0x36, 0xF5],
            fg: [0xEC, 0xEF, 0xF4, 0xFF],
            dim: [0x7B, 0x88, 0xA1, 0xFF],
            sel_bg: [0x31, 0x42, 0x54, 0xFF],
            sel_fg: [0x9E, 0xD6, 0xE6, 0xFF],
            sel_dim: [0x6F, 0xA1, 0xB5, 0xFF],
            border: [0x40, 0x4A, 0x5C, 0xF0],
            preedit: [0x8F, 0xBC, 0xBB, 0xFF],
        }
    }

    /// Tokyo Night：深邃靛蓝夜色 + 星辉蓝胶囊
    pub const fn tokyo_night() -> Self {
        Self {
            bg: [0x17, 0x19, 0x25, 0xF5],
            fg: [0xC8, 0xD3, 0xF5, 0xFF],
            dim: [0x63, 0x6D, 0xA6, 0xFF],
            sel_bg: [0x27, 0x32, 0x54, 0xFF],
            sel_fg: [0x82, 0xAA, 0xFF, 0xFF],
            sel_dim: [0x5C, 0x7D, 0xC2, 0xFF],
            border: [0x2E, 0x34, 0x4E, 0xF0],
            preedit: [0xC0, 0x99, 0xFF, 0xFF],
        }
    }

    /// Gruvbox Dark：复古温润炭棕 + 琥珀暖金胶囊
    pub const fn gruvbox_dark() -> Self {
        Self {
            bg: [0x24, 0x21, 0x1F, 0xF5],
            fg: [0xEB, 0xDB, 0xB2, 0xFF],
            dim: [0x92, 0x83, 0x74, 0xFF],
            sel_bg: [0x3E, 0x34, 0x26, 0xFF],
            sel_fg: [0xFA, 0xBD, 0x2F, 0xFF],
            sel_dim: [0xBD, 0x91, 0x2E, 0xFF],
            border: [0x48, 0x41, 0x3B, 0xF0],
            preedit: [0xFE, 0x80, 0x19, 0xFF],
        }
    }

    pub fn builtin(name: &str) -> Option<Self> {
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

    /// 格式化成 `#RRGGBBAA`（不透明时 `#RRGGBB`），用于模板生成
    pub fn hex(rgba: [u8; 4]) -> String {
        if rgba[3] == 0xFF {
            format!("#{:02x}{:02x}{:02x}", rgba[0], rgba[1], rgba[2])
        } else {
            format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                rgba[0], rgba[1], rgba[2], rgba[3]
            )
        }
    }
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
        system.theme_name()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 十六进制颜色解析支持四种长度() {
        assert_eq!(parse_hex_color("#fff").unwrap(), [255, 255, 255, 255]);
        assert_eq!(parse_hex_color("#0f8a").unwrap(), [0, 255, 136, 170]);
        assert_eq!(
            parse_hex_color("#1e1e2e").unwrap(),
            [0x1E, 0x1E, 0x2E, 0xFF]
        );
        assert_eq!(
            parse_hex_color("#1e1e2ef2").unwrap(),
            [0x1E, 0x1E, 0x2E, 0xF2]
        );
        assert!(parse_hex_color("#zzzzzz").is_err());
        assert!(parse_hex_color("#12").is_err());
    }

    #[test]
    fn 皮肤模板解析合法且支持继承和内联覆盖() {
        let dir = std::env::temp_dir().join(format!("pliers-skin-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("neon.toml");
        std::fs::write(&file, skin_template("neon", "nord", PopupLayout::Vertical)).unwrap();

        let mut popup = PopupConfig {
            theme: file.display().to_string(),
            ..PopupConfig::default()
        };
        popup.colors.sel_bg = Some("#ff00aa".to_string());
        popup.radius = Some(14.0);

        let resolved = resolve(&popup).unwrap();
        assert_eq!(resolved.name, "neon");
        assert_eq!(resolved.layout, PopupLayout::Vertical);
        assert!(resolved.show_preedit);
        assert_eq!(resolved.radius, 14.0);
        assert_eq!(resolved.colors.sel_bg, [0xFF, 0x00, 0xAA, 0xFF]);
        assert_eq!(resolved.colors.bg, SkinColors::nord().bg);
        assert_eq!(resolved.source_path, Some(file));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
