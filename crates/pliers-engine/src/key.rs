//! 平台无关的按键抽象。
//!
//! 引擎状态机只看 [`Key`] 与 [`KeyInput`]，不依赖 X11 keysym、macOS keyCode 或 Windows VK；
//! 各平台前端（Wayland/XKB、未来的 macOS InputMethodKit、Windows TSF、IBus 等）
//! 只需在边界处把原生按键事件翻译成 [`Key`] 喂给引擎即可。

/// 平台无关的逻辑按键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// 可打印字符（已含当前 Shift / CapsLock 状态，如 `'a'`、`'A'`、`'1'`、`' '`、`','`）
    Char(char),
    /// 小键盘数字 `1..=9`（NumLock 开启时，与主键盘数字一样可直接选词）
    KeypadDigit(u8),
    Backspace,
    Enter,
    Escape,
    Tab,
    /// Shift+Tab（反向切换候选）
    BackTab,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    /// 通用 Shift（兼容未区分左右 Shift 的平台/测试）
    Shift,
    /// 左 Shift
    ShiftLeft,
    /// 右 Shift
    ShiftRight,
    /// 其他修饰键（Ctrl / Alt / Super / CapsLock 等；单独按下不打断联想或上文）
    Modifier,
    /// 其余引擎不关心的功能键（F1..F12、Home、End、Insert 等）
    Other,
}

impl Key {
    /// 空格键（即 `Key::Char(' ')`）
    pub const SPACE: Self = Self::Char(' ');

    /// 是否为修饰键（Shift / Ctrl / Alt / Super / CapsLock 等）
    pub const fn is_modifier(self) -> bool {
        matches!(
            self,
            Self::Shift | Self::ShiftLeft | Self::ShiftRight | Self::Modifier
        )
    }

    /// 是否为任意 Shift 键（左 / 右 / 通用）
    pub const fn is_shift(self) -> bool {
        matches!(self, Self::Shift | Self::ShiftLeft | Self::ShiftRight)
    }

    /// 是否为可打印半角字符（ASCII 0x20..=0x7e：字母、数字、标点、空格）
    pub const fn is_printable(self) -> bool {
        matches!(self, Self::Char(ch) if ch.is_ascii_graphic() || ch == ' ')
    }

    /// 若为 1..=9 选词数字键（主键盘或小键盘），返回 0-based 候选索引 `0..9`
    pub const fn selection_digit(self) -> Option<usize> {
        match self {
            Self::Char(ch @ '1'..='9') => Some((ch as u8 - b'1') as usize),
            Self::KeypadDigit(d @ 1..=9) => Some((d - 1) as usize),
            _ => None,
        }
    }

    /// 将 X11 / XKB keysym 翻译为平台无关的 [`Key`]（供 Wayland / X11 / IBus 前端使用）
    pub fn from_xkb_keysym(keysym: u32) -> Self {
        match keysym {
            xkb::BACKSPACE => Self::Backspace,
            xkb::RETURN | xkb::KP_ENTER => Self::Enter,
            xkb::ESCAPE => Self::Escape,
            xkb::TAB => Self::Tab,
            xkb::ISO_LEFT_TAB => Self::BackTab,
            xkb::DELETE => Self::Delete,
            xkb::LEFT => Self::Left,
            xkb::RIGHT => Self::Right,
            xkb::UP => Self::Up,
            xkb::DOWN => Self::Down,
            xkb::HOME => Self::Home,
            xkb::END => Self::End,
            xkb::PAGE_UP => Self::PageUp,
            xkb::PAGE_DOWN => Self::PageDown,
            xkb::SHIFT_L => Self::ShiftLeft,
            xkb::SHIFT_R => Self::ShiftRight,
            // 其余修饰键：Control / Caps_Lock / Shift_Lock / Meta / Alt / Super / Hyper / Level3
            0xffe3..=0xffee | 0xfe03 => Self::Modifier,
            xkb::KP_1..=xkb::KP_9 => Self::KeypadDigit((keysym - xkb::KP_1 + 1) as u8),
            // ASCII 可打印区间（0x20..=0x7e）与 X11 Unicode keysym（0x0100_0000 | codepoint）
            0x20..=0x7e => char::from_u32(keysym).map_or(Self::Other, Self::Char),
            0x0100_0100..=0x0110_ffff => {
                char::from_u32(keysym - 0x0100_0000).map_or(Self::Other, Self::Char)
            }
            _ => Self::Other,
        }
    }
}

/// 平台前端翻译好的按键事件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyInput {
    /// 物理按键标识（用于把同一按键的按下与抬起配对；引擎不关心具体平台编码）
    pub keycode: u32,
    /// 平台无关的逻辑按键（已含当前修饰键决定的大小写状态）
    pub key: Key,
    pub pressed: bool,
    /// Ctrl / Alt / Super 之一按着：这是快捷键，不能拿去组词
    pub shortcut: bool,
    /// 具体是 Ctrl 按着（用来认 Ctrl+空格；Alt+空格留给应用）
    pub ctrl: bool,
    /// 现在有输入框在用吗（没有的话按键只能原样转发）
    pub active: bool,
}

impl KeyInput {
    /// 构造一个「有焦点、无修饰键」的按键按下事件（用于 CLI 试打与单元测试）
    pub const fn press(key: Key) -> Self {
        Self {
            keycode: 0,
            key,
            pressed: true,
            shortcut: false,
            ctrl: false,
            active: true,
        }
    }

    /// 从 XKB / X11 原生按键事件构造 [`KeyInput`]（供 Wayland / X11 前端使用）
    pub fn from_xkb(
        keycode: u32,
        keysym: u32,
        pressed: bool,
        shortcut: bool,
        ctrl: bool,
        active: bool,
    ) -> Self {
        Self {
            keycode,
            key: Key::from_xkb_keysym(keysym),
            pressed,
            shortcut,
            ctrl,
            active,
        }
    }
}

/// X11 / XKB keysym 常量表（仅供 XKB 前端转换与测试使用，引擎核心逻辑不直接依赖）。
pub mod xkb {
    pub const SPACE: u32 = 0x20;
    pub const BACKSPACE: u32 = 0xff08;
    pub const RETURN: u32 = 0xff0d;
    pub const KP_ENTER: u32 = 0xff8d;
    pub const ESCAPE: u32 = 0xff1b;
    pub const TAB: u32 = 0xff09;
    pub const ISO_LEFT_TAB: u32 = 0xfe20;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const END: u32 = 0xff57;
    pub const DELETE: u32 = 0xffff;
    pub const COMMA: u32 = 0x2c;
    pub const PERIOD: u32 = 0x2e;
    pub const MINUS: u32 = 0x2d;
    pub const EQUAL: u32 = 0x3d;
    pub const SHIFT_L: u32 = 0xffe1;
    pub const SHIFT_R: u32 = 0xffe2;
    pub const KP_1: u32 = 0xffb1;
    pub const KP_9: u32 = 0xffb9;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xkb_keysym_正确映射为平台无关按键() {
        assert_eq!(Key::from_xkb_keysym(xkb::SPACE), Key::SPACE);
        assert_eq!(Key::from_xkb_keysym(b'a' as u32), Key::Char('a'));
        assert_eq!(Key::from_xkb_keysym(b'A' as u32), Key::Char('A'));
        assert_eq!(Key::from_xkb_keysym(xkb::BACKSPACE), Key::Backspace);
        assert_eq!(Key::from_xkb_keysym(xkb::RETURN), Key::Enter);
        assert_eq!(Key::from_xkb_keysym(xkb::KP_ENTER), Key::Enter);
        assert_eq!(Key::from_xkb_keysym(xkb::ISO_LEFT_TAB), Key::BackTab);
        assert_eq!(Key::from_xkb_keysym(xkb::SHIFT_L), Key::ShiftLeft);
        assert_eq!(Key::from_xkb_keysym(xkb::SHIFT_R), Key::ShiftRight);
        assert!(Key::ShiftLeft.is_shift());
        assert!(Key::ShiftRight.is_shift());
        assert!(Key::Shift.is_shift());
        assert_eq!(Key::from_xkb_keysym(0xffe3), Key::Modifier); // Control_L
        assert_eq!(Key::from_xkb_keysym(0xffe5), Key::Modifier); // Caps_Lock
        assert_eq!(Key::from_xkb_keysym(0xffbe), Key::Other); // F1
        assert_eq!(Key::from_xkb_keysym(xkb::KP_1), Key::KeypadDigit(1));
        assert_eq!(Key::from_xkb_keysym(xkb::KP_9), Key::KeypadDigit(9));
    }

    #[test]
    fn 选词数字与可打印字符判定准确() {
        assert_eq!(Key::Char('1').selection_digit(), Some(0));
        assert_eq!(Key::Char('9').selection_digit(), Some(8));
        assert_eq!(Key::Char('0').selection_digit(), None);
        assert_eq!(Key::KeypadDigit(1).selection_digit(), Some(0));
        assert_eq!(Key::KeypadDigit(9).selection_digit(), Some(8));
        assert_eq!(Key::KeypadDigit(0).selection_digit(), None);

        assert!(Key::Char('a').is_printable());
        assert!(Key::SPACE.is_printable());
        assert!(!Key::Backspace.is_printable());
        assert!(!Key::Shift.is_printable());
        assert!(Key::Shift.is_modifier());
        assert!(Key::Modifier.is_modifier());
        assert!(!Key::Enter.is_modifier());
    }
}
