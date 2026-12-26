//! 统一的 `pliers init` 命令：取代此前割裂的 `init` / `--init` / `--init-config`。
//!
//! * 终端下无参运行 `pliers init` → 交互式向导（方案 → 键位 → 主题 → 候选数 → 切换键 → 词库）
//! * 加 `-y` / `--yes` 或在非终端环境下 → 直接写默认配置并下载词库（支持 `--force`/`--build`/`--url`/`--mirror`）
//! * 加 `--config-only` → 只写带注释的配置模板（等同于 `pliers config init`）

use crate::args::{FlagSpec, Parsed};
use crate::{config_cmd, dict, dict_cmd, help, ui, wizard};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const SPECS: &[FlagSpec] = &[
    FlagSpec::switch("yes", Some('y')),
    FlagSpec::switch("config-only", None),
    FlagSpec::switch("force", Some('f')),
    FlagSpec::switch("build", None),
    FlagSpec::value("url", Some('u')),
    FlagSpec::value("mirror", Some('m')),
];

/// `pliers init [选项]`
pub fn command(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, SPECS, "init")?;
    if parsed.help {
        print!("{}", help::subcommand("init"));
        return Ok(());
    }
    parsed.ensure_max_positional(0, "init")?;

    if parsed.has("config-only") {
        return config_cmd::write_template(parsed.has("force"));
    }

    let has_non_interactive_flag = parsed.has("yes")
        || parsed.has("force")
        || parsed.has("build")
        || parsed.value("url").is_some()
        || parsed.value("mirror").is_some();

    if wizard::interactive() && !has_non_interactive_flag {
        return run_wizard();
    }

    dict::init_with(
        parsed.has("force"),
        parsed.has("build"),
        parsed.value("url"),
        parsed.value("mirror"),
    )
}

/// 兼容老写法 `pliers --init [选项]`（始终非交互）
pub fn legacy_init(args: &[String]) -> Result<()> {
    let parsed = Parsed::parse(args, SPECS, "init")?;
    if parsed.help {
        print!("{}", help::subcommand("init"));
        return Ok(());
    }
    dict::init_with(
        parsed.has("force"),
        parsed.has("build"),
        parsed.value("url"),
        parsed.value("mirror"),
    )
}

/// 交互式初始化向导
fn run_wizard() -> Result<()> {
    println!(
        "{} —— 回答几个问题，配置和词库一次装好\n",
        ui::heading("pliers 初始化向导")
    );

    let schemes = [
        ("full-pinyin", "全拼"),
        ("double-pinyin", "双拼"),
        ("wubi", "五笔 / 郑码 / 仓颉（码表方案，要自己建 wubi.db）"),
    ];
    let scheme = wizard::choose("用哪种输入方案？", &schemes, 0)?.ok_or_else(wizard::cancelled)?;
    let scheme = schemes[scheme].0;

    let layout = if scheme == "double-pinyin" {
        let layouts = [
            ("flypy", "小鹤双拼"),
            ("natural", "自然码双拼"),
            ("mspy", "微软双拼"),
        ];
        let index = wizard::choose("双拼键位？", &layouts, 0)?.ok_or_else(wizard::cancelled)?;
        Some(layouts[index].0)
    } else {
        None
    };

    let toggles = [
        ("ctrl+space", "Ctrl+空格（默认）"),
        ("shift", "轻按 Shift"),
        ("ctrl+space,shift", "Ctrl+空格 和 轻按 Shift 都启用"),
    ];
    let toggle_idx =
        wizard::choose("中英文切换快捷键？", &toggles, 0)?.ok_or_else(wizard::cancelled)?;
    let toggle_keys = toggles[toggle_idx].0;

    let counts = [
        ("5", "一页 5 个"),
        ("7", "一页 7 个（默认）"),
        ("9", "一页 9 个"),
    ];
    let count = wizard::choose("候选框一页放几个？", &counts, 1)?.ok_or_else(wizard::cancelled)?;
    let count = counts[count].0;

    let themes = [
        ("auto", "跟随系统（默认清透浅色，系统切深色自动切静谧深色）"),
        ("light", "清透浅色（柔白底 + 淡冰蓝微光胶囊）"),
        ("dark", "静谧深色（深石墨底 + 星蓝微光胶囊）"),
        ("catppuccin-latte", "Catppuccin Latte"),
        ("catppuccin-mocha", "Catppuccin Mocha"),
        ("nord", "Nord"),
        ("tokyo-night", "Tokyo Night"),
        ("gruvbox-dark", "Gruvbox Dark"),
    ];
    let theme_idx =
        wizard::choose("候选框配色主题？", &themes, 0)?.ok_or_else(wizard::cancelled)?;
    let theme = themes[theme_idx].0;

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
            ui::command("pliers build wubi <码表.txt>")
        );
    } else {
        // 第一步：单选中文主词库（默认“大而全”万象，轻量用户可切换雾凇/白霜，避免误混多个主词库）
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
                "白霜基础词库（极简轻量，可按需叠加白霜扩展包，约 3 MB，GPL-3.0）",
            ),
            ("none", "暂不下载中文主词库（稍后运行 `pliers dict` 安装）"),
        ];
        let base_idx = wizard::choose(
            "选择中文主词库（大而全默认万象，之后随时可用 `pliers dict` 切换）：",
            &base_choices,
            0,
        )?
        .ok_or_else(wizard::cancelled)?;
        let base_id = base_choices[base_idx].0;

        let mut cn_selected: Vec<&str> = Vec::new();
        if base_id != "none" {
            cn_selected.push(base_id);
            let addon_ids: &[&str] = if base_id == "cn-base" {
                &["cn-zhwiki", "cn-emoji", "cn-ext", "cn-tencent", "cn-others"]
            } else {
                &["cn-zhwiki", "cn-emoji"]
            };
            let addon_options: Vec<(&str, String, bool)> = addon_ids
                .iter()
                .filter_map(|id| pliers_engine::packs::find_spec(id))
                .map(|s| {
                    let on = if base_id == "cn-base" {
                        matches!(s.id, "cn-zhwiki" | "cn-emoji" | "cn-ext")
                    } else {
                        s.default_selected
                    };
                    (
                        s.id,
                        format!("{} — {}（{}）", s.title, s.desc, s.size_hint),
                        on,
                    )
                })
                .collect();
            let addon_ref: Vec<(&str, &str, bool)> = addon_options
                .iter()
                .map(|(id, note, on)| (*id, note.as_str(), *on))
                .collect();
            let picked = wizard::choose_many(
                "选择要叠加的中文扩展词包（空格勾选，回车确认）：",
                &addon_ref,
            )?
            .ok_or_else(wizard::cancelled)?;
            for i in picked {
                cn_selected.push(addon_options[i].0);
            }
        }

        let en_specs: Vec<_> = pliers_engine::packs::CATALOG
            .iter()
            .filter(|s| s.kind == pliers_engine::packs::PackKind::English)
            .collect();
        let mut en_options: Vec<(&str, String, bool)> = vec![(
            "en-common",
            "通用英语主词表 — Google 书面语 2 万高频词（约 500 KB，MIT）".to_string(),
            true,
        )];
        en_options.extend(en_specs.iter().map(|s| {
            (
                s.id,
                format!("{} — {}（{}）", s.title, s.desc, s.size_hint),
                s.default_selected,
            )
        }));
        let en_ref: Vec<(&str, &str, bool)> = en_options
            .iter()
            .map(|(id, note, on)| (*id, note.as_str(), *on))
            .collect();
        let en_picked = wizard::choose_many(
            "选择要下载的英文词库（默认全选，空格勾选，回车确认）：",
            &en_ref,
        )?
        .ok_or_else(wizard::cancelled)?;

        let cfg = pliers_engine::Config::load().unwrap_or_default();
        let mut enabled_cn = Vec::new();
        for id in cn_selected {
            if let Err(e) = dict_cmd::install_pack_for_init(&cfg, id, false, false, None) {
                eprintln!("pliers: 安装 {id} 失败：{e}");
            } else {
                enabled_cn.push(id.to_string());
            }
        }
        let mut enabled_en = Vec::new();
        for idx in en_picked {
            let id = en_options[idx].0;
            if let Err(e) = dict_cmd::install_pack_for_init(&cfg, id, false, false, None) {
                eprintln!("pliers: 安装 {id} 失败：{e}");
            } else if id != "en-common" {
                enabled_en.push(id.to_string());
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
                "\n未安装中文词包，之后随时可用：{} 或 {}",
                ui::command("pliers dict"),
                ui::command("pliers fetch pinyin")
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
