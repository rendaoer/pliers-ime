//! 离线简体 → 繁体转换（基于 `zhconv` crate 的 MediaWiki 词组级转换表）。
//!
//! 相比单字查表，词组级转换能自动消解绝大多数一简对多繁歧义
//! （如 `头发→頭髮` / `发现→發現`、`后面→後面` / `皇后→皇后`、`干净→乾淨` / `干活→幹活` 等）。

use zhconv::Variant;

/// 将简体中文字符串转为标准繁体中文（ASCII、英文、数字、Emoji 保持原样）
pub fn to_traditional(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    zhconv::zhconv(text, Variant::ZhHant)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 常用简繁与一简多繁词组转换准确() {
        assert_eq!(
            to_traditional("中文输入法设置与词库"),
            "中文輸入法設置與詞庫"
        );
        assert_eq!(to_traditional("后面和皇后"), "後面和皇后");
        assert_eq!(to_traditional("头发和发现"), "頭髮和發現");
        assert_eq!(to_traditional("家里和里程碑"), "家裡和里程碑");
        assert_eq!(to_traditional("干净地干活"), "乾淨地幹活");
        assert_eq!(to_traditional("历史日历"), "歷史日曆");
        assert_eq!(to_traditional("手表和表示"), "手錶和表示");
        assert_eq!(to_traditional("复杂复习恢复"), "複雜複習恢復");
        assert_eq!(to_traditional("软件硬件网络内存"), "軟件硬件網絡內存");
        assert_eq!(to_traditional("NixOS 100% 👍"), "NixOS 100% 👍");
    }
}
