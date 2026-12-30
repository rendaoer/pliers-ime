//! 快捷特殊符号、实用动态命令与斜杠命令补全面板（`/` 前缀触发）。
//!
//! 在中文模式下非组词态输入 `/` 即可呼出：
//! - 仅打 `/`：第 1 项为 `"/"`（空格直接上屏斜杠），紧随常用符号与**可下钻的分类入口**
//!   （选中如 `表情 /bq`、`箭头 /jt` 自动展开对应分类列表，无需死记缩写）；
//! - 打 `//`：第 1 项为 `"//"`，后面直接列出全部分类目录；
//! - 分类符号：`/jt`（箭头）、`/sx`（数学）、`/xh`（序号）、`/fh`（标记）、`/xl`（希腊）、
//!   `/dw`（单位）、`/bd`（标点）、`/fk`（方块）、`/bq`（表情）、`/ss`（手势）、`/kf`（开发）等，
//!   支持前缀、子串、子序列与单字符误拼容错（如 `/emjoi`、`/tj`、`/arw`、`/grk`）；
//! - 单符号直达：`/pi` → `π`、`/alpha` → `α`、`/inf` → `∞`、`/check` → `✓`、`/star` → `★`、`/rmb` → `¥` 等；
//! - 实用动态命令：`/time`（`/sj`）、`/date`（`/rq`）、`/week`（`/xq`）、`/ts`、`/iso`、`/uuid`；
//! - `/单词` 补全：输入 `/com`、`/pl`、`/sw`、`/gr` 等自动补全常见 Agent / CLI 斜杠命令与英文单词
//!   （如 `/compact`、`/plan`、`/swarm`、`/grill-me`），并记住你常用的 `/命令` 优先排序；
//! - 路径原文保护：输入 `/etc/nixos/flake.nix` 等路径时自动保留原文，空格直接上屏。

/// 单个快捷符号分组的公开元数据（供 CLI `pliers guide` 动态展示）
#[derive(Debug, Clone, Copy)]
pub struct SymbolGroupInfo {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub items: &'static [&'static str],
}

/// `/` 面板中的内置动态命令类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashDynamic {
    Time,
    Date,
    Week,
    Timestamp,
    Iso,
    Uuid,
}

/// `/` 面板产出的结构化条目（由引擎决定直接上屏、记录命令频率或下钻展开分类）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashEntry {
    /// 直接上屏文本（符号、动态时间、原文兜底，不记词频）
    Text(String),
    /// 斜杠命令补全（如 `/compact`、`/plan`，上屏时记录个人频率以便下次排前面）
    Command(String),
    /// 可下钻的分类入口（显示 `label`，选中后将预编辑替换为 `expand_to` 并展开）
    Category { label: String, expand_to: String },
}

/// 单打 `/` 时紧跟在 `/` 后面的高频速选符号
const QUICK_DEFAULTS: &[&str] = &["→", "✓", "★"];

/// 全部符号与 Emoji 分组（首项别名用于展示与下钻目标）
const GROUPS: &[SymbolGroupInfo] = &[
    SymbolGroupInfo {
        name: "表情",
        aliases: &["bq", "emoji", "em", "biaoqing", "face", "smile"],
        items: &[
            "😀", "😂", "🤣", "😊", "😍", "🤔", "😅", "😭", "😎", "🥳", "👍", "👎", "👏", "🙏",
            "👌", "🎉", "🔥", "❤️", "✨", "🚀", "💡", "✅", "❌", "⚠️", "💯", "👀", "🤝", "💪",
        ],
    },
    SymbolGroupInfo {
        name: "箭头",
        aliases: &["jt", "arrow", "jiantou"],
        items: &[
            "→", "←", "↑", "↓", "↔", "↕", "⇒", "⇐", "⇔", "↗", "↘", "↙", "↖", "↵", "↩", "↪",
        ],
    },
    SymbolGroupInfo {
        name: "数学",
        aliases: &["sx", "math", "shuxue"],
        items: &[
            "≠", "≤", "≥", "≈", "±", "×", "÷", "∞", "√", "∑", "∫", "π", "∂", "∆", "∈", "∉", "⊂",
            "⊆", "∪", "∩", "∵", "∴", "∝", "⊥", "∥",
        ],
    },
    SymbolGroupInfo {
        name: "序号",
        aliases: &["xh", "num", "xuhao", "index"],
        items: &[
            "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩", "⑪", "⑫", "Ⅰ", "Ⅱ", "Ⅲ", "Ⅳ", "Ⅴ",
            "Ⅵ", "Ⅶ", "Ⅷ", "Ⅸ", "Ⅹ",
        ],
    },
    SymbolGroupInfo {
        name: "标记",
        aliases: &["fh", "sym", "mark", "fuhao", "symbol"],
        items: &[
            "✓", "✗", "✔", "✘", "★", "☆", "♥", "♦", "♠", "♣", "•", "·", "※", "§", "¶", "†", "‡",
            "©", "®", "™", "°", "№",
        ],
    },
    SymbolGroupInfo {
        name: "希腊",
        aliases: &["xl", "greek", "xila"],
        items: &[
            "α", "β", "γ", "δ", "ε", "ζ", "η", "θ", "λ", "μ", "ν", "ξ", "π", "ρ", "σ", "τ", "φ",
            "χ", "ψ", "ω", "Δ", "Σ", "Ω", "Φ", "Ψ", "Λ", "Θ",
        ],
    },
    SymbolGroupInfo {
        name: "单位",
        aliases: &["dw", "unit", "danwei", "money", "currency"],
        items: &[
            "℃", "℉", "°", "‰", "¥", "$", "€", "£", "¢", "㎡", "㎥", "㎞", "㎏", "㎜", "㎝",
        ],
    },
    SymbolGroupInfo {
        name: "标点",
        aliases: &["bd", "punct", "biaodian"],
        items: &[
            "「", "」", "『", "』", "【", "】", "〔", "〕", "〈", "〉", "《", "》", "—", "…", "·",
            "～", "、",
        ],
    },
    SymbolGroupInfo {
        name: "方块",
        aliases: &["fk", "box", "geo", "fangkuai", "shape"],
        items: &[
            "■", "□", "▪", "▫", "▲", "△", "▼", "▽", "◆", "◇", "○", "●", "◎", "◯", "◀", "▶",
        ],
    },
    SymbolGroupInfo {
        name: "手势",
        aliases: &["ss", "hand", "shoushi"],
        items: &[
            "👍", "👎", "👌", "👏", "🙏", "🤝", "✌️", "🤞", "🤘", "👋", "💪", "🫶", "👆", "👇",
            "👈", "👉", "🫡",
        ],
    },
    SymbolGroupInfo {
        name: "开发",
        aliases: &["kf", "dev", "code", "kaifa", "tool"],
        items: &[
            "🚀", "🐛", "✨", "🔥", "💡", "📝", "🔧", "⚙️", "📦", "🔒", "🔑", "⚡", "✅", "❌",
            "⚠️", "🚧", "📌", "🏷️", "💻", "🖥️", "🤖", "🧪", "📊",
        ],
    },
    SymbolGroupInfo {
        name: "天气",
        aliases: &["tq", "weather", "tianqi"],
        items: &[
            "☀️", "⛅", "☁️", "🌧️", "⛈️", "❄️", "🌈", "⚡", "🔥", "💧", "🌊", "🌸", "🌹", "🍀",
            "🌲", "🌙", "⭐",
        ],
    },
    SymbolGroupInfo {
        name: "美食",
        aliases: &["ms", "food", "meishi"],
        items: &[
            "☕", "🍵", "🧋", "🍺", "🍷", "🍜", "🍚", "🥟", "🍕", "🍔", "🍣", "🍰", "🍉", "🍓",
            "🍎", "🍑",
        ],
    },
    SymbolGroupInfo {
        name: "动物",
        aliases: &["cw", "animal", "chongwu", "pet"],
        items: &[
            "🐱", "🐶", "🐼", "🦊", "🐰", "🐻", "🐯", "🦁", "🐸", "🐧", "🦆", "🦉", "🐳", "🦋",
            "🐝", "🐢",
        ],
    },
    SymbolGroupInfo {
        name: "星期",
        aliases: &["xq", "week", "xingqi"],
        items: &["㈠", "㈡", "㈢", "㈣", "㈤", "㈥", "㈦", "㈧", "㈨", "㈩"],
    },
];

/// 单符号直达词表（输入 `/pi`、`/alpha`、`/check`、`/star`、`/rmb` 等直接出对应符号）
const DIRECT_SYMBOLS: &[(&[&str], &[&str])] = &[
    (&["pi"], &["π"]),
    (&["alpha"], &["α"]),
    (&["beta"], &["β"]),
    (&["gamma"], &["γ"]),
    (&["delta"], &["δ", "Δ"]),
    (&["epsilon"], &["ε"]),
    (&["theta"], &["θ", "Θ"]),
    (&["lambda"], &["λ", "Λ"]),
    (&["mu"], &["μ"]),
    (&["sigma"], &["σ", "Σ"]),
    (&["phi"], &["φ", "Φ"]),
    (&["omega"], &["ω", "Ω"]),
    (&["inf", "infinity"], &["∞"]),
    (&["neq"], &["≠"]),
    (&["le", "leq"], &["≤"]),
    (&["ge", "geq"], &["≥"]),
    (&["approx"], &["≈"]),
    (&["pm"], &["±"]),
    (&["mul"], &["×"]),
    (&["div"], &["÷"]),
    (&["sqrt"], &["√"]),
    (&["sum"], &["∑"]),
    (&["check", "ok", "dui"], &["✓", "✅", "✔"]),
    (&["cross", "cuo"], &["✗", "❌", "✘"]),
    (&["star", "xing"], &["★", "☆", "⭐"]),
    (&["heart", "xin"], &["❤️", "♥", "🫶"]),
    (&["fire", "huo"], &["🔥"]),
    (&["rocket"], &["🚀"]),
    (&["bulb"], &["💡"]),
    (&["warn"], &["⚠️"]),
    (&["deg", "degree", "du"], &["°", "℃", "℉"]),
    (&["rmb", "yuan"], &["¥"]),
    (&["usd", "dollar"], &["$"]),
    (&["eur", "euro"], &["€"]),
    (&["gbp"], &["£"]),
    (&["copy", "copyright"], &["©"]),
    (&["reg"], &["®"]),
    (&["tm"], &["™"]),
    (&["right", "you"], &["→", "⇒", "👉"]),
    (&["left", "zuo"], &["←", "⇐", "👈"]),
    (&["up", "shang"], &["↑", "👆"]),
    (&["down", "xia"], &["↓", "👇"]),
];

/// 动态命令元数据（用于精确匹配、前缀补全与目录展示）
const DYNAMIC_ENTRIES: &[(&str, &str, &[&str], SlashDynamic)] = &[
    (
        "时间",
        "/time",
        &["time", "sj", "shijian"],
        SlashDynamic::Time,
    ),
    ("日期", "/date", &["date", "rq", "riqi"], SlashDynamic::Date),
    (
        "星期",
        "/week",
        &["week", "xq", "xingqi"],
        SlashDynamic::Week,
    ),
    (
        "时间戳",
        "/ts",
        &["ts", "timestamp"],
        SlashDynamic::Timestamp,
    ),
    ("ISO时间", "/iso", &["iso"], SlashDynamic::Iso),
    ("UUID", "/uuid", &["uuid"], SlashDynamic::Uuid),
];

/// 常见 AI Agent / 终端 CLI 斜杠命令高频表（优先用于 `/单词` 补全，含带 `-` 的复合命令）
const SLASH_COMMANDS: &[&str] = &[
    "compact",
    "plan",
    "clear",
    "help",
    "status",
    "model",
    "review",
    "commit",
    "init",
    "config",
    "reset",
    "exit",
    "quit",
    "resume",
    "export",
    "cost",
    "memory",
    "doctor",
    "login",
    "logout",
    "diff",
    "undo",
    "redo",
    "search",
    "browser",
    "schedule",
    "goal",
    "swarm",
    "teamwork",
    "learn",
    "boost",
    "grill-me",
    "mcp",
    "agents",
    "skills",
    "hooks",
    "plugins",
    "context",
    "permissions",
    "vim",
    "theme",
    "fast",
    "think",
    "bug",
    "release",
    "rename",
    "pin",
    "archive",
    "delete",
    "new",
    "add",
    "remove",
    "list",
    "update",
    "install",
    "upgrade",
    "run",
    "test",
    "build",
    "debug",
    "stats",
    "usage",
    "version",
    "fork",
    "merge",
    "branch",
    "sync",
    "push",
    "pull",
    "fetch",
];

/// 返回全部快捷符号/Emoji 分组（供帮助页动态展示）
pub fn groups() -> &'static [SymbolGroupInfo] {
    GROUPS
}

/// 返回单独输入 `/` 时的默认速选符号
pub fn quick_defaults() -> &'static [&'static str] {
    QUICK_DEFAULTS
}

/// 返回内置高频斜杠命令表（供 `/单词` 补全与帮助页展示）
pub fn slash_commands() -> &'static [&'static str] {
    SLASH_COMMANDS
}

/// 判断是否精确命中某个动态命令（如 `/time`、`/date`、`/uuid`）
pub fn match_dynamic(buffer: &str) -> Option<SlashDynamic> {
    let rest = buffer.strip_prefix('/')?;
    if rest.is_empty() {
        return None;
    }
    let key = rest.to_ascii_lowercase();
    for &(_, _, aliases, kind) in DYNAMIC_ENTRIES {
        if aliases.contains(&key.as_str()) {
            return Some(kind);
        }
    }
    None
}

/// 判断以 `/` 开头的缓冲是否已经转成路径/非命令原文（例如 `/etc/nixos`、`/var/log`、`/Users`）：
///
/// * 单独 `//` 作为分类目录入口不视为路径；
/// * 带 `-` 但前缀命中内置斜杠命令（如 `/grill-me`）不视为路径；
/// * 一旦出现大写、数字或 `/` `.` `_` `:` `@` `+` `~` 等路径字符，视为路径原文。
pub fn is_path_like(buffer: &str) -> bool {
    if buffer == "//" {
        return false;
    }
    let Some(rest) = buffer.strip_prefix('/') else {
        return false;
    };
    if rest.contains('-')
        && rest.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        && SLASH_COMMANDS.iter().any(|cmd| cmd.starts_with(rest))
    {
        return false;
    }
    rest.chars().any(|c| {
        c.is_ascii_uppercase()
            || c.is_ascii_digit()
            || matches!(c, '/' | '-' | '_' | '.' | ':' | '@' | '+' | '~')
    })
}

/// 路径/符号模式下允许并入缓冲的符号字符
pub fn is_path_connector(ch: char) -> bool {
    matches!(ch, '/' | '-' | '_' | '.' | ':' | '@' | '+' | '~')
}

/// 构造全部分类目录入口（符号分组 + 动态命令）
fn all_category_entries() -> Vec<SlashEntry> {
    let mut out = Vec::with_capacity(GROUPS.len() + DYNAMIC_ENTRIES.len());
    for group in GROUPS {
        let primary = group.aliases[0];
        out.push(SlashEntry::Category {
            label: format!("{} /{primary}", group.name),
            expand_to: format!("/{primary}"),
        });
    }
    for &(name, cmd, _, _) in DYNAMIC_ENTRIES {
        if cmd == "/week" {
            continue; // 与 `星期 /xq` 合并，避免重复目录项
        }
        out.push(SlashEntry::Category {
            label: format!("{name} {cmd}"),
            expand_to: cmd.to_string(),
        });
    }
    out
}

/// 生成结构化的 `/` 面板候选列表（不包含动态时间值本身，由 `Engine` 在调用处按 `match_dynamic` 注入，
/// 并支持把英文词库前缀补全融入 `/单词` 候选）。
pub fn resolve(
    buffer: &str,
    english_completions: &[String],
    command_boosts: &std::collections::HashMap<String, i64>,
) -> Vec<SlashEntry> {
    let Some(rest) = buffer.strip_prefix('/') else {
        return Vec::new();
    };

    // 1. 单独 `/`：第 1 项保留 `/` 方便空格秒出斜杠，紧跟高频速选符号与可下钻分类目录
    if rest.is_empty() {
        let mut out = Vec::new();
        out.push(SlashEntry::Text("/".to_string()));
        for &sym in QUICK_DEFAULTS {
            out.push(SlashEntry::Text(sym.to_string()));
        }
        out.extend(all_category_entries());
        return out;
    }

    // 2. 单独 `//`：第 1 项 `//`（不干扰代码注释），后面直接展示全部分类目录
    if rest == "/" {
        let mut out = vec![SlashEntry::Text("//".to_string())];
        out.extend(all_category_entries());
        return out;
    }

    if is_path_like(buffer) {
        return vec![SlashEntry::Text(buffer.to_string())];
    }

    let key = rest.to_ascii_lowercase();
    let mut out: Vec<SlashEntry> = Vec::new();

    // 3. 精确命中某个符号分组别名（如 `/jt`、`/sx`、`/bq`、`/emoji`）
    if let Some(group) = GROUPS.iter().find(|g| g.aliases.contains(&key.as_str())) {
        for &item in group.items {
            push_unique(&mut out, SlashEntry::Text(item.to_string()));
        }
        // 同时若它本身也是常见英文/Agent 命令（如 `/code`、`/dev`、`/bug`、`/week`），附上对应命令候选
        if SLASH_COMMANDS.contains(&key.as_str()) {
            push_unique(&mut out, SlashEntry::Command(format!("/{key}")));
        } else {
            push_unique(&mut out, SlashEntry::Text(buffer.to_string()));
        }
        return out;
    }

    // 4. 精确命中单符号直达（如 `/pi`、`/alpha`、`/check`、`/star`、`/rmb`）
    let mut direct_exact = false;
    for &(aliases, syms) in DIRECT_SYMBOLS {
        if aliases.contains(&key.as_str()) {
            direct_exact = true;
            for &sym in syms {
                push_unique(&mut out, SlashEntry::Text(sym.to_string()));
            }
        }
    }

    // 5. 收集 `/单词` 补全候选（内置 Agent/CLI 命令 + 英文词库前缀，按个人使用频率 > 精确匹配 > 内置命令 > 词库词频排序）
    let cmd_candidates = build_slash_commands(&key, english_completions, command_boosts);

    // 6. 收集分组匹配（前缀 > 子串 > 子序列 / 1 字符误拼容错）
    let matched_groups = match_groups_fuzzy(&key);

    if direct_exact {
        // 精确命中单符号直达（如 `/pi` → `π`）：单符号排最前，后面附带 `/单词` 补全（如 `/pin`）和原文
        for cmd in cmd_candidates.into_iter().take(6) {
            push_unique(&mut out, SlashEntry::Command(cmd));
        }
        push_unique(&mut out, SlashEntry::Text(buffer.to_string()));
        return out;
    }

    // 精确命中 `/help`：把 `/help` 放首位（方便 Agent 直接发 `/help`），后面附带分类目录供查阅
    if key == "help" {
        push_unique(&mut out, SlashEntry::Command("/help".to_string()));
        for cmd in cmd_candidates {
            push_unique(&mut out, SlashEntry::Command(cmd));
        }
        for entry in all_category_entries() {
            push_unique(&mut out, entry);
        }
        return out;
    }

    // 若只有强符号前缀/容错命中且没有 `/命令` 精确命中（例如 `/emjoi`、`/tj`、`/arw`、`/grk`、`/arr`）：
    // 把对应分类的符号和可下钻分类入口优先展示，同时把 `/单词` 补全一并给出！
    let has_exact_cmd = cmd_candidates
        .first()
        .is_some_and(|c| c.eq_ignore_ascii_case(buffer));
    let has_boosted_cmd = cmd_candidates
        .first()
        .is_some_and(|c| command_boosts.get(c).copied().unwrap_or(0) > 0);
    let strong_symbol_only = !matched_groups.is_empty()
        && !has_exact_cmd
        && !has_boosted_cmd
        && (cmd_candidates.is_empty() || matched_groups[0].1 == MatchTier::Typo);

    if strong_symbol_only {
        // 直接预览最匹配的分组符号 + 下钻入口，不让用户多敲一步
        for &(group, _) in matched_groups.iter().take(2) {
            let primary = group.aliases[0];
            push_unique(
                &mut out,
                SlashEntry::Category {
                    label: format!("{} /{primary}", group.name),
                    expand_to: format!("/{primary}"),
                },
            );
            for &item in group.items.iter().take(6) {
                push_unique(&mut out, SlashEntry::Text(item.to_string()));
            }
        }
        for cmd in cmd_candidates.into_iter().take(4) {
            push_unique(&mut out, SlashEntry::Command(cmd));
        }
    } else {
        // 默认以 `/单词` 补全为主（特别适配 Agent `/compact`、`/plan`、`/swarm`、`/review` 等），
        // 同时将前缀匹配到的动态命令/符号分组入口与单符号附在后面
        for cmd in cmd_candidates.into_iter().take(8) {
            push_unique(&mut out, SlashEntry::Command(cmd));
        }
        // 前缀命中动态命令入口（如 `/ti` → `时间 /time`，`/uu` → `UUID /uuid`）
        for &(name, cmd, aliases, _) in DYNAMIC_ENTRIES {
            if aliases.iter().any(|a| a.starts_with(&key)) {
                push_unique(
                    &mut out,
                    SlashEntry::Category {
                        label: format!("{name} {cmd}"),
                        expand_to: cmd.to_string(),
                    },
                );
            }
        }
        // 前缀/模糊命中符号分组：展示可下钻入口 + 少量预览符号
        for &(group, tier) in matched_groups.iter().take(3) {
            let primary = group.aliases[0];
            push_unique(
                &mut out,
                SlashEntry::Category {
                    label: format!("{} /{primary}", group.name),
                    expand_to: format!("/{primary}"),
                },
            );
            if tier == MatchTier::Prefix {
                for &item in group.items.iter().take(4) {
                    push_unique(&mut out, SlashEntry::Text(item.to_string()));
                }
            }
        }
        // 前缀命中单符号（如 `/alp` → `α`）
        if key.len() >= 2 {
            for &(aliases, syms) in DIRECT_SYMBOLS {
                if aliases.iter().any(|a| a.starts_with(&key)) {
                    for &sym in syms.iter().take(2) {
                        push_unique(&mut out, SlashEntry::Text(sym.to_string()));
                    }
                }
            }
        }
    }

    // 原文兜底：确保任何时候都能直接上屏用户输入（如 `/etc`、`/foo`）
    if !out.iter().any(|e| match e {
        SlashEntry::Text(t) | SlashEntry::Command(t) => t == buffer,
        SlashEntry::Category { .. } => false,
    }) {
        out.push(SlashEntry::Text(buffer.to_string()));
    }
    out
}

/// 兼容旧签名：返回纯文本候选列表（忽略下钻元数据，用于简单单测与外部调用）
pub fn candidates(buffer: &str) -> Vec<String> {
    let empty_boosts = std::collections::HashMap::new();
    resolve(buffer, &[], &empty_boosts)
        .into_iter()
        .map(|entry| match entry {
            SlashEntry::Text(t) | SlashEntry::Command(t) => t,
            SlashEntry::Category { label, .. } => label,
        })
        .collect()
}

fn push_unique(out: &mut Vec<SlashEntry>, item: SlashEntry) {
    if !out.contains(&item) {
        out.push(item);
    }
}

fn build_slash_commands(
    key: &str,
    english_completions: &[String],
    command_boosts: &std::collections::HashMap<String, i64>,
) -> Vec<String> {
    let mut raw: Vec<(String, i64, u8, usize)> = Vec::new();
    let push = |raw: &mut Vec<(String, i64, u8, usize)>, word: &str, tier: u8, order: usize| {
        let lower = word.to_ascii_lowercase();
        let slash = format!("/{lower}");
        if raw.iter().any(|(w, _, _, _)| w == &slash) {
            return;
        }
        let boost = command_boosts.get(&slash).copied().unwrap_or(0);
        let exact_penalty: u8 = u8::from(lower != key);
        // 优先级（未用过时）：
        // 0 = 精确内置 Agent/CLI 命令；1 = 前缀内置 Agent/CLI 命令（如 `/com` → `/compact` 胜过英文短词 `/com`）；
        // 2 = 精确英文词库词；3 = 前缀英文词库词；
        // 4 = 内置命令子序列/容错纠错（如 `/comapct` → `/compact`）。
        let rank = tier * 2 + exact_penalty;
        raw.push((slash, boost, rank, order));
    };

    // 1. 内置高频 Agent / CLI 命令（前缀匹配优先，允许 1 字母起）
    for (idx, &cmd) in SLASH_COMMANDS.iter().enumerate() {
        if cmd.starts_with(key) {
            push(&mut raw, cmd, 0, idx);
        }
    }
    // 2. 英文词库前缀补全（2 字母起，避免单字母洪泛；统一小写作为斜杠命令）
    if key.len() >= 2 {
        for (idx, word) in english_completions.iter().enumerate() {
            if word.len() >= key.len()
                && word.is_ascii()
                && word[..key.len()].eq_ignore_ascii_case(key)
            {
                push(&mut raw, word, 1, idx);
            }
        }
    }
    // 3. 若内置与词库都未前缀命中且长度 >= 3，尝试对内置 Agent 命令做容错补全：
    //    - 子序列要求首字母一致（如 `/cmpt` → `/compact`、`/grlm` → `/grill-me`），避免 `/etc` 误撞 `/fetch`；
    //    - 1 字符编辑/换位容错（如 `/comapct` → `/compact`）在长度 >= 4 时允许首字母换位。
    if raw.is_empty() && key.len() >= 3 {
        let first = key.as_bytes()[0];
        for (idx, &cmd) in SLASH_COMMANDS.iter().enumerate() {
            let same_first = cmd.as_bytes().first().copied() == Some(first);
            let matched = (same_first && (is_one_edit_away(key, cmd) || is_subsequence(key, cmd)))
                || (key.len() >= 4 && is_one_edit_away(key, cmd));
            if matched {
                push(&mut raw, cmd, 2, idx);
            }
        }
    }

    // 排序：用户历史选中过的 `/命令` 最前 → 精确匹配内置命令 → 精确匹配英文 → 前缀内置命令 → 前缀英文
    raw.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    raw.into_iter().map(|(w, _, _, _)| w).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MatchTier {
    Prefix = 0,
    Typo = 1,
    Substring = 2,
    Subsequence = 3,
}

fn match_groups_fuzzy(key: &str) -> Vec<(&'static SymbolGroupInfo, MatchTier)> {
    let mut hits: Vec<(&'static SymbolGroupInfo, MatchTier)> = Vec::new();
    for group in GROUPS {
        let mut best: Option<MatchTier> = None;
        for &alias in group.aliases {
            let tier = if alias.starts_with(key) {
                Some(MatchTier::Prefix)
            } else if key.len() >= 2 && is_one_edit_away(key, alias) {
                Some(MatchTier::Typo)
            } else if key.len() >= 2 && alias.contains(key) {
                Some(MatchTier::Substring)
            } else if key.len() >= 3 && is_subsequence(key, alias) {
                Some(MatchTier::Subsequence)
            } else {
                None
            };
            if let Some(t) = tier {
                best = Some(best.map_or(t, |old| old.min(t)));
            }
        }
        if let Some(tier) = best {
            hits.push((group, tier));
        }
    }
    hits.sort_by_key(|(_, tier)| *tier);
    hits
}

/// 判断 `needle` 是否为 `haystack` 的有序子序列（如 `arw` ∈ `arrow`，`grk` ∈ `greek`）
fn is_subsequence(needle: &str, haystack: &str) -> bool {
    if needle.len() > haystack.len() {
        return false;
    }
    let mut hay = haystack.bytes();
    for b in needle.bytes() {
        if !hay.any(|h| h == b) {
            return false;
        }
    }
    true
}

/// 判断两 ASCII 串是否相差 1 次相邻换位（如 `tj`↔`jt`、`emjoi`↔`emoji`）或长度 >= 4 时编辑距离为 1
fn is_one_edit_away(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab == bb {
        return false;
    }
    // 1. 相邻交换（允许 2 字母缩写如 `tj` ↔ `jt`、`xs` ↔ `sx`）
    if ab.len() == bb.len() && ab.len() >= 2 {
        let mut diffs = Vec::new();
        for i in 0..ab.len() {
            if ab[i] != bb[i] {
                diffs.push(i);
                if diffs.len() > 2 {
                    break;
                }
            }
        }
        if diffs.len() == 2
            && diffs[1] == diffs[0] + 1
            && ab[diffs[0]] == bb[diffs[1]]
            && ab[diffs[1]] == bb[diffs[0]]
        {
            return true;
        }
        // 单字符替换仅对长度 >= 4 的词启用，避免 2 字母短缩写乱匹配
        if diffs.len() == 1 && ab.len() >= 4 {
            return true;
        }
    }
    // 2. 多打/漏打 1 个字符（长度 >= 4）
    if ab.len().abs_diff(bb.len()) == 1 && ab.len().min(bb.len()) >= 3 {
        let (short, long) = if ab.len() < bb.len() {
            (ab, bb)
        } else {
            (bb, ab)
        };
        let (mut i, mut j, mut skipped) = (0, 0, false);
        while i < short.len() && j < long.len() {
            if short[i] == long[j] {
                i += 1;
                j += 1;
            } else if !skipped {
                skipped = true;
                j += 1;
            } else {
                return false;
            }
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 常用分类中英别名均可命中() {
        let jt = candidates("/jt");
        assert_eq!(jt[0], "→");
        assert!(jt.contains(&"⇔".to_string()));
        assert_eq!(jt.last().map(String::as_str), Some("/jt"));

        assert_eq!(candidates("/arrow")[0], "→");
        assert_eq!(candidates("/sx")[0], "≠");
        assert_eq!(candidates("/math")[0], "≠");
        assert_eq!(candidates("/xh")[0], "①");
        assert_eq!(candidates("/xl")[0], "α");
        assert_eq!(candidates("/dw")[0], "℃");
        assert_eq!(candidates("/fh")[0], "✓");
        assert_eq!(candidates("/bq")[0], "😀");
        assert_eq!(candidates("/emoji")[0], "😀");
        assert_eq!(candidates("/ss")[0], "👍");
        assert_eq!(candidates("/kf")[0], "🚀");
        assert_eq!(candidates("/dev")[0], "🚀");
        assert_eq!(candidates("/tq")[0], "☀️");
        assert_eq!(candidates("/ms")[0], "☕");
        assert_eq!(candidates("/cw")[0], "🐱");
    }

    #[test]
    fn 单独斜杠与双斜杠提供可下钻分类目录且不干扰路径() {
        let empty = std::collections::HashMap::new();
        let root = resolve("/", &[], &empty);
        assert_eq!(root[0], SlashEntry::Text("/".into()));
        assert!(root.iter().any(|e| matches!(
            e,
            SlashEntry::Category { expand_to, .. } if expand_to == "/bq"
        )));

        let dbl = resolve("//", &[], &empty);
        assert_eq!(dbl[0], SlashEntry::Text("//".into()));
        assert!(dbl.iter().any(|e| matches!(
            e,
            SlashEntry::Category { expand_to, .. } if expand_to == "/jt"
        )));

        assert_eq!(candidates("/etc"), vec!["/etc"]);
        assert!(is_path_like("/etc/nixos"));
        assert_eq!(candidates("/etc/nixos"), vec!["/etc/nixos"]);
        assert!(!is_path_like("/jt"));
        assert!(!is_path_like("/grill-me"));
    }

    #[test]
    fn 模糊匹配容错与单符号直达可用() {
        let empty = std::collections::HashMap::new();
        // 误拼容错：/emjoi → 表情，/tj → 箭头
        let em = resolve("/emjoi", &[], &empty);
        assert!(em.contains(&SlashEntry::Text("😀".into())), "{em:?}");
        let tj = resolve("/tj", &[], &empty);
        assert!(tj.contains(&SlashEntry::Text("→".into())), "{tj:?}");
        // 子序列：/arw → 箭头，/grk → 希腊
        let arw = resolve("/arw", &[], &empty);
        assert!(arw.contains(&SlashEntry::Text("→".into())), "{arw:?}");
        let grk = resolve("/grk", &[], &empty);
        assert!(grk.contains(&SlashEntry::Text("α".into())), "{grk:?}");
        // 单符号直达
        assert_eq!(candidates("/pi")[0], "π");
        assert_eq!(candidates("/alpha")[0], "α");
        assert_eq!(candidates("/check")[0], "✓");
        assert_eq!(candidates("/rmb")[0], "¥");
    }

    #[test]
    fn 斜杠命令补全支持内置命令英文词库与个人频率优先() {
        let mut boosts = std::collections::HashMap::new();
        let eng = vec!["compact".into(), "compile".into(), "compare".into()];

        let list = resolve("/com", &eng, &boosts);
        assert_eq!(list[0], SlashEntry::Command("/compact".into()), "{list:?}");
        assert!(list.contains(&SlashEntry::Command("/commit".into())));
        assert!(list.contains(&SlashEntry::Command("/compile".into())));

        // 带连字符的 Agent 复合命令也能补全
        let grill = resolve("/grill", &[], &boosts);
        assert_eq!(
            grill[0],
            SlashEntry::Command("/grill-me".into()),
            "{grill:?}"
        );

        // 拼错的 Agent 命令也能容错补全
        let typo = resolve("/comapct", &[], &boosts);
        assert_eq!(typo[0], SlashEntry::Command("/compact".into()), "{typo:?}");

        // 用户用过 /compile 后下次优先排在最前
        boosts.insert("/compile".into(), 3);
        let boosted = resolve("/com", &eng, &boosts);
        assert_eq!(
            boosted[0],
            SlashEntry::Command("/compile".into()),
            "{boosted:?}"
        );
    }
}
