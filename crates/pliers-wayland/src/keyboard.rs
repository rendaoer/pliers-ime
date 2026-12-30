//! keycode → keysym 的翻译，以及修饰键状态的维护。
//!
//! 两个关键点（都是踩过坑的）：
//!
//! 1. **按下/锁存修饰键状态由按键事件本地维护。** smithay 只在"修饰键状态刚变"的那一次按键上才给输入法发
//!    `Modifiers` 事件（`mods_changed.then_some(...)`），拿它当唯一来源非常脆：一旦收不到，
//!    Ctrl 就变成普通字母、被组词吃掉。普通客户端本来也是自己按 keycode 喂 xkb 状态的。
//! 2. **仅对 `mods_locked`（Caps Lock）与 `group`（键盘布局）做受控同步。** 当合成器通过
//!    `Modifiers` 报出启动前/失焦期间变更的锁定态时，保留本地 `depressed`/`latched` 掩码不变，
//!    仅同步 `locked` 与 `group`，兼顾快捷键可靠性与 Caps Lock 准确性。

use std::os::fd::OwnedFd;

use xkbcommon::xkb;

/// 一个键盘布局 + 当前状态
pub struct Keyboard {
    state: xkb::State,
}

impl Keyboard {
    /// 用合成器发来的键盘布局建一个状态机。
    /// `fd` 是 `Keymap` 事件的 fd —— `new_from_fd` 会吃掉它（调用方要留副本就先 dup）。
    pub fn new(ctx: &xkb::Context, fd: OwnedFd, size: usize) -> Option<Self> {
        // SAFETY: fd 是合成器刚发来的，size 是它声明的文件长度
        let keymap = unsafe {
            xkb::Keymap::new_from_fd(
                ctx,
                fd,
                size,
                xkb::KEYMAP_FORMAT_TEXT_V1,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
        }
        .ok()
        .flatten()?;
        Some(Self {
            state: xkb::State::new(&keymap),
        })
    }

    /// 喂一个按键（Wayland 的 keycode，也就是 evdev 编号），返回它对应的 keysym
    pub fn update_key(&mut self, keycode: u32, pressed: bool) -> u32 {
        // XKB 的 keycode 比 evdev 大 8
        let kc = xkb::Keycode::new(keycode + 8);
        let dir = if pressed {
            xkb::KeyDirection::Down
        } else {
            xkb::KeyDirection::Up
        };
        self.state.update_key(kc, dir);
        self.state.key_get_one_sym(kc).raw()
    }

    /// Ctrl / Alt / Super 按着吗（这几个一按，字母键就是快捷键）
    pub fn shortcut_mods(&self) -> bool {
        let mods = xkb::STATE_MODS_EFFECTIVE;
        self.state.mod_name_is_active(xkb::MOD_NAME_CTRL, mods)
            || self.state.mod_name_is_active(xkb::MOD_NAME_ALT, mods)
            || self.state.mod_name_is_active(xkb::MOD_NAME_LOGO, mods)
    }

    /// 只有 Ctrl 按着吗（用来认 Ctrl+空格；Alt+空格得留给应用）
    pub fn ctrl_held(&self) -> bool {
        self.state
            .mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE)
    }

    /// Shift / Caps Lock 按着吗（只用来打日志：大小写其实已经体现在 keysym 里了）
    pub fn shift_and_caps(&self) -> (bool, bool) {
        let mods = xkb::STATE_MODS_EFFECTIVE;
        (
            self.state.mod_name_is_active(xkb::MOD_NAME_SHIFT, mods),
            // MOD_NAME_CAPS 就是 xkb 里的 "Lock"，也就是 Caps Lock
            self.state.mod_name_is_active(xkb::MOD_NAME_CAPS, mods),
        )
    }

    /// 将合成器上报的锁定修饰键（如启动前或失焦期间已亮起的 Caps Lock）与键盘布局组
    /// 同步到本地 `xkb::State`，同时保留本地按键事件维护的 `depressed` / `latched` 不变：
    /// 既规避 smithay 偶发漏发 `Modifiers` 导致 Ctrl 失灵，又修复 Caps Lock / 布局不同步。
    pub fn sync_locked_and_group(&mut self, mods_locked: u32, group: u32) {
        let depressed = self.state.serialize_mods(xkb::STATE_MODS_DEPRESSED);
        let latched = self.state.serialize_mods(xkb::STATE_MODS_LATCHED);
        let cur_locked = self.state.serialize_mods(xkb::STATE_MODS_LOCKED);
        let dep_layout = self.state.serialize_layout(xkb::STATE_LAYOUT_DEPRESSED);
        let latch_layout = self.state.serialize_layout(xkb::STATE_LAYOUT_LATCHED);
        let cur_group = self.state.serialize_layout(xkb::STATE_LAYOUT_LOCKED);
        if cur_locked == mods_locked && cur_group == group {
            return;
        }
        self.state.update_mask(
            depressed,
            latched,
            mods_locked,
            dep_layout,
            latch_layout,
            group,
        );
    }

    /// 当前的修饰键掩码（depressed, latched, locked, group）。
    /// 应用要靠虚拟键盘的 `modifiers` 请求才知道 Shift/Ctrl 按着没有 ——
    /// smithay 的 `zwp_virtual_keyboard_v1.key()` 只发 `wl_keyboard.key`，不更新修饰键状态。
    pub fn masks(&self) -> (u32, u32, u32, u32) {
        (
            self.state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            self.state.serialize_mods(xkb::STATE_MODS_LATCHED),
            self.state.serialize_mods(xkb::STATE_MODS_LOCKED),
            self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 同步锁定修饰键可修复启动前已亮起的_caps_lock_且保留本地_ctrl() {
        let ctx = xkb::Context::new(0);
        let Some(keymap) =
            xkb::Keymap::new_from_names(&ctx, "", "", "us", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
        else {
            return; // 极简沙箱无 xkb 规则文件时跳过
        };
        let mut kb = Keyboard {
            state: xkb::State::new(&keymap),
        };
        let caps_idx = keymap.mod_get_index(xkb::MOD_NAME_CAPS);
        let caps_mask = 1u32 << caps_idx;

        // 模拟启动前 Caps Lock 已亮起，合成器下发 Modifiers(locked = caps_mask)
        kb.sync_locked_and_group(caps_mask, 0);
        assert!(kb.shift_and_caps().1, "同步后应识别 Caps Lock 已锁定");
        // evdev keycode 30 = 'a'；Caps Lock 锁定下应翻译为大写 'A' (0x0041)
        assert_eq!(kb.update_key(30, true), b'A' as u32);
        kb.update_key(30, false);

        // 本地按住 Left Ctrl (evdev 29) 期间合成器上报 Caps Lock 关闭，不应擦掉本地 Ctrl 状态
        kb.update_key(29, true);
        assert!(kb.ctrl_held());
        kb.sync_locked_and_group(0, 0);
        assert!(!kb.shift_and_caps().1);
        assert!(kb.ctrl_held(), "同步 locked 不应清除本地按住的 Ctrl");
    }
}
