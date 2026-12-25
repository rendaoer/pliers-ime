//! 统一的 `pliers init` 命令：取代此前割裂的 `init` / `--init` / `--init-config`。
//!
//! * 终端下无参运行 `pliers init` → 交互式向导（方案 → 键位 → 主题 → 候选数 → 切换键 → 词库）
//! * 加 `-y` / `--yes` 或在非终端环境下 → 直接写默认配置并下载词库（支持 `--force`/`--build`/`--url`/`--mirror`）
//! * 加 `--config-only` → 只写带注释的配置模板（等同于 `pliers config init`）

use crate::args::{FlagSpec, Parsed};
use crate::{config_cmd, dict, help, ui, wizard};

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
    } else if wizard::confirm("现在下载拼音词库和英文词表吗？（约 27 MB，断了可续传）", true)? {
        dict::init_with(false, false, None, None)?;
    } else {
        println!("\n之后想装：{}", ui::command("pliers fetch all"));
    }

    println!(
        "\n下一步：{} 自检，{} 启动输入法",
        ui::command("pliers doctor"),
        ui::command("pliers")
    );
    Ok(())
}
