//! 基于 `clap` 的声明式命令行定义。
//!
//! 所有顶层子命令、参数、帮助文本与 Shell 补全全部从这里单一派生。

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// pliers：一个从零手写的 Wayland 中文输入法
#[derive(Debug, Parser)]
#[command(
    name = "pliers",
    version,
    about = "pliers — 一个从零手写的 Wayland 中文输入法",
    long_about = "pliers — 一个从零手写的 Wayland 中文输入法\n\n\
                  直接运行 `pliers` 启动输入法；运行 `pliers dict` / `pliers config` / \
                  `pliers scheme` / `pliers skin` / `pliers user` 打开对应全屏交互管理面板。",
    after_help = "提示：终端无参运行 dict/config/scheme/skin/user 将进入交互界面，管道/脚本下自动输出列表或状态；\n\
                  运行 `pliers guide` 查看高级功能与符号速查手册。"
)]
pub struct Cli {
    /// 指定配置文件路径（覆盖 PLIERS_CONFIG）
    #[arg(short = 'c', long, global = true, value_name = "路径")]
    pub config: Option<PathBuf>,

    /// 指定遥控 Unix socket 路径（覆盖 PLIERS_SOCKET）
    #[arg(long, global = true, value_name = "路径")]
    pub socket: Option<PathBuf>,

    /// 启动选项（无子命令直接运行 `pliers --debug` 等价于 `pliers run --debug`）
    #[command(flatten)]
    pub run_opts: RunArgs,

    #[command(subcommand)]
    pub command: Option<Command>,
}

/// 启动 Wayland 输入法参数（`pliers` 或 `pliers run`）
#[derive(Debug, Clone, Default, Args)]
pub struct RunArgs {
    /// 将每个按键的判定过程打印到 stderr（同 PLIERS_DEBUG=1）
    #[arg(short = 'd', long)]
    pub debug: bool,

    /// 不注册系统托盘图标（同 PLIERS_NO_TRAY=1）
    #[arg(long)]
    pub no_tray: bool,

    /// 强制候选框 HiDPI 缩放倍数（同 PLIERS_SCALE）
    #[arg(long, value_name = "倍数")]
    pub scale: Option<i32>,

    /// 手动指定候选框字体文件（同 PLIERS_FONT）
    #[arg(long, value_name = "路径")]
    pub font: Option<String>,

    /// 替换当前正在运行的输入法实例（自动暂停 systemd `pliers.service` 或让旧实例退出；退出时自动恢复服务）
    #[arg(short = 'r', long)]
    pub replace: bool,

    /// 配合 `--replace` 使用：本地实例退出时不自动恢复先前暂停的 `pliers.service`
    #[arg(long)]
    pub no_restore: bool,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// 启动 Wayland 输入法（直接运行 `pliers` 等价于 `pliers run`）
    Run(RunArgs),

    /// 初始化配置与词库（终端无参启动交互向导；-y 非交互直接安装默认组合）
    Init(InitArgs),

    /// 环境自检：配置文件、词库、字体、Wayland 协议与下载工具
    Doctor(DoctorArgs),

    /// 查看运行中实例及各词库状态（支持 --json）
    Status(StatusArgs),

    /// 交互式管理配置（只读配置自动改内存；支持 set / get / list / show / edit / init）
    Config(ConfigArgs),

    /// 交互式管理与切换输入方案（内置 / 自定义码表、双拼、模糊音）
    Scheme(SchemeArgs),

    /// 交互式管理与切换候选框皮肤（内置 / 自定义配色、竖排、字体）
    Skin(SkinArgs),

    /// 交互式管理本地词包与本地构建（list / install / update / enable / disable / remove / import / build）
    Dict(DictArgs),

    /// 交互式管理个人学习数据 user.db（stats / prune / clear / export / import）
    User(UserArgs),

    /// 打印配置、词库、目录或遥控 socket 路径（支持 --json）
    Path(PathArgs),

    /// 查询或切换中/英文模式（chinese | english | toggle，状态栏/快捷键友好）
    Mode(ModeArgs),

    /// 通知运行中的输入法实例重新加载配置文件
    Reload,

    /// 命令行试打：不启输入法直接模拟敲击并查看候选与耗时
    Lookup(LookupArgs),

    /// 高级功能速查：按键/翻页、符号与 Emoji 表、计算器、短语与简繁
    Guide(GuideArgs),

    /// 生成 Shell 补全脚本（bash | zsh | fish | nu）
    Completions(CompletionsArgs),

    /// 打印版本号
    Version,
}

#[derive(Debug, Args)]
pub struct InitArgs {
    /// 跳过交互问答，直接按默认写配置并安装大而全词包组合
    #[arg(short = 'y', long)]
    pub yes: bool,

    /// 仅写入带注释的配置模板，不下载词库
    #[arg(long)]
    pub config_only: bool,

    /// 覆盖已存在的配置文件和词库
    #[arg(short = 'f', long)]
    pub force: bool,

    /// 自行下载语料并用 pliers-dict 构建单文件拼音词库
    #[arg(long)]
    pub build: bool,

    /// 指定下载镜像（auto | official | ghproxy | gh-proxy | 自定义 URL 前缀）
    #[arg(short = 'm', long, value_name = "镜像")]
    pub mirror: Option<String>,

    /// 从指定 URL 或 file:// 下载拼音词库
    #[arg(short = 'u', long, value_name = "地址")]
    pub url: Option<String>,
}

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// 以 JSON 格式输出自检结果（不触发交互修复）
    #[arg(short = 'j', long)]
    pub json: bool,

    /// 仅检查，不询问自动修复
    #[arg(long)]
    pub no_fix: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum DictKindArg {
    Pinyin,
    Wubi,
    English,
}

impl DictKindArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pinyin => "pinyin",
            Self::Wubi => "wubi",
            Self::English => "english",
        }
    }
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// 指定只查看某一种词库状态（省略则汇总查看实例与全部词库）
    #[arg(value_enum)]
    pub kind: Option<DictKindArg>,

    /// 以 JSON 格式输出
    #[arg(short = 'j', long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct PathArgs {
    /// 路径名称：config | skins | schemes | pinyin | wubi | user | english | corpus | socket
    #[arg(value_name = "名字")]
    pub name: Option<String>,

    /// 以 JSON 对象输出所有路径
    #[arg(short = 'j', long)]
    pub json: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ModeTarget {
    Chinese,
    English,
    Toggle,
}

impl ModeTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chinese => "chinese",
            Self::English => "english",
            Self::Toggle => "toggle",
        }
    }
}

#[derive(Debug, Args)]
pub struct ModeArgs {
    /// 目标模式（省略时打印当前「中」/「英」）
    #[arg(value_enum)]
    pub target: Option<ModeTarget>,

    /// 切换时不在光标处弹出提示小方块
    #[arg(short = 'q', long)]
    pub quiet: bool,
}

#[derive(Debug, Args)]
pub struct LookupArgs {
    /// 要试打的按键串（例如 nihao）
    pub input: String,

    /// 临时覆盖输入方案（内置名或自定义方案名/路径）
    #[arg(short = 's', long, value_name = "方案")]
    pub scheme: Option<String>,

    /// 临时覆盖双拼键位（flypy | natural | mspy）
    #[arg(short = 'l', long, value_name = "键位")]
    pub layout: Option<String>,

    /// 每步展示的候选个数（1–9）
    #[arg(short = 'n', long, value_name = "个数")]
    pub limit: Option<u8>,

    /// 展示当前页候选的编码、分词、词库权重与整句评分
    #[arg(long)]
    pub explain: bool,

    /// 以 JSON 输出每一步按键的候选与最终上屏结果
    #[arg(short = 'j', long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct GuideArgs {
    /// 速查主题：all | keys | symbols | tools | modes
    #[arg(default_value = "all")]
    pub topic: String,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ShellArg {
    Bash,
    Zsh,
    Fish,
    #[value(alias = "nushell")]
    Nu,
}

#[derive(Debug, Args)]
pub struct CompletionsArgs {
    /// 目标 Shell
    #[arg(value_enum)]
    pub shell: ShellArg,
}

// ---- config 子命令 -----------------------------------------------------------

#[derive(Debug, Args)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub command: Option<ConfigSub>,
}

#[derive(Debug, Subcommand)]
pub enum ConfigSub {
    /// 修改一项配置（缺值弹交互选择器，-t/--temp 仅改运行中实例内存）
    Set {
        /// 配置项键名（例如 popup.theme、scheme.kind）
        key: Option<String>,
        /// 目标值
        value: Option<String>,
        /// 仅修改运行中实例内存，不写回配置文件
        #[arg(short = 't', long)]
        temp: bool,
    },
    /// 读取一项配置值（省略键名时等价 list）
    Get {
        /// 配置项键名
        key: Option<String>,
        /// JSON 格式输出
        #[arg(short = 'j', long)]
        json: bool,
    },
    /// 分组列出全部可配置项与当前值
    #[command(alias = "ls")]
    List {
        /// JSON 格式输出
        #[arg(short = 'j', long)]
        json: bool,
    },
    /// 打印配置文件原始内容
    Show,
    /// 用 $VISUAL / $EDITOR 打开配置文件，保存后自动重载
    Edit,
    /// 生成带注释的默认配置模板
    Init {
        /// 覆盖已存在的配置文件
        #[arg(short = 'f', long)]
        force: bool,
    },
    /// 打印配置文件路径
    Path,
}

// ---- scheme 子命令 -----------------------------------------------------------

#[derive(Debug, Args)]
pub struct SchemeArgs {
    #[command(subcommand)]
    pub command: Option<SchemeSub>,
}

#[derive(Debug, Subcommand)]
pub enum SchemeSub {
    /// 列出所有内置与自定义输入方案
    #[command(alias = "ls")]
    List {
        /// JSON 格式输出
        #[arg(short = 'j', long)]
        json: bool,
    },
    /// 切换输入方案（只读配置下自动改运行中实例内存）
    #[command(alias = "set")]
    Use {
        /// 方案名（省略时打开交互选择页）
        name: Option<String>,
        /// 仅临时修改运行中实例内存，不写回文件
        #[arg(short = 't', long)]
        temp: bool,
    },
    /// 生成自定义方案模板
    #[command(alias = "new")]
    Create {
        /// 新方案名称
        name: String,
        /// 方案类型：table | double-pinyin | full-pinyin
        #[arg(short = 'k', long, default_value = "table")]
        kind: String,
        /// 覆盖已存在文件
        #[arg(short = 'f', long)]
        force: bool,
    },
    /// 用编辑器打开自定义方案文件，保存后自动热重载
    Edit {
        /// 自定义方案名（省略时编辑当前自定义方案）
        name: Option<String>,
    },
    /// 校验自定义方案语法与词库完整性
    #[command(alias = "check")]
    Validate {
        /// 自定义方案名或文件路径
        name: String,
    },
    /// 打印自定义方案目录路径
    #[command(alias = "path")]
    Dir,
}

// ---- skin 子命令 -------------------------------------------------------------

#[derive(Debug, Args)]
pub struct SkinArgs {
    #[command(subcommand)]
    pub command: Option<SkinSub>,
}

#[derive(Debug, Subcommand)]
pub enum SkinSub {
    /// 列出所有内置与自定义候选框皮肤
    #[command(alias = "ls")]
    List {
        /// JSON 格式输出
        #[arg(short = 'j', long)]
        json: bool,
    },
    /// 切换候选框皮肤（只读配置下自动改运行中实例内存）
    #[command(alias = "set")]
    Use {
        /// 皮肤名（省略时打开交互选择页）
        name: Option<String>,
        /// 仅临时预览不落盘
        #[arg(short = 't', long)]
        temp: bool,
    },
    /// 新建自定义皮肤模板
    #[command(alias = "new")]
    Create {
        /// 新皮肤名称
        name: String,
        /// 继承的内置基准主题
        #[arg(long, default_value = "light")]
        from: String,
        /// 布局方向：horizontal | vertical
        #[arg(short = 'l', long, default_value = "horizontal")]
        layout: String,
        /// 覆盖已存在文件
        #[arg(short = 'f', long)]
        force: bool,
    },
    /// 编辑自定义皮肤文件，保存后自动热更新
    Edit {
        /// 自定义皮肤名（省略时编辑当前皮肤）
        name: Option<String>,
    },
    /// 查看皮肤解析后的完整配色与尺寸
    Show {
        /// 皮肤名（省略时查看当前皮肤）
        name: Option<String>,
        /// JSON 格式输出
        #[arg(short = 'j', long)]
        json: bool,
    },
    /// 打印自定义皮肤目录路径
    #[command(alias = "path")]
    Dir,
}

// ---- dict 子命令 -------------------------------------------------------------

#[derive(Debug, Args)]
pub struct DictArgs {
    /// JSON 输出（无子命令且在管道/脚本下等同 `dict list --json`）
    #[arg(short = 'j', long)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Option<DictSub>,
}

#[derive(Debug, Subcommand)]
pub enum DictSub {
    /// 打开全屏交互式词包管理页（等同终端下直接运行 `pliers dict`）
    #[command(hide = true, aliases = ["ui", "toggle"])]
    Manage {
        /// 仅使用内置离线词表
        #[arg(long)]
        offline: bool,
        /// 下载镜像
        #[arg(short = 'm', long)]
        mirror: Option<String>,
    },
    /// 列出全部官方词包与本地自定义词包状态
    #[command(alias = "ls")]
    List {
        /// JSON 格式输出
        #[arg(short = 'j', long)]
        json: bool,
    },
    /// 下载安装词包并启用（支持 all / cn / en 或具体包名）
    #[command(aliases = ["add", "fetch"])]
    Install {
        /// 要安装的词包名（省略时进入交互选择）
        packs: Vec<String>,
        /// 强制重新下载覆盖已有词包
        #[arg(short = 'f', long)]
        force: bool,
        /// 仅使用内置离线词表
        #[arg(long)]
        offline: bool,
        /// 下载镜像（auto | official | ghproxy | gh-proxy | URL 前缀）
        #[arg(short = 'm', long)]
        mirror: Option<String>,
        /// 从指定 URL 或 file:// 下载单个词包
        #[arg(short = 'u', long)]
        url: Option<String>,
    },
    /// 按 .sha256 增量更新已安装的官方词包
    Update {
        /// 指定要更新的词包名（省略或 all 表示全部已安装官方词包）
        packs: Vec<String>,
        /// 跳过 .sha256 指纹比对，强制重新下载
        #[arg(short = 'f', long)]
        force: bool,
        /// 下载镜像
        #[arg(short = 'm', long)]
        mirror: Option<String>,
    },
    /// 启用已安装的本地词包并热重载
    Enable {
        /// 词包名（省略时交互多选）
        packs: Vec<String>,
    },
    /// 停用词包（保留本地文件）并热重载
    Disable {
        /// 词包名（省略时交互多选）
        packs: Vec<String>,
    },
    /// 删除本地词包文件并移出启用列表
    #[command(aliases = ["rm", "uninstall"])]
    Remove {
        /// 词包名（省略时交互多选）
        packs: Vec<String>,
        /// 跳过确认提示
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// 导入本地自定义词包（中文或英文词表）
    Import {
        /// 待导入的词表文件（或 Rime YAML 文件列表）
        files: Vec<String>,
        /// 词包类型：pinyin | english
        #[arg(short = 'k', long)]
        kind: String,
        /// 词包 ID（字母、数字、-、_）
        #[arg(short = 'n', long)]
        name: Option<String>,
        /// 覆盖已存在的同名词包
        #[arg(short = 'f', long)]
        force: bool,
    },
    /// 本地构建 SQLite 词库（pinyin / wubi / english）
    Build {
        /// 词库种类：pinyin | wubi | english
        #[arg(value_enum)]
        kind: Option<DictKindArg>,
        /// 码表或词表文件路径（wubi 必填，english 可选）
        file: Option<String>,
        /// 构建 pinyin 时重新下载上游语料
        #[arg(short = 'r', long)]
        refresh: bool,
        /// 构建 wubi 时指定库内方案名（默认读 scheme.name）
        #[arg(short = 's', long)]
        scheme: Option<String>,
    },
    /// 打印本地词包目录路径
    Dir,
}

// ---- user 子命令 -------------------------------------------------------------

#[derive(Debug, Args)]
pub struct UserArgs {
    /// JSON 格式输出（等同 `user stats --json`）
    #[arg(short = 'j', long)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Option<UserSub>,
}

#[derive(Debug, Subcommand)]
pub enum UserSub {
    /// 查看 user.db 路径、权限与各类条目统计
    Stats {
        /// JSON 格式输出
        #[arg(short = 'j', long)]
        json: bool,
    },
    /// 淘汰 90 天以上一次性记录并按上限裁剪（含 VACUUM 擦除）
    Prune,
    /// 清空指定范围的个人学习数据并 VACUUM 擦除磁盘页
    Clear {
        /// 清理范围：all | bigrams | words | phrases | hidden
        #[arg(default_value = "all")]
        scope: String,
        /// 跳过确认提示
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// 将个人学习数据导出为 JSON 备份（省略路径输出到标准输出）
    Export {
        /// 目标文件路径（如 ~/pliers-user-backup.json；省略则输出到 stdout）
        file: Option<PathBuf>,
    },
    /// 从 JSON 备份导入个人学习数据（默认智能合并，--replace 覆盖）
    Import {
        /// 备份 JSON 文件路径（传 `-` 从标准输入读取）
        file: PathBuf,
        /// 先清空现有数据再导入，而不是累加合并
        #[arg(long)]
        replace: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn clap_命令树自检无冲突() {
        Cli::command().debug_assert();
    }

    #[test]
    fn 全局参数与子命令解析正确() {
        let cli = Cli::try_parse_from([
            "pliers",
            "--config",
            "/tmp/c.toml",
            "config",
            "set",
            "popup.theme",
            "nord",
            "--temp",
        ])
        .unwrap();
        assert_eq!(cli.config, Some(PathBuf::from("/tmp/c.toml")));
        assert!(matches!(
            cli.command,
            Some(Command::Config(ConfigArgs {
                command: Some(ConfigSub::Set { temp: true, .. })
            }))
        ));
    }

    #[test]
    fn 直接传启动选项等价于_run() {
        let cli = Cli::try_parse_from(["pliers", "--debug", "--scale", "2"]).unwrap();
        assert!(cli.command.is_none());
        assert!(cli.run_opts.debug);
        assert_eq!(cli.run_opts.scale, Some(2));
    }
}
