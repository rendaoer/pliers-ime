//! 顶层帮助与每个子命令的专属 `--help`。
//!
//! 顶层帮助控制在一屏内（分组清晰、快速扫一眼就知道用什么）；
//! 详细选项和示例放在各自 `pliers <命令> --help` 里，避免 100 多行一锅端。

use crate::{pick, settings, ui};

/// 所有顶层子命令名（给拼写建议与补全用）
pub const VERBS: &[&str] = &[
    "run",
    "init",
    "doctor",
    "status",
    "config",
    "set",
    "scheme",
    "skin",
    "fetch",
    "update",
    "build",
    "dict",
    "path",
    "mode",
    "toggle",
    "reload",
    "lookup",
    "guide",
    "user",
    "completions",
    "version",
];

fn line_cmd(cmd: &str, desc: &str) -> String {
    format!("  {}  {desc}\n", ui::command(pick::pad(cmd, 28)))
}

fn line_opt(opt: &str, desc: &str) -> String {
    format!("  {}  {desc}\n", ui::bold(pick::pad(opt, 24)))
}

/// 顶层 `pliers --help`
pub fn top() -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{} {}\n\n",
        ui::bold(format!("pliers {}", env!("CARGO_PKG_VERSION"))),
        ui::dim("一个从零手写的 Wayland 中文输入法")
    ));
    out.push_str(&format!(
        "{}  pliers [选项] | pliers <命令> [参数]\n\n",
        ui::dim("用法")
    ));

    out.push_str(&ui::heading("常用"));
    out.push('\n');
    for (cmd, desc) in [
        (
            "pliers / pliers run",
            "启动输入法（支持 --debug / --no-tray）",
        ),
        (
            "pliers init",
            "交互式初始化向导（--yes 非交互 / --config-only）",
        ),
        (
            "pliers doctor",
            "环境自检：字体、词库、Wayland 协议、下载工具",
        ),
        ("pliers status [种类]", "查看实例与词库状态（支持 --json）"),
        (
            "pliers lookup <输入>",
            "命令行试打：不启输入法直接看候选与耗时",
        ),
        (
            "pliers guide [主题]",
            "高级功能速查：翻页/选词、符号/Emoji、计算器、短语与简繁",
        ),
    ] {
        out.push_str(&line_cmd(cmd, desc));
    }

    out.push('\n');
    out.push_str(&ui::heading("配置与定制"));
    out.push('\n');
    for (cmd, desc) in [
        (
            "pliers config",
            "管理配置文件（set / get / list / show / edit / init）",
        ),
        (
            "pliers set [项] [值]",
            "改运行中实例的内存配置（加 --save 同步落盘）",
        ),
        (
            "pliers scheme [子命令]",
            "管理与切换输入法方案（内置 / 自定义码表、双拼、模糊音）",
        ),
        (
            "pliers skin [子命令]",
            "管理与切换候选框皮肤（内置 / 自定义配色、竖排、字体）",
        ),
        (
            "pliers mode [chinese|english]",
            "查询或切换中/英文模式（状态栏脚本友好）",
        ),
        ("pliers toggle", "切换一次中英文"),
        ("pliers reload", "让运行中的实例重新加载配置文件"),
    ] {
        out.push_str(&line_cmd(cmd, desc));
    }

    out.push('\n');
    out.push_str(&ui::heading("词库与工具"));
    out.push('\n');
    for (cmd, desc) in [
        (
            "pliers fetch [种类|all]",
            "下载预构建词库（pinyin / english / all）",
        ),
        ("pliers update [种类|all]", "按 sha256 增量更新词库"),
        (
            "pliers build <种类> [文件]",
            "本地构建词库（pinyin / wubi / english）",
        ),
        (
            "pliers dict [子命令]",
            "管理中英文分类词包（list / install / enable / disable / remove / import）",
        ),
        (
            "pliers user [子命令]",
            "查看、裁剪或清理个人学习数据（stats / prune / clear）",
        ),
        (
            "pliers path [名字]",
            "打印配置/词库/socket 路径（支持 --json）",
        ),
        (
            "pliers completions <shell>",
            "生成补全脚本（bash | zsh | fish | nu）",
        ),
    ] {
        out.push_str(&line_cmd(cmd, desc));
    }

    out.push('\n');
    out.push_str(&ui::heading("全局选项"));
    out.push('\n');
    out.push_str(&line_opt(
        "-c, --config <路径>",
        "指定配置文件（覆盖 PLIERS_CONFIG）",
    ));
    out.push_str(&line_opt(
        "--socket <路径>",
        "指定遥控 socket（覆盖 PLIERS_SOCKET）",
    ));
    out.push_str(&line_opt(
        "-h, --help",
        "查看帮助（任意子命令也支持 `pliers <命令> --help`）",
    ));
    out.push_str(&line_opt("-V, --version", "打印版本号"));

    out.push('\n');
    out.push_str(&ui::dim(
        "提示：运行 `pliers <命令> --help` 看详细选项；`pliers guide` 看高级输入技巧与符号表；`pliers config list` 看全部配置项。\n",
    ));
    out
}

/// 每个子命令的专属 `--help`
pub fn subcommand(cmd: &str) -> String {
    let mut out = String::new();
    match cmd {
        "run" => {
            out.push_str(&format!("{}\n\n", ui::bold("pliers [run] [选项]")));
            out.push_str("启动 Wayland 输入法（直接运行 `pliers` 等价于 `pliers run`）。\n\n");
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt(
                "-d, --debug",
                "将每个按键的判定过程打印到 stderr（同 PLIERS_DEBUG=1）",
            ));
            out.push_str(&line_opt(
                "--no-tray",
                "不注册系统托盘图标（同 PLIERS_NO_TRAY=1）",
            ));
            out.push_str(&line_opt(
                "--scale <倍数>",
                "强制候选框 HiDPI 缩放倍数（同 PLIERS_SCALE）",
            ));
            out.push_str(&line_opt(
                "--font <路径>",
                "手动指定候选框字体文件（同 PLIERS_FONT）",
            ));
            out.push_str(&line_opt("-c, --config <路径>", "使用指定配置文件"));
            out.push_str(&line_opt("--socket <路径>", "使用指定控制 socket"));
        }
        "init" => {
            out.push_str(&format!("{}\n\n", ui::bold("pliers init [选项]")));
            out.push_str(
                "初始化配置与词库。终端里无参运行会启动交互向导；脚本或加 `-y` 时非交互执行。\n\n",
            );
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt(
                "-y, --yes",
                "跳过交互问答，直接按默认写配置并下载词库",
            ));
            out.push_str(&line_opt(
                "--config-only",
                "仅写入带注释的配置模板，不下载词库",
            ));
            out.push_str(&line_opt("-f, --force", "覆盖已存在的配置文件和词库"));
            out.push_str(&line_opt(
                "--build",
                "自行下载语料并用 pliers-dict 构建拼音词库",
            ));
            out.push_str(&line_opt(
                "-m, --mirror <镜像>",
                "指定下载镜像（ghproxy | gh-proxy | official | auto | URL）",
            ));
            out.push_str(&line_opt("-u, --url <地址>", "从指定 URL 下载拼音词库"));
        }
        "doctor" => {
            out.push_str(&format!("{}\n\n", ui::bold("pliers doctor [选项]")));
            out.push_str(
                "自检运行环境（配置文件、词库、字体、Wayland 协议、下载工具）。\n\
                          不抢占 seat；终端中发现缺少拼音词库时会询问是否立即下载。\n\n",
            );
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt(
                "-j, --json",
                "以 JSON 格式输出自检结果（不触发交互修复）",
            ));
            out.push_str(&line_opt("--no-fix", "仅检查，不询问修复"));
        }
        "status" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers status [pinyin|wubi|english] [选项]")
            ));
            out.push_str("查看运行中实例及各词库状态。不带种类时汇总显示全部。\n\n");
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt(
                "-j, --json",
                "以 JSON 格式输出（方便 Nushell / 脚本处理）",
            ));
        }
        "path" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers path [config|skins|schemes|pinyin|wubi|user|english|corpus|socket] [选项]")
            ));
            out.push_str(
                "打印配置、皮肤目录、方案目录、词库文件或控制 socket 的路径。\n\
                          指定名字时只输出纯路径（脚本友好）。\n\n",
            );
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt("-j, --json", "以 JSON 对象输出所有路径"));
        }
        "skin" => {
            out.push_str(&format!("{}\n\n", ui::bold("pliers skin [子命令] [参数]")));
            out.push_str(
                "管理候选框皮肤（7 套内置主题 + `~/.config/pliers/skins/*.toml` 自定义皮肤）。\n\
                          支持自定义配色、横/竖排布局、圆角/描边、字号、字体与框内编码栏。\n\
                          不带子命令运行将打开交互式皮肤选择器。\n\n",
            );
            out.push_str(&ui::heading("子命令"));
            out.push('\n');
            out.push_str(&line_cmd("skin list [--json]", "列出所有内置与自定义皮肤"));
            out.push_str(&line_cmd(
                "skin use <名字> [--temp]",
                "切换皮肤（--temp 仅预览不落盘）",
            ));
            out.push_str(&line_cmd(
                "skin create <名字>",
                "新建自定义皮肤模板（--from <主题> --layout vertical）",
            ));
            out.push_str(&line_cmd(
                "skin edit [名字]",
                "编辑自定义皮肤文件（保存后自动热更新）",
            ));
            out.push_str(&line_cmd(
                "skin show [名字] [--json]",
                "查看皮肤解析后的完整配色与尺寸",
            ));
            out.push_str(&line_cmd("skin dir", "打印自定义皮肤目录路径"));
        }
        "scheme" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers scheme [子命令] [参数]")
            ));
            out.push_str(
                "管理内置与自定义输入法方案（`~/.config/pliers/schemes/*.toml`）。\n\
                          支持自定义码表（内联/纯文本/SQLite、自定义字符集、满码自动上屏）、\n\
                          自定义双拼键位以及带模糊音规则的自定义全拼。\n\
                          不带子命令运行将打开交互式方案选择器。\n\n",
            );
            out.push_str(&ui::heading("子命令"));
            out.push('\n');
            out.push_str(&line_cmd(
                "scheme list [--json]",
                "列出所有内置与自定义输入方案",
            ));
            out.push_str(&line_cmd(
                "scheme use <名字> [--temp]",
                "一键切换方案（--temp 仅改运行中实例）",
            ));
            out.push_str(&line_cmd(
                "scheme create <名字>",
                "生成自定义方案模板（--kind table|double-pinyin|full-pinyin）",
            ));
            out.push_str(&line_cmd(
                "scheme edit [名字]",
                "编辑自定义方案文件（保存后自动热重载）",
            ));
            out.push_str(&line_cmd(
                "scheme validate <名字>",
                "校验自定义方案语法与词库完整性",
            ));
            out.push_str(&line_cmd("scheme dir", "打印自定义方案目录路径"));
        }
        "config" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers config <子命令> [参数]")
            ));
            out.push_str(
                "读写 `~/.config/pliers/config.toml`（保留原有注释，写完自动通知实例热重载）。\n\
                          不带子命令直接运行 `pliers config` 会打开交互式配置面板。\n\n",
            );
            out.push_str(&ui::heading("子命令"));
            out.push('\n');
            out.push_str(&line_cmd(
                "config set [项] [值]",
                "写入一项配置（缺值弹选择器，-t 仅改内存）",
            ));
            out.push_str(&line_cmd(
                "config get [项]",
                "读取配置值（不写项时等价 list，支持 --json）",
            ));
            out.push_str(&line_cmd(
                "config list",
                "列出全部可配置项与当前值（支持 --json）",
            ));
            out.push_str(&line_cmd("config show", "打印配置文件原始内容"));
            out.push_str(&line_cmd(
                "config edit",
                "用 $VISUAL / $EDITOR 打开编辑，保存后自动重载",
            ));
            out.push_str(&line_cmd(
                "config init [--force]",
                "生成带注释的默认配置模板",
            ));
            out.push_str(&format!(
                "\n{}\n",
                ui::dim("可配置项：运行 `pliers config list` 查看全部 20 项及当前值。")
            ));
        }
        "set" => {
            out.push_str(&format!("{}\n\n", ui::bold("pliers set [项] [值] [选项]")));
            out.push_str("修改正在运行的输入法内存配置（实时生效，重启恢复；加 `--save` 同时写回配置文件）。\n\
                          不带参数打开交互式面板；只给 `<项>` 时弹出该项的选择器或输入框。\n\n");
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt(
                "-s, --save",
                "同时写回配置文件（等价于 `pliers config set`）",
            ));
            out.push_str(&format!("\n{}\n", ui::heading("可配置项")));
            for spec in settings::SETTINGS {
                out.push_str(&format!(
                    "  {}  {}\n",
                    ui::dim(pick::pad(spec.key, 28)),
                    spec.desc
                ));
            }
        }
        "fetch" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers fetch [pinyin|english|all] [选项]")
            ));
            out.push_str("从 GitHub Release 下载预构建词库（支持断点续传、内置镜像兜底与 sha256 校验）。\n\n");
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt("-f, --force", "强制重新下载覆盖已有文件"));
            out.push_str(&line_opt(
                "-m, --mirror <镜像>",
                "ghproxy | gh-proxy | official | auto | 自定义前缀 URL",
            ));
            out.push_str(&line_opt(
                "-u, --url <地址>",
                "从指定 URL 或 file:// 下载（仅限单个种类）",
            ));
        }
        "update" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers update [pinyin|english|all] [选项]")
            ));
            out.push_str("对比 Release 上的 `.sha256` 指纹，仅下载有更新的词库。\n\n");
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt("-f, --force", "跳过指纹比对，强制更新"));
            out.push_str(&line_opt(
                "-m, --mirror <镜像>",
                "ghproxy | gh-proxy | official | auto | 自定义前缀 URL",
            ));
        }
        "build" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers build <pinyin|wubi|english> [文件] [选项]")
            ));
            out.push_str("在本地构建 SQLite 词库。\n\n");
            out.push_str(&ui::heading("用法"));
            out.push('\n');
            out.push_str(&line_cmd(
                "build pinyin [--refresh]",
                "下载 rime-frost 语料并调 pliers-dict 构建",
            ));
            out.push_str(&line_cmd(
                "build wubi <码表.txt>",
                "从 `词<TAB>码[权重]` 构建五笔/郑码/仓颉码表库",
            ));
            out.push_str(&line_cmd(
                "build english [词表]",
                "从词表构建英文库（省略文件时用内置词表重建）",
            ));
            out.push('\n');
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt("-r, --refresh", "构建 pinyin 时重新下载上游语料"));
            out.push_str(&line_opt(
                "-s, --scheme <名字>",
                "构建 wubi 时指定库内方案名（默认读 scheme.name）",
            ));
        }
        "mode" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers mode [chinese|english] [选项]")
            ));
            out.push_str("不带参数打印当前模式（「中」或「英」）；带参数则直接切换。\n\n");
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt("-q, --quiet", "切换时不在光标处弹出提示小方块"));
        }
        "toggle" => {
            out.push_str(&format!("{}\n\n", ui::bold("pliers toggle [选项]")));
            out.push_str("切换运行中实例的中英文模式（等同于按切换快捷键）。\n\n");
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt("-q, --quiet", "切换时不在光标处弹出提示小方块"));
        }
        "reload" => {
            out.push_str(&format!("{}\n\n", ui::bold("pliers reload")));
            out.push_str("通知运行中的输入法实例立即重新读取配置文件。\n");
        }
        "lookup" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers lookup <输入串> [选项]")
            ));
            out.push_str("命令行试打：不连接 Wayland 合成器，逐键模拟输入并打印候选词与耗时。\n\n");
            out.push_str(&ui::heading("选项"));
            out.push('\n');
            out.push_str(&line_opt(
                "-s, --scheme <方案>",
                "临时覆盖方案（内置名或自定义方案名/路径）",
            ));
            out.push_str(&line_opt(
                "-l, --layout <键位>",
                "临时覆盖双拼键位（flypy | natural | mspy）",
            ));
            out.push_str(&line_opt("-n, --limit <个数>", "每步展示的候选数（1–9）"));
            out.push_str(&line_opt(
                "-j, --json",
                "以 JSON 输出每一步按键的候选与最终上屏结果",
            ));
            out.push_str(&line_opt("-c, --config <路径>", "使用指定配置文件"));
        }
        "user" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers user [stats|prune|clear] [选项]")
            ));
            out.push_str("管理个人学习数据文件 `user.db`（查看统计、裁剪陈旧记录、清理并 VACUUM 擦除磁盘页）。\n\n");
            out.push_str(&ui::heading("子命令"));
            out.push('\n');
            out.push_str(&line_cmd(
                "pliers user [stats] [--json]",
                "查看 user.db 统计（终端下直接运行会给出裁剪/清空等操作菜单）",
            ));
            out.push_str(&line_cmd(
                "pliers user prune",
                "淘汰 90 天以上一次性记录并按上限裁剪",
            ));
            out.push_str(&line_cmd(
                "pliers user clear [范围] [-y]",
                "清空指定范围并 VACUUM（all|bigrams|words|phrases|hidden）",
            ));
            out.push('\n');
            out.push_str(&ui::heading("示例"));
            out.push('\n');
            out.push_str("  pliers user                          # 查看当前隐私与词频统计\n");
            out.push_str(
                "  pliers user clear bigrams --yes      # 仅清空相邻词搭配（保留常用词频）\n",
            );
            out.push_str(
                "  pliers config set engine.learn false # 开启隐私模式（暂停写入 user.db）\n",
            );
        }
        "dict" => {
            out.push_str(&format!("{}\n\n", ui::bold("pliers dict [子命令] [参数]")));
            out.push_str("管理本地中英文分类词包（目录：`~/.local/share/pliers/packs/{pinyin,english}/`）。\n\n");
            out.push_str(&ui::heading("子命令"));
            out.push('\n');
            out.push_str(&line_cmd(
                "pliers dict",
                "终端下直接打开词包管理页（空格 启用/停用；i 下载 u 更新 d 删除，大写=全部；管道/脚本下打印列表）",
            ));
            out.push_str(&line_cmd(
                "pliers dict manage",
                "一键勾选全部词包（未装自动下载，已装直接开启/关闭）",
            ));
            out.push_str(&line_cmd(
                "pliers dict list [--json]",
                "列出全部官方词包与本地自定义词包状态",
            ));
            out.push_str(&line_cmd(
                "pliers dict install [包名...]",
                "下载安装词包并启用（省包名进入交互多选；支持 all / cn / en）",
            ));
            out.push_str(&line_cmd(
                "pliers dict enable [包名...]",
                "启用已安装的本地词包并热重载（省包名进入交互多选）",
            ));
            out.push_str(&line_cmd(
                "pliers dict disable [包名...]",
                "停用词包（保留本地文件）并热重载（省包名进入交互多选）",
            ));
            out.push_str(&line_cmd(
                "pliers dict remove [包名...] [-y]",
                "删除本地词包文件并移出启用列表（省包名进入交互多选）",
            ));
            out.push_str(&line_cmd(
                "pliers dict import <文件> -k <类型>",
                "导入自定义词包（--kind pinyin|english --name <包名>）",
            ));
            out.push_str(&line_cmd(
                "pliers dict update [包名...|all]",
                "更新已安装的官方词包",
            ));
            out.push_str(&line_cmd("pliers dict dir", "打印本地词包目录路径"));
            out.push('\n');
            out.push_str(&ui::heading("官方词包"));
            out.push('\n');
            out.push_str("  中文主词库（建议三选一）：cn-wanxiang（万象）| cn-ice（雾凇）| cn-base（白霜基础）\n");
            out.push_str("  中文扩展包（按需叠加）：cn-zhwiki（维基百科）| cn-emoji（表情）| cn-ext | cn-tencent | cn-others\n");
            out.push_str("  英文词包（可全开）：en-os（系统/硬件）| en-dev（编程/运维）| en-ai（AI/平台）| en-acronyms（缩写）\n");
        }
        "guide" => {
            out.push_str(&format!("{}\n\n", ui::bold("pliers guide [主题]")));
            out.push_str("打印高级输入功能速查手册（按键与翻页/选词配置、`/` 符号与 Emoji 表、`=` 计算器、动态时间/UUID/ISO、自定义短语、简繁切换等）。\n\n");
            out.push_str(&ui::heading("可选主题"));
            out.push('\n');
            out.push_str(&line_cmd("pliers guide / all", "查看完整高级功能速查总览"));
            out.push_str(&line_cmd(
                "pliers guide keys",
                "按键表、编码光标编辑、翻页与选词配置方案、以词定字",
            ));
            out.push_str(&line_cmd(
                "pliers guide symbols",
                "全部 `/` 快捷特殊符号与彩绘 Emoji 分组触发词表",
            ));
            out.push_str(&line_cmd(
                "pliers guide tools",
                "`=` 计算器与金融大写、动态时间/UUID/ISO、自定义短语模板",
            ));
            out.push_str(&line_cmd(
                "pliers guide modes",
                "离线简繁、盘古之白、大写英文补全、长句分段与隐私模式",
            ));
        }
        "completions" => {
            out.push_str(&format!(
                "{}\n\n",
                ui::bold("pliers completions <bash|zsh|fish|nu>")
            ));
            out.push_str(
                "向标准输出打印对应 Shell 的补全脚本（包含所有子命令、配置项及枚举值）。\n\n",
            );
            out.push_str(&ui::heading("示例"));
            out.push('\n');
            out.push_str("  pliers completions fish > ~/.config/fish/completions/pliers.fish\n");
            out.push_str("  pliers completions nu   > ~/.config/nushell/pliers-completions.nu\n");
        }
        _ => return top(),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 每个顶层动词都有帮助文档() {
        assert!(top().contains("pliers"));
        for verb in VERBS {
            if *verb == "version" {
                continue;
            }
            let text = subcommand(verb);
            assert!(
                text.contains(verb) || text.contains("pliers"),
                "{verb} 缺少帮助文本"
            );
        }
    }
}
