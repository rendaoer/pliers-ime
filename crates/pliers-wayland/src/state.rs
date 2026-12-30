//! Wayland 运行时状态机：持有合成器对象、键盘/弹窗状态、引擎动作翻译与 Wayland `Dispatch` 实现。

use std::error::Error;

use wayland_client::QueueHandle;
use wayland_client::protocol::{wl_compositor, wl_output, wl_seat, wl_shm};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1 as frac_manager;
use wayland_protocols::wp::viewporter::client::wp_viewporter;
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2 as grab, zwp_input_method_manager_v2 as im_manager,
    zwp_input_method_v2 as im,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1 as vk_manager, zwp_virtual_keyboard_v1 as vk,
};

use crate::control::Control;
use crate::keyboard::Keyboard;
use crate::popup::PopupSurface;
use crate::repeat::Repeat;
use crate::tray::TrayHandle;
use crate::{
    NOTICE_DURATION, WATCH_INTERVAL, is_english_purpose, is_password_purpose, is_sensitive_content,
    theme, watch,
};
use pliers_engine::skin::SystemColorScheme;
use pliers_engine::{Action, Config, Engine, KeyInput, Mode, Preedit};
use pliers_popup::Painter;

/// 同一输入框会反复发送 done。手动选择在当前英文优先会话内始终有效。
#[derive(Default)]
pub(crate) enum FieldMode {
    #[default]
    Normal,
    TemporaryEnglish,
    Manual,
}

impl FieldMode {
    fn update(&mut self, english_field: bool, current: Mode) -> Option<Mode> {
        if !english_field {
            return matches!(std::mem::take(self), Self::TemporaryEnglish).then_some(Mode::Chinese);
        }
        if matches!(self, Self::Normal) && current == Mode::Chinese {
            *self = Self::TemporaryEnglish;
            return Some(Mode::English);
        }
        None
    }
}

#[derive(Default)]
pub(crate) struct State {
    // 合成器那边的对象
    pub(crate) im: Option<im::ZwpInputMethodV2>,
    pub(crate) grab: Option<grab::ZwpInputMethodKeyboardGrabV2>,
    pub(crate) vk: Option<vk::ZwpVirtualKeyboardV1>,
    /// 键盘布局 + 当前修饰键状态（把 keycode 翻成 keysym）
    pub(crate) keyboard: Option<Keyboard>,
    /// 键盘布局已经转给虚拟键盘了吗
    pub(crate) vk_ready: bool,

    // 注册表里捡到的全局对象，启动时用一次就被 take 走
    pub(crate) seat: Option<wl_seat::WlSeat>,
    pub(crate) im_manager: Option<im_manager::ZwpInputMethodManagerV2>,
    pub(crate) vk_manager: Option<vk_manager::ZwpVirtualKeyboardManagerV1>,
    pub(crate) compositor: Option<wl_compositor::WlCompositor>,
    pub(crate) shm: Option<wl_shm::WlShm>,
    /// 可选 `wp_viewporter` + `wp_fractional_scale_manager_v1`（用于 1.25x/1.5x 分数缩放点对点清晰渲染）
    pub(crate) viewporter: Option<wp_viewporter::WpViewporter>,
    pub(crate) fractional_scale_manager: Option<frac_manager::WpFractionalScaleManagerV1>,
    /// 所有输出（一个显示器一个），只为读它们的缩放
    pub(crate) outputs: Vec<wl_output::WlOutput>,
    /// 每个输出的缩放，下标跟 `outputs` 对齐
    pub(crate) output_scales: Vec<i32>,
    /// PLIERS_SCALE 强制指定的缩放（没有就用输出的）
    pub(crate) scale_override: Option<i32>,

    // 协议状态
    /// 现在有输入框在用吗（没有的话按键只能原样转发）
    pub(crate) active: bool,
    /// `content_type` 双缓冲状态（协议规定在 `done` 时原子生效）
    pub(crate) pending_content_hint: u32,
    pub(crate) pending_content_purpose: u32,
    pub(crate) active_content_hint: u32,
    pub(crate) active_content_purpose: u32,
    pub(crate) field_mode: FieldMode,
    pub(crate) awaiting_content: bool,
    /// 收到过几次 `done`；`commit` 的 serial 必须等于这个数
    pub(crate) serial: u32,
    /// 最近一次按键的合成器时间戳，转发按键时要带上
    pub(crate) time: u32,
    /// Ctrl/Alt/Super 按着吗：引擎靠它区分"打字"和"快捷键"
    pub(crate) shortcut_mods: bool,
    /// 具体是 Ctrl 按着吗（认 Ctrl+空格切中英文用）
    pub(crate) ctrl_held: bool,
    /// 屏幕上现在挂的是不是那个模式提示（下一个键一来就收掉，或者到点自己收掉）
    pub(crate) notice: bool,
    /// 模式提示该在什么时候自己消失（`None` = 现在没在提示）
    pub(crate) notice_until: Option<std::time::Instant>,
    /// Shift / Caps Lock 按着吗（只用于调试日志，大小写已经在 keysym 里了）
    pub(crate) shift_held: bool,
    pub(crate) caps_lock: bool,
    /// 上一次同步给虚拟键盘的修饰键掩码（depressed, latched, locked, group）
    pub(crate) last_mods: (u32, u32, u32, u32),
    /// 键盘自动重复：合成器只给速率和延迟（`repeat_info`），重复得我们自己做 ——
    /// 不做的表现就是"按住退格只删一个字母"。见 [`repeat`]
    pub(crate) repeat: Repeat,

    // 候选框
    pub(crate) popup: Option<PopupSurface>,
    /// 画候选框的东西（字体在里面）。Option 只是为了 State::default() 不用去找字体
    pub(crate) painter: Option<Painter>,
    /// 合成器告知的光标矩形（相对候选框），只是提示
    pub(crate) caret: (i32, i32, i32, i32),

    /// 引擎（按键状态机 + 输入方案 + 词库）。
    /// Option 只是为了 State::default() 能编译 —— 引擎要开词库、找字体，没法 Default；
    /// run() 一定会把它塞进来
    pub(crate) engine: Option<Engine>,
    /// 现在生效的配置。`pliers set` 改它、`pliers reload` 从磁盘重新读它，
    /// 然后按它重建引擎
    pub(crate) config: Config,
    /// 命令行遥控用的监听 socket（建不起来就是 None）
    pub(crate) control: Option<Control>,
    /// 配置文件及相关自定义皮肤/方案文件的快照：任一变更就自动重读
    pub(crate) config_stamp: Vec<(std::path::PathBuf, Option<(std::time::SystemTime, u64)>)>,
    /// 基于 `notify`（inotify）的事件驱动文件监听器（初始化失败时回退到定时轮询）
    pub(crate) file_watcher: Option<watch::FileWatcher>,
    /// 当前检测到的系统配色偏好（浅色 / 深色）
    pub(crate) system_theme: SystemColorScheme,
    /// XDG Portal 系统主题变更监听器
    pub(crate) theme_watcher: Option<theme::Watcher>,
    /// 事件驱动托盘推送句柄（模式/配置/主题变化时瞬时推送，0 空闲轮询）
    pub(crate) tray: Option<TrayHandle>,
    pub(crate) debug: bool,
    pub(crate) quit: bool,
}

impl State {
    /// 引擎（run() 之前不该有人调用）
    pub(crate) fn engine(&mut self) -> &mut Engine {
        self.engine.as_mut().expect("引擎还没放进来")
    }

    // ---- 把引擎的决定翻译成协议请求 ----------------------------------------

    pub(crate) fn is_password_field(&self) -> bool {
        is_password_purpose(self.active_content_purpose)
    }

    pub(crate) fn is_sensitive_field(&self) -> bool {
        is_sensitive_content(self.active_content_hint, self.active_content_purpose)
    }

    pub(crate) fn is_english_purpose_field(&self) -> bool {
        self.active
            && self.config.engine.auto_english_purpose
            && !self.is_password_field()
            && is_english_purpose(self.active_content_purpose)
    }

    pub(crate) fn manual_mode_selected(&mut self) {
        if self.is_english_purpose_field() {
            self.field_mode = FieldMode::Manual;
        }
    }

    pub(crate) fn update_field_mode(&mut self) {
        let current = self.engine().mode();
        let english_field = self.is_english_purpose_field();
        if let Some(mode) = self.field_mode.update(english_field, current)
            && mode != current
        {
            self.engine().set_mode(mode);
            self.sync_popup(&Preedit::default());
            self.notify_tray();
        }
    }

    /// 尚未收到首个 done，或敏感类型正在切换时，也不记录输入细节。
    pub(crate) fn log_input(&self) -> bool {
        self.debug
            && self.active
            && !self.awaiting_content
            && !self.is_sensitive_field()
            && !is_sensitive_content(self.pending_content_hint, self.pending_content_purpose)
    }

    /// 推送最新状态给托盘线程（事件驱动，空闲 0 唤醒、变化 0ms 瞬时同步）
    pub(crate) fn notify_tray(&mut self) {
        if self.tray.is_none() {
            return;
        }
        let reply = format!("OK\t{}", self.status_fields());
        if let Some(tray) = &self.tray {
            tray.push_status(&reply);
        }
    }

    pub(crate) fn handle_key(&mut self, keycode: u32, keysym: u32, pressed: bool) {
        // 先把修饰键状态读出来，再借引擎（不然同时可变+不可变借用同一个 self）。
        // 密码/PIN 框里强制视为非活动输入，所有按键原样透传，绝不组词也不记录
        let input = KeyInput::from_xkb(
            keycode,
            keysym,
            pressed,
            self.shortcut_mods,
            self.ctrl_held,
            self.active && !self.is_password_field(),
        );
        let mode_before = self.engine().mode();
        let action = self.engine().on_key(input);
        if self.log_input() {
            match &action {
                Action::UpdatePreedit(preedit) if preedit.candidates.is_empty() => {
                    eprintln!("pliers:   → 预编辑清空，候选框收起");
                }
                Action::UpdatePreedit(preedit) => eprintln!(
                    "pliers:   → 预编辑 {:?}，候选 {} 个（选中第 {} 个）",
                    preedit.text,
                    preedit.candidates.len(),
                    preedit.selected + 1
                ),
                Action::Commit(text) => eprintln!("pliers:   → 提交文本 {text:?}"),
                Action::CommitAndContinue(text, rest) => {
                    eprintln!("pliers:   → 分段上屏 {text:?}，剩下 {:?} 接着选", rest.text)
                }
                Action::CommitAndForward(text) => {
                    eprintln!("pliers:   → 提交文本 {text:?}，再把这个键原样交给应用")
                }
                Action::Notice(text) => eprintln!("pliers:   → 提示 {text:?}"),
                Action::Forward => {}
                Action::Swallow => eprintln!("pliers:   → 吃掉这个抬起"),
            }
        }
        // 要弹的话留到最后：模式提示优先，其次是这条
        let mut notice: Option<String> = None;
        match action {
            Action::UpdatePreedit(preedit) => self.set_preedit(&preedit),
            Action::Commit(text) => self.commit_text(&text),
            // 弹一句话，预编辑不动（引擎那边已经把候选列表改好了）
            Action::Notice(text) => notice = Some(text),
            // 分段上屏：「提交这段 + 剩下的预编辑」放进**同一批**发出去
            Action::CommitAndContinue(text, rest) => self.commit_and_continue(&text, &rest),
            // 顺序要紧：先把文字提交给应用，再把这个键转过去，
            // 应用才会把符号插在文字后面（不然就是 ",你好"）
            Action::CommitAndForward(text) => {
                self.commit_text(&text);
                self.forward(keycode, pressed);
            }
            Action::Forward => self.forward(keycode, pressed),
            // 被吃掉的键什么都不用做（连它的抬起也吃掉）
            Action::Swallow => {}
        }

        // 中英文切换：把应用里挂着的预编辑清掉，再弹一下「中」/「英」；
        // 别的按键一来就把提示收掉（候选框得跟引擎的当前状态一致）
        let mode_now = self.engine().mode();
        if mode_now != mode_before {
            // 用户在临时英文框内手动切了模式，尊重手动选择不再自动覆盖恢复
            self.manual_mode_selected();
            self.set_preedit(&Preedit::default());
            self.show_notice(mode_now.label());
            self.notify_tray();
        } else if let Some(text) = notice {
            self.show_notice(&text);
        } else if pressed && self.notice {
            // 按键一来就把提示收掉 —— 但不能看"下一个事件"：
            // 触发提示那个键自己的抬起紧跟其后，会把刚弹出来的提示直接收掉
            //（表现就是"按了 Del 之后候选框没了"，切中英文的「中」/「英」也一闪而过）。
            // 没人接着按键的场合交给 expire_notice() 到点收（NOTICE_DURATION）
            self.hide_notice();
        }
    }

    /// 在光标处弹一个小方块说句话（切模式的「中」/「英」、删词的「删掉了…」都走它）
    pub(crate) fn show_notice(&mut self, text: &str) {
        self.notice = false;
        self.notice_until = None;
        if !self.engine().indicator() {
            return;
        }
        let scale = self.scale();
        let scale_override = self.scale_override;
        let State {
            popup: Some(popup),
            painter: Some(painter),
            ..
        } = self
        else {
            return;
        };
        popup.show_notice(painter, text, scale, scale_override);
        self.notice = true;
        self.notice_until = Some(std::time::Instant::now() + NOTICE_DURATION);
    }

    pub(crate) fn hide_notice(&mut self) {
        if self.log_input() && self.notice {
            eprintln!("pliers:   → 提示按下一次键就收掉");
        }
        self.notice = false;
        self.notice_until = None;
        if let Some(popup) = &mut self.popup {
            popup.hide();
        }
    }

    /// 提示到点了没（到点就该收掉，不用等下一个按键）
    pub(crate) fn notice_expired(&self) -> bool {
        self.notice
            && self
                .notice_until
                .is_some_and(|until| std::time::Instant::now() >= until)
    }

    /// 提示到点就收掉，并把候选框贴回**引擎的当前状态**。
    ///
    /// 不是简单收掉：删词提示消失之后，候选列表该接着显示
    ///（引擎里那些候选还在，预编辑也还在），跟着一起没就说不通了
    pub(crate) fn expire_notice(&mut self) {
        if !self.notice_expired() {
            return;
        }
        if self.log_input() {
            eprintln!("pliers:   → 提示到点，自己收掉");
        }
        let preedit = self.engine().preedit();
        self.sync_popup(&preedit);
    }

    /// 这一轮 `poll(2)` 最多睡多久：
    /// * 当 `notify` 文件监控就绪且没有提示/长按定时器时，返回 `None`（无限休眠，0 空闲唤醒）；
    /// * 若 `notify` 不可用，则回退到 `WATCH_INTERVAL` 定时检查；
    /// * 有模式提示或长按重复时，精确在到期前醒来。
    pub(crate) fn poll_timeout(&self) -> Option<std::time::Duration> {
        let now = std::time::Instant::now();
        let mut timeout = if self.file_watcher.is_some() {
            None
        } else {
            Some(WATCH_INTERVAL)
        };
        let mut clamp = |d: std::time::Duration| {
            timeout = Some(match timeout {
                Some(cur) => cur.min(d),
                None => d,
            });
        };
        if let Some(until) = self.notice_until {
            clamp(until.saturating_duration_since(now));
        }
        if let Some(next) = self.repeat.timeout(now) {
            clamp(next);
        }
        timeout
    }

    /// 到点了：按住的键当成"又按了一次"，走同一条路（引擎吃掉的还是吃掉、
    /// 该转发给应用的还是转发）—— 所以按住退格能连删、终端里按住退格也能连删
    pub(crate) fn repeat_due(&mut self) {
        let Some((keycode, keysym)) = self.repeat.due(std::time::Instant::now()) else {
            return;
        };
        if self.log_input() {
            eprintln!("pliers:   → 长按重复 keycode={keycode} keysym=0x{keysym:04x}");
        }
        self.handle_key(keycode, keysym, true);
    }

    /// 把预编辑串发给应用（应用把它显示在输入框里），并同步候选框
    pub(crate) fn set_preedit(&mut self, preedit: &Preedit) {
        if let Some(im) = &self.im {
            // 将引擎真实的编码编辑光标字节位置传给应用，编码内移动光标时输入框同步渲染
            let cursor = preedit.cursor_byte.min(preedit.text.len()) as i32;
            im.set_preedit_string(preedit.text.clone(), cursor, cursor);
            // 协议是双缓冲的：set_preedit_string / commit_string 只是改"待生效"状态，
            // commit(serial) 才让合成器把它变成当前状态
            im.commit(self.serial);
        }
        self.sync_popup(preedit);
    }

    /// 结束组词：清掉预编辑，把最终文本提交给应用
    pub(crate) fn commit_text(&mut self, text: &str) {
        if let Some(im) = &self.im {
            im.set_preedit_string(String::new(), 0, 0);
            if !text.is_empty() {
                im.commit_string(text.to_string());
            }
            im.commit(self.serial);
        }
        self.sync_popup(&Preedit::default());
    }

    /// 分段上屏：一批里同时给"上屏的文字"和"剩下的预编辑"。
    ///
    /// 为什么要一批：应用是按 `done` 一次应用一批状态的（GTK 的顺序是
    /// 先 commit 再 preedit），一次给全它就"落字 + 接着显示剩下的"。
    /// 分两批发的话，有的应用会把第二批的预编辑吃掉 —— 表现就是
    /// 「前面的 nihc 变成你好，后面的 an 输入框里没提示」
    fn commit_and_continue(&mut self, text: &str, rest: &Preedit) {
        if let Some(im) = &self.im {
            let cursor = rest.cursor_byte.min(rest.text.len()) as i32;
            im.set_preedit_string(rest.text.clone(), cursor, cursor);
            im.commit_string(text.to_string());
            im.commit(self.serial);
        }
        self.sync_popup(rest);
    }

    /// 候选框跟着组词状态走：有候选就贴一帧，没有就收起来
    pub(crate) fn sync_popup(&mut self, preedit: &Preedit) {
        // 候选框贴的是真状态，那个「中」/「英」提示就不算数了 ——
        // 不然下一个按键会把正在显示的候选一起收掉
        self.notice = false;
        self.notice_until = None;
        let scale = self.scale();
        let scale_override = self.scale_override;
        // 分开借 State 里的两个字段：一个要改，一个只读
        let State {
            popup: Some(popup),
            painter: Some(painter),
            ..
        } = self
        else {
            return;
        };
        if preedit.candidates.is_empty() {
            popup.hide();
        } else {
            popup.show(painter, preedit, scale, scale_override);
        }
    }

    /// 候选框按几倍像素密度画。
    ///
    /// 取所有输出里最大的缩放：1.5x 的屏幕合成器会报 2（它只能说整数）。
    /// 用最大的那个，混着 1x / 2x 显示器时在 1x 上顶多浪费点内存（多画的像素会被缩回去），
    /// 但绝不会糊
    fn scale(&self) -> i32 {
        self.scale_override
            .unwrap_or_else(|| self.output_scales.iter().copied().max().unwrap_or(1))
            .clamp(1, 4)
    }

    /// 建候选框：一个 input_popup role 的 surface + 一堆 shm 缓冲区（按合成器能力挂上分数缩放协议）
    pub(crate) fn create_popup(
        &self,
        im_obj: &im::ZwpInputMethodV2,
        qh: &QueueHandle<Self>,
    ) -> Result<PopupSurface, Box<dyn Error>> {
        let compositor = self.compositor.as_ref().ok_or("合成器没有 wl_compositor")?;
        let shm = self.shm.as_ref().ok_or("合成器没有 wl_shm")?;
        PopupSurface::new(
            compositor,
            shm,
            im_obj,
            self.viewporter.as_ref(),
            self.fractional_scale_manager.as_ref(),
            qh,
        )
    }

    /// 把按键原样交给应用（通过虚拟键盘）
    pub(crate) fn forward(&self, keycode: u32, pressed: bool) {
        if self.log_input() {
            eprintln!(
                "pliers:   → 转发 keycode={keycode} {}（shift={} caps={} ctrl/alt/super={}）",
                if pressed { "按下" } else { "抬起" },
                self.shift_held,
                self.caps_lock,
                self.shortcut_mods
            );
        }
        if !self.vk_ready {
            return; // 还没拿到键盘布局，转发出去的应用会收到错的字符
        }
        if let Some(vk) = &self.vk {
            vk.key(self.time, keycode, u32::from(pressed));
        }
    }

    // ---- 修饰键状态 --------------------------------------------------------

    /// 把修饰键掩码同步给虚拟键盘（应用靠它决定 Ctrl+C 之类算不算快捷键）。
    /// 没变化就不发，免得每按一个键都灌一遍
    pub(crate) fn sync_mods_to_vk(&mut self, mods: (u32, u32, u32, u32)) {
        if mods == self.last_mods {
            return;
        }
        self.last_mods = mods;
        if self.log_input() {
            eprintln!(
                "pliers:   → 虚拟键盘 modifiers(depressed={:#x}, latched={:#x}, locked={:#x}, group={})",
                mods.0, mods.1, mods.2, mods.3
            );
        }
        if self.vk_ready
            && let Some(vk) = &self.vk
        {
            vk.modifiers(mods.0, mods.1, mods.2, mods.3);
        }
    }

    /// 按当前 xkb 状态刷新"修饰键标志"，并同步给虚拟键盘
    pub(crate) fn refresh_mods(&mut self) {
        let Some(keyboard) = &self.keyboard else {
            return;
        };
        let shortcut = keyboard.shortcut_mods();
        let ctrl = keyboard.ctrl_held();
        let (shift, caps) = keyboard.shift_and_caps();
        let masks = keyboard.masks();
        // 上面借用了 self.keyboard，到这里结束，后面才能改 self
        self.shortcut_mods = shortcut;
        self.ctrl_held = ctrl;
        self.shift_held = shift;
        self.caps_lock = caps;
        self.sync_mods_to_vk(masks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 手动选择保持到离开英文优先输入框() {
        let mut state = State {
            active: true,
            active_content_purpose: 6,
            ..State::default()
        };
        assert_eq!(
            state.field_mode.update(true, Mode::Chinese),
            Some(Mode::English)
        );
        state.manual_mode_selected();
        assert_eq!(state.field_mode.update(true, Mode::Chinese), None);
        assert_eq!(state.field_mode.update(false, Mode::Chinese), None);
        assert_eq!(
            state.field_mode.update(true, Mode::Chinese),
            Some(Mode::English)
        );
        assert_eq!(
            state.field_mode.update(false, Mode::English),
            Some(Mode::Chinese)
        );
        assert_eq!(state.field_mode.update(true, Mode::English), None);
        assert_eq!(state.field_mode.update(false, Mode::English), None);
    }

    #[test]
    fn 敏感输入框与焦点切换期间禁止输入日志() {
        let mut state = State {
            debug: true,
            active: true,
            ..State::default()
        };
        assert!(state.log_input());
        state.awaiting_content = true;
        assert!(!state.log_input());
        state.awaiting_content = false;
        state.pending_content_purpose = 8;
        assert!(!state.log_input());
        state.pending_content_purpose = 0;
        state.active_content_purpose = 9;
        assert!(!state.log_input());
        state.active_content_purpose = 0;
        state.active_content_hint = 0x80;
        assert!(!state.log_input());
        state.active_content_hint = 0;
        state.active = false;
        assert!(!state.log_input());
    }
}
