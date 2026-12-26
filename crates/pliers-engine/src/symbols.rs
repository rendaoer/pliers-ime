//! 快捷特殊符号面板（`/` 前缀触发）。
//!
//! 在中文模式下非组词态输入 `/` 即可呼出快捷符号：
//! - 仅打 `/`：第 1 项为 `"/"`（空格直接上屏斜杠），后续为高频速选符号；
//! - 打 `/jt` 或 `/arrow`：箭头符号 `→ ← ↑ ↓ ↔ ⇒ ⇔ ...`；
//! - 打 `/sx` 或 `/math`：数学符号 `≠ ≤ ≥ ≈ ± × ÷ ∞ √ ∑ ...`；
//! - 打 `/xh` 或 `/num`：序号 `① ② ③ ... Ⅰ Ⅱ Ⅲ ...`；
//! - 打 `/fh` 或 `/sym`：标记 `✓ ✗ ★ ☆ • ※ © ® ™ ...`；
//! - 打 `/xl` 或 `/greek`：希腊字母 `α β γ δ ... Δ Σ Ω`；
//! - 打 `/dw` 或 `/unit`：单位货币 `℃ ℉ ° ‰ ¥ $ € £ ㎡ ...`；
//! - 打 `/bd` 或 `/punct`：排版标点 `「 」 『 』 【 】 — …`；
//! - 打 `/fk` 或 `/box`：几何方块 `■ □ ▲ △ ◆ ◇ ○ ●`；
//! - 打 `/bq` 或 `/emoji`：常用彩绘 Emoji（以及 `/ss` 手势、`/kf` 开发、`/tq` 天气、`/ms` 美食、`/cw` 动物）；
//! - 若继续输入路径（如 `/etc/nixos/flake.nix`），自动退化为路径原文保留在选词框，空格直接上屏。

/// 单个快捷符号分组的公开元数据（供 CLI `pliers guide` 动态展示）
#[derive(Debug, Clone, Copy)]
pub struct SymbolGroupInfo {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub items: &'static [&'static str],
}

const QUICK_DEFAULTS: &[&str] = &[
    "→", "←", "✓", "✗", "★", "≠", "≤", "≥", "±", "×", "÷", "℃", "•", "…",
];

const GROUPS: &[SymbolGroupInfo] = &[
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
            "≠", "≤", "≥", "≈", "±", "×", "÷", "∞", "√", "∑", "∫", "π", "∂", "∆", "∈", "∉",
            "⊂", "⊆", "∪", "∩", "∵", "∴", "∝", "⊥", "∥",
        ],
    },
    SymbolGroupInfo {
        name: "序号",
        aliases: &["xh", "num", "xuhao"],
        items: &[
            "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩", "⑪", "⑫", "Ⅰ", "Ⅱ", "Ⅲ", "Ⅳ",
            "Ⅴ", "Ⅵ", "Ⅶ", "Ⅷ", "Ⅸ", "Ⅹ",
        ],
    },
    SymbolGroupInfo {
        name: "常用标记",
        aliases: &["fh", "sym", "mark", "fuhao"],
        items: &[
            "✓", "✗", "✔", "✘", "★", "☆", "♥", "♦", "♠", "♣", "•", "·", "※", "§", "¶", "†",
            "‡", "©", "®", "™", "°", "№",
        ],
    },
    SymbolGroupInfo {
        name: "希腊字母",
        aliases: &["xl", "greek", "xila"],
        items: &[
            "α", "β", "γ", "δ", "ε", "ζ", "η", "θ", "λ", "μ", "ν", "ξ", "π", "ρ", "σ", "τ",
            "φ", "χ", "ψ", "ω", "Δ", "Σ", "Ω", "Φ", "Ψ", "Λ", "Θ",
        ],
    },
    SymbolGroupInfo {
        name: "单位货币",
        aliases: &["dw", "unit", "danwei"],
        items: &[
            "℃", "℉", "°", "‰", "¥", "$", "€", "£", "¢", "㎡", "㎥", "㎞", "㎏", "㎜", "㎝",
        ],
    },
    SymbolGroupInfo {
        name: "排版标点",
        aliases: &["bd", "punct", "biaodian"],
        items: &[
            "「", "」", "『", "』", "【", "】", "〔", "〕", "〈", "〉", "《", "》", "—", "…",
            "·", "～", "、",
        ],
    },
    SymbolGroupInfo {
        name: "几何方块",
        aliases: &["fk", "box", "geo", "fangkuai"],
        items: &[
            "■", "□", "▪", "▫", "▲", "△", "▼", "▽", "◆", "◇", "○", "●", "◎", "◯", "◀", "▶",
        ],
    },
    SymbolGroupInfo {
        name: "带圈序数",
        aliases: &["xq", "week", "xingqi"],
        items: &["㈠", "㈡", "㈢", "㈣", "㈤", "㈥", "㈦", "㈧", "㈨", "㈩"],
    },
    SymbolGroupInfo {
        name: "常用表情",
        aliases: &["bq", "emoji", "em", "biaoqing"],
        items: &[
            "😀", "😂", "🤣", "😊", "😍", "🤔", "😅", "😭", "😎", "🥳", "👍", "👎", "👏", "🙏",
            "👌", "🎉", "🔥", "❤️", "✨", "🚀", "💡", "✅", "❌", "⚠️", "💯", "👀", "🤝", "💪",
        ],
    },
    SymbolGroupInfo {
        name: "手势表情",
        aliases: &["ss", "hand", "shoushi"],
        items: &[
            "👍", "👎", "👌", "👏", "🙏", "🤝", "✌️", "🤞", "🤘", "👋", "💪", "🫶", "👆", "👇",
            "👈", "👉", "🫡",
        ],
    },
    SymbolGroupInfo {
        name: "开发工作",
        aliases: &["kf", "dev", "code", "kaifa"],
        items: &[
            "🚀", "🐛", "✨", "🔥", "💡", "📝", "🔧", "⚙️", "📦", "🔒", "🔑", "⚡", "✅", "❌",
            "⚠️", "🚧", "📌", "🏷️", "💻", "🖥️", "🤖", "🧪", "📊",
        ],
    },
    SymbolGroupInfo {
        name: "天气自然",
        aliases: &["tq", "weather", "tianqi"],
        items: &[
            "☀️", "⛅", "☁️", "🌧️", "⛈️", "❄️", "🌈", "⚡", "🔥", "💧", "🌊", "🌸", "🌹", "🍀",
            "🌲", "🌙", "⭐",
        ],
    },
    SymbolGroupInfo {
        name: "美食饮品",
        aliases: &["ms", "food", "meishi"],
        items: &[
            "☕", "🍵", "🧋", "🍺", "🍷", "🍜", "🍚", "🥟", "🍕", "🍔", "🍣", "🍰", "🍉", "🍓",
            "🍎", "🍑",
        ],
    },
    SymbolGroupInfo {
        name: "动物表情",
        aliases: &["cw", "animal", "chongwu"],
        items: &[
            "🐱", "🐶", "🐼", "🦊", "🐰", "🐻", "🐯", "🦁", "🐸", "🐧", "🦆", "🦉", "🐳", "🦋",
            "🐝", "🐢",
        ],
    },
];

/// 返回全部快捷符号/Emoji 分组（供帮助页动态展示）
pub fn groups() -> &'static [SymbolGroupInfo] {
    GROUPS
}

/// 返回单独输入 `/` 时的默认速选符号
pub fn quick_defaults() -> &'static [&'static str] {
    QUICK_DEFAULTS
}

/// 判断以 `/` 开头的缓冲是否已经转成路径/命令原文（例如 `/etc/nixos`、`/var-log`、`/Users`）：
/// 一旦后续出现 `/`、`-`、`_`、`.`、`:`、数字或大写字母，就视为路径原文而不再把数字当选词键。
pub fn is_path_like(buffer: &str) -> bool {
    let Some(rest) = buffer.strip_prefix('/') else {
        return false;
    };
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

/// 为以 `/` 开头的缓冲生成快捷符号候选
pub fn candidates(buffer: &str) -> Vec<String> {
    let Some(rest) = buffer.strip_prefix('/') else {
        return Vec::new();
    };
    if rest.is_empty() {
        let mut out = Vec::with_capacity(1 + QUICK_DEFAULTS.len());
        out.push("/".to_string());
        out.extend(QUICK_DEFAULTS.iter().map(|s| (*s).to_string()));
        return out;
    }
    if is_path_like(buffer) {
        return vec![buffer.to_string()];
    }
    let key = rest.to_ascii_lowercase();

    // 1. 精确命中某个分组别名
    for group in GROUPS {
        if group.aliases.contains(&key.as_str()) {
            let mut out: Vec<String> = group.items.iter().map(|s| (*s).to_string()).collect();
            out.push(buffer.to_string());
            return out;
        }
    }

    // 2. 前缀匹配别名（如 `/arr` → `arrow`，`/ma` → `math` + `mark`）
    let mut prefix_hits: Vec<String> = Vec::new();
    for group in GROUPS {
        if group.aliases.iter().any(|alias| alias.starts_with(&key)) {
            for &item in group.items.iter().take(6) {
                if !prefix_hits.iter().any(|old| old == item) {
                    prefix_hits.push(item.to_string());
                }
            }
        }
    }
    if !prefix_hits.is_empty() {
        prefix_hits.push(buffer.to_string());
        return prefix_hits;
    }

    // 3. 无命中分组：保留原文兜底（方便顺手输入 `/etc`、`/home` 等路径或命令）
    vec![buffer.to_string()]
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
    fn 单独斜杠与路径原文互不干扰() {
        let root = candidates("/");
        assert_eq!(root[0], "/");
        assert!(root.contains(&"→".to_string()));

        assert_eq!(candidates("/etc"), vec!["/etc"]);
        assert!(is_path_like("/etc/nixos"));
        assert_eq!(candidates("/etc/nixos"), vec!["/etc/nixos"]);
        assert!(!is_path_like("/jt"));
    }
}
