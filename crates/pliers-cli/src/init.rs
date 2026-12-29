//! `pliers init`：初始化配置与词库（全屏交互向导 / `-y` 非交互模式）。

use crate::cli::InitArgs;
use crate::tui::{ChoiceItem, DetailLine, ListEntry, Session, Tone};
use crate::{config_cmd, dict, dict_cmd, ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn command(args: &InitArgs) -> Result<()> {
    if args.config_only {
        return config_cmd::write_template(args.force);
    }

    let has_non_interactive_flag =
        args.yes || args.force || args.build || args.url.is_some() || args.mirror.is_some();

    if ui::is_interactive() && !has_non_interactive_flag {
        return run_wizard();
    }

    dict::init_with(
        args.force,
        args.build,
        args.url.as_deref(),
        args.mirror.as_deref(),
    )
}

fn run_wizard() -> Result<()> {
    let mut session = Session::enter()?;

    let schemes = [
        ("full-pinyin", "标准全拼（支持整句拼词与模糊音）"),
        ("double-pinyin", "双拼（两键一字，节奏紧凑）"),
        ("wubi", "五笔 / 郑码 / 仓颉（码表方案，需自建 wubi.db）"),
    ];
    let scheme_idx = session
        .select_page(
            "pliers 初始化向导",
            "步骤 1/6 · 选择输入方案",
            "输入方案（scheme.kind）",
            "选择你日常使用的中文输入方案，之后随时可用 `pliers scheme` 切换。",
            &to_choices(&schemes, 0),
            0,
        )?
        .ok_or_else(ui::cancelled)?;
    let scheme = schemes[scheme_idx].0;

    let layout = if scheme == "double-pinyin" {
        let layouts = [
            ("flypy", "小鹤双拼（推荐）"),
            ("natural", "自然码双拼"),
            ("mspy", "微软双拼（含分号）"),
        ];
        let idx = session
            .select_page(
                "pliers 初始化向导",
                "步骤 2/6 · 双拼键位",
                "双拼键位（scheme.layout）",
                "选择你熟悉或打算使用的双拼键位方案。",
                &to_choices(&layouts, 0),
                0,
            )?
            .ok_or_else(ui::cancelled)?;
        Some(layouts[idx].0)
    } else {
        None
    };

    let toggles = [
        ("ctrl+space", "Ctrl+空格（默认，Windows 习惯）"),
        ("shift", "轻按左/右 Shift"),
        ("ctrl+space,shift", "Ctrl+空格 与轻按 Shift 都启用"),
    ];
    let toggle_idx = session
        .select_page(
            "pliers 初始化向导",
            "步骤 3/6 · 中英文切换快捷键",
            "切换键（engine.toggle_keys）",
            "设置平时切换中文/英文模式的快捷键。",
            &to_choices(&toggles, 0),
            0,
        )?
        .ok_or_else(ui::cancelled)?;
    let toggle_keys = toggles[toggle_idx].0;

    let counts = [
        ("5", "每页显示 5 个候选"),
        ("7", "每页显示 7 个候选（默认）"),
        ("9", "每页显示 9 个候选"),
    ];
    let count_idx = session
        .select_page(
            "pliers 初始化向导",
            "步骤 4/6 · 候选个数",
            "一页候选数（dict.max_candidates）",
            "设置候选框每页展示几个候选词（对应数字键选词）。",
            &to_choices(&counts, 1),
            1,
        )?
        .ok_or_else(ui::cancelled)?;
    let count = counts[count_idx].0;

    let themes = [
        ("auto", "跟随系统（默认清透浅色 ↔ 静谧深色）"),
        ("light", "清透浅色（柔白底 + 淡冰蓝微光胶囊）"),
        ("dark", "静谧深色（深石墨底 + 星蓝微光胶囊）"),
        ("catppuccin-latte", "Catppuccin Latte（暖白浅色）"),
        ("catppuccin-mocha", "Catppuccin Mocha（深紫灰暗色）"),
        ("nord", "Nord（北欧冷蓝暗色）"),
        ("tokyo-night", "Tokyo Night（东京夜暗色）"),
        ("gruvbox-dark", "Gruvbox Dark（复古暖棕暗色）"),
    ];
    let theme_idx = session
        .select_page(
            "pliers 初始化向导",
            "步骤 5/6 · 候选框配色",
            "候选框主题（popup.theme）",
            "设置候选框默认皮肤主题，之后可用 `pliers skin` 随时切换。",
            &to_choices(&themes, 0),
            0,
        )?
        .ok_or_else(ui::cancelled)?;
    let theme = themes[theme_idx].0;

    let mut cn_selected: Vec<String> = Vec::new();
    let mut en_selected: Vec<String> = Vec::new();

    if scheme != "wubi" {
        let base_choices = [
            (
                "cn-wanxiang",
                "万象现代全量词库（默认·大而全：单字/基础/多音/地名/名人，约 45 MB，CC-BY-4.0）",
            ),
            (
                "cn-ice",
                "雾凇纯净词库（轻量克制、极少生僻词，约 6 MB，GPL-3.0）",
            ),
            (
                "cn-base",
                "白霜基础词库（极简轻量，可叠加白霜扩展包，约 3 MB，GPL-3.0）",
            ),
            ("none", "暂不下载中文主词库（稍后运行 `pliers dict` 安装）"),
        ];
        let base_idx = session
            .select_page(
                "pliers 初始化向导",
                "步骤 6/6 · 选择中文主词库",
                "中文主词库（单选）",
                "建议只保留一个中文主词库以避免词频冲突；默认推荐大而全的万象词库。",
                &to_choices(&base_choices, 0),
                0,
            )?
            .ok_or_else(ui::cancelled)?;
        let base_id = base_choices[base_idx].0;

        if base_id != "none" {
            cn_selected.push(base_id.to_string());
            let addon_ids: &[&str] = if base_id == "cn-base" {
                &["cn-zhwiki", "cn-emoji", "cn-ext", "cn-tencent", "cn-others"]
            } else {
                &["cn-zhwiki", "cn-emoji"]
            };
            let addon_specs: Vec<_> = addon_ids
                .iter()
                .filter_map(|id| pliers_engine::packs::find_spec(id))
                .collect();
            let entries: Vec<ListEntry> = addon_specs
                .iter()
                .map(|s| ListEntry {
                    label: s.id.into(),
                    badge: s.size_hint.into(),
                    badge_tone: Tone::Accent,
                    summary: s.title.into(),
                    search_text: format!("{} {}", s.id, s.title),
                    active: false,
                    detail_title: format!("{}（{}）", s.title, s.id),
                    detail_lines: vec![
                        DetailLine::kv("预计大小", s.size_hint, Tone::Normal),
                        DetailLine::Blank,
                        DetailLine::text(s.desc),
                    ],
                })
                .collect();
            let initial_checked: Vec<bool> = addon_specs
                .iter()
                .map(|s| {
                    if base_id == "cn-base" {
                        matches!(s.id, "cn-zhwiki" | "cn-emoji" | "cn-ext")
                    } else {
                        s.default_selected
                    }
                })
                .collect();
            let picked = session
                .multi_select_page(
                    "pliers 初始化向导",
                    "叠加中文扩展词包（空格勾选，Enter 确认）",
                    &entries,
                    &initial_checked,
                )?
                .ok_or_else(ui::cancelled)?;
            for i in picked {
                cn_selected.push(addon_specs[i].id.to_string());
            }
        }

        let en_specs: Vec<_> = pliers_engine::packs::CATALOG
            .iter()
            .filter(|s| s.kind == pliers_engine::packs::PackKind::English)
            .collect();
        let mut en_ids: Vec<&str> = vec!["en-common"];
        let mut en_entries: Vec<ListEntry> = vec![ListEntry {
            label: "en-common".into(),
            badge: "约 500 KB".into(),
            badge_tone: Tone::Accent,
            summary: "通用英语主词表（Google 2 万高频词）".into(),
            search_text: "en-common english".into(),
            active: true,
            detail_title: "通用英语主词表（en-common）".into(),
            detail_lines: vec![
                DetailLine::kv("规模", "约 2.5 万高频英语书面词（MIT）", Tone::Normal),
                DetailLine::Blank,
                DetailLine::text("中文模式下英文补全的基础高频词表，建议保持勾选。"),
            ],
        }];
        let mut en_checked: Vec<bool> = vec![true];

        for s in &en_specs {
            en_ids.push(s.id);
            en_checked.push(s.default_selected);
            en_entries.push(ListEntry {
                label: s.id.into(),
                badge: s.size_hint.into(),
                badge_tone: Tone::Accent,
                summary: s.title.into(),
                search_text: format!("{} {}", s.id, s.title),
                active: s.default_selected,
                detail_title: format!("{}（{}）", s.title, s.id),
                detail_lines: vec![
                    DetailLine::kv("规模", s.size_hint, Tone::Normal),
                    DetailLine::Blank,
                    DetailLine::text(s.desc),
                ],
            });
        }

        let en_picked = session
            .multi_select_page(
                "pliers 初始化向导",
                "选择英文词库（默认全选，空格勾选，Enter 确认）",
                &en_entries,
                &en_checked,
            )?
            .ok_or_else(ui::cancelled)?;
        for idx in en_picked {
            en_selected.push(en_ids[idx].to_string());
        }
    }

    // 离开全屏 TUI，打印配置写入与词库下载进度
    drop(session);

    let path = pliers_engine::config::config_path();
    if pliers_engine::config::config_is_read_only(&path) {
        println!(
            "{} {} 是只读文件（可能是 Nix/Hjem 管理），跳过写配置",
            ui::warn("!"),
            path.display()
        );
    } else {
        config_cmd::write_template(false)?;
        pliers_engine::config::write_setting(&path, "scheme.kind", scheme)?;
        if let Some(layout) = layout {
            pliers_engine::config::write_setting(&path, "scheme.layout", layout)?;
        }
        pliers_engine::config::write_setting(&path, "engine.toggle_keys", toggle_keys)?;
        pliers_engine::config::write_setting(&path, "dict.max_candidates", count)?;
        pliers_engine::config::write_setting(&path, "popup.theme", theme)?;
        println!("{} 配置已写入 {}", ui::good("✓"), path.display());
    }

    if scheme == "wubi" {
        println!(
            "\n五笔库没有现成的下载：{}",
            ui::command("pliers dict build wubi <码表.txt>")
        );
    } else {
        let cfg = pliers_engine::Config::load().unwrap_or_default();
        let mut enabled_cn = Vec::new();
        for id in &cn_selected {
            if let Err(e) = dict_cmd::install_pack_for_init(&cfg, id, false, false, None) {
                eprintln!("pliers: 安装 {id} 失败：{e}");
            } else {
                enabled_cn.push(id.clone());
            }
        }
        let mut enabled_en = Vec::new();
        for id in &en_selected {
            if let Err(e) = dict_cmd::install_pack_for_init(&cfg, id, false, false, None) {
                eprintln!("pliers: 安装 {id} 失败：{e}");
            } else if id != "en-common" {
                enabled_en.push(id.clone());
            }
        }

        if !pliers_engine::config::config_is_read_only(&path) {
            if !enabled_cn.is_empty() {
                pliers_engine::config::write_setting(&path, "dict.packs", &enabled_cn.join(","))?;
            }
            if !enabled_en.is_empty() {
                pliers_engine::config::write_setting(
                    &path,
                    "english.packs",
                    &enabled_en.join(","),
                )?;
            }
        }
        if enabled_cn.is_empty() && !cfg.dict_path().is_file() {
            println!(
                "\n未安装中文词包，之后随时可用：{}",
                ui::command("pliers dict")
            );
        }
    }

    println!(
        "\n下一步：{} 交互管理词包，{} 自检，{} 启动输入法",
        ui::command("pliers dict"),
        ui::command("pliers doctor"),
        ui::command("pliers")
    );
    Ok(())
}

fn to_choices(items: &[(&str, &str)], default_idx: usize) -> Vec<ChoiceItem> {
    items
        .iter()
        .enumerate()
        .map(|(i, (label, desc))| ChoiceItem {
            label: (*label).to_string(),
            desc: (*desc).to_string(),
            active: i == default_idx,
        })
        .collect()
}
