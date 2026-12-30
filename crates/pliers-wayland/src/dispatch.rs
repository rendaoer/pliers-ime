//! Wayland 对象事件派发（`wl_registry`、`zwp_input_method_v2`、`keyboard_grab`、`wl_output`、`wl_buffer`）。

use std::os::fd::AsFd;

use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_registry, wl_seat, wl_shm, wl_shm_pool,
    wl_surface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1 as frac_manager, wp_fractional_scale_v1 as frac_scale,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2 as grab, zwp_input_method_manager_v2 as im_manager,
    zwp_input_method_v2 as im,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1 as vk_manager, zwp_virtual_keyboard_v1 as vk,
};
use xkbcommon::xkb;

use crate::KEYMAP_FORMAT_XKB_V1;
use crate::keyboard::Keyboard;
use crate::state::State;
use pliers_engine::{Key, Mode, Preedit};

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        // 只 bind 我们真正要用的全局对象，别的一概不管
        match interface.as_str() {
            "wl_seat" => state.seat = Some(registry.bind(name, version.min(8), qh, ())),
            "zwp_input_method_manager_v2" => {
                state.im_manager = Some(registry.bind(name, 1, qh, ()))
            }
            "zwp_virtual_keyboard_manager_v1" => {
                state.vk_manager = Some(registry.bind(name, 1, qh, ()))
            }
            "wl_compositor" => state.compositor = Some(registry.bind(name, version.min(6), qh, ())),
            "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
            "wp_viewporter" => state.viewporter = Some(registry.bind(name, 1, qh, ())),
            "wp_fractional_scale_manager_v1" => {
                state.fractional_scale_manager = Some(registry.bind(name, 1, qh, ()))
            }
            "wl_output" => {
                // 缩放要 v2 才有（v4 还多了显示器名字，顺手 bind 上）
                state
                    .outputs
                    .push(registry.bind(name, version.min(4), qh, ()));
                state.output_scales.push(1); // 等它的 scale 事件到了再改
            }
            _ => {}
        }
    }
}

impl Dispatch<im::ZwpInputMethodV2, ()> for State {
    fn event(
        state: &mut Self,
        im_obj: &im::ZwpInputMethodV2,
        event: im::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            // 输入框获得焦点：抓键盘，之后按键先到我们这儿
            im::Event::Activate => {
                state.active = true;
                state.pending_content_hint = 0;
                state.pending_content_purpose = 0;
                if state.grab.is_none() {
                    // 抓取对象一直留着：deactivate 之后抓取并不会自己消失，
                    // 每次 activate 都重新抓一遍会攒出好几个抓取，按键可能被重复处理
                    state.grab = Some(im_obj.grab_keyboard(qh, ()));
                }
                // 候选框也等有输入框时再建：建 surface 是"一次性"的（role 只能定一次）
                if state.popup.is_none() {
                    match state.create_popup(im_obj, qh) {
                        Ok(p) => state.popup = Some(p),
                        Err(e) => eprintln!("pliers: 创建候选框失败：{e}"),
                    }
                }
            }

            // 焦点离开输入框：按住没放的键不会再有抬起事件，账本一起清掉
            im::Event::Deactivate => {
                state.active = false;
                state.pending_content_hint = 0;
                state.pending_content_purpose = 0;
                state.active_content_hint = 0;
                state.active_content_purpose = 0;
                // 按住没放的键不会再有抬起事件了，重复也跟着停
                state.repeat.clear();
                // 这里**上屏不了**，只能丢掉正在打的拼音。原因是合成器的时序：
                // 它先发 deactivate 给我们，紧接着就把这次 text-input 会话收掉了
                //（niri/smithay: keyboard.rs 里 deactivate_input_method() 之后
                // 立刻 text_input_leave()，活动 text-input 被清空）。
                // 等我们反应过来再 commit_string，合成器那边已经没有收件人了 ——
                // 要么丢掉，要么落到**下一个**输入框里，后者更糟，所以不试。
                // 想要打了一半的拼音不白打，就在换窗口前按空格/回车把它收掉
                if let Some(text) = state.engine().take_raw()
                    && state.debug
                {
                    eprintln!(
                        "pliers: 焦点离开输入框，正在组的 {text:?} 只能丢掉（协议来不及上屏）"
                    );
                }
                state.engine().set_sensitive(false);
                state.engine().reset();
                // 若此前因 URL / Email / Terminal 等输入框自动临时切英文，离开焦点时恢复原模式
                if let Some(saved) = state.auto_english_saved_mode.take()
                    && state.engine().mode() != saved
                {
                    state.engine().set_mode(saved);
                    state.notify_tray();
                }
                state.sync_popup(&Preedit::default());
            }

            // 输入框内容类型（双缓冲，在 done 时生效）：用于识别密码框、PIN 框与无痕/敏感窗口
            im::Event::ContentType { hint, purpose } => {
                state.pending_content_hint = u32::from(hint);
                state.pending_content_purpose = u32::from(purpose);
            }

            // done：合成器那边状态更新完了（比如 activate + content_type 后紧跟一个 done），
            // 这里的 serial 就是 commit 要用的编号，同时原子应用待生效的 content_type
            im::Event::Done => {
                state.serial += 1;
                state.active_content_hint = state.pending_content_hint;
                state.active_content_purpose = state.pending_content_purpose;
                let sensitive = state.is_sensitive_field();
                let password = state.is_password_field();
                state.engine().set_sensitive(sensitive);
                if password && !state.engine().text().is_empty() {
                    state.engine().reset();
                    state.sync_popup(&Preedit::default());
                }
                // URL / Email / Number / Terminal 等标准输入框：按配置自动临时切英文，切回普通框自动恢复
                if state.is_english_purpose_field() {
                    if state.auto_english_saved_mode.is_none()
                        && state.engine().mode() == Mode::Chinese
                    {
                        state.auto_english_saved_mode = Some(Mode::Chinese);
                        state.engine().set_mode(Mode::English);
                        state.sync_popup(&Preedit::default());
                        state.notify_tray();
                        if state.debug {
                            eprintln!(
                                "pliers: 检测到英文优先输入框（purpose={}），临时切换为英文模式",
                                state.active_content_purpose
                            );
                        }
                    }
                } else if let Some(saved) = state.auto_english_saved_mode.take()
                    && state.engine().mode() != saved
                {
                    state.engine().set_mode(saved);
                    state.notify_tray();
                }
                if state.debug && sensitive {
                    eprintln!(
                        "pliers: 检测到敏感输入框（hint={:#x} purpose={} password={}），已暂停学习",
                        state.active_content_hint, state.active_content_purpose, password
                    );
                }
            }

            // 合成器把输入法协议收回去了（比如被别的输入法顶掉），退出就行
            im::Event::Unavailable => {
                // 注意：同一个 seat 上只要出现第二个 zwp_input_method_v2，合成器就会给
                // 旧的那个发 unavailable（smithay: InputMethodHandle::add_instance）
                eprintln!("pliers: 有另一个输入法接管了这个 seat，协议被收回，退出");
                state.quit = true;
            }

            _ => {}
        }
    }
}

/// 这个键值不值得重复。修饰键（Shift/Ctrl/Alt/Super/Caps）不重复，
/// 输入法自己的切换键（Ctrl+空格）也不重复 —— 它是"切一下"，不是"按着不放"
pub(crate) fn repeatable(state: &State, keysym: u32) -> bool {
    let key = Key::from_xkb_keysym(keysym);
    if key.is_modifier() {
        return false;
    }
    if key == Key::SPACE
        && state.ctrl_held
        && state
            .config
            .engine
            .toggle_keys
            .iter()
            .any(|toggle| toggle == "ctrl+space")
    {
        return false;
    }
    true
}

impl Dispatch<grab::ZwpInputMethodKeyboardGrabV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &grab::ZwpInputMethodKeyboardGrabV2,
        event: grab::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            // 合成器把当前键盘布局发过来：一是给我们翻译 keysym 用，
            // 二是原样转给虚拟键盘 —— 应用收到的按键要跟真实键盘布局一致
            grab::Event::Keymap { format, fd, size } => {
                if !matches!(format, WEnum::Value(wl_keyboard::KeymapFormat::XkbV1)) {
                    return;
                }
                // new_from_fd 会吃掉 fd，所以先复制一份留给虚拟键盘
                let copy = fd.as_fd().try_clone_to_owned().ok();
                let ctx = xkb::Context::new(0);
                match Keyboard::new(&ctx, fd, size as usize) {
                    Some(keyboard) => state.keyboard = Some(keyboard),
                    None => eprintln!("pliers: 解析 XKB 键盘布局失败"),
                }
                if let (Some(vk_obj), Some(copy)) = (&state.vk, copy) {
                    vk_obj.keymap(KEYMAP_FORMAT_XKB_V1, copy.as_fd(), size);
                    state.vk_ready = true;
                }
            }

            // 按键：翻译成 keysym，刷新修饰键状态，然后交给引擎
            grab::Event::Key {
                time,
                key,
                state: key_state,
                ..
            } => {
                state.time = time;
                let pressed = matches!(key_state, WEnum::Value(wl_keyboard::KeyState::Pressed));
                let keysym = match &mut state.keyboard {
                    Some(keyboard) => keyboard.update_key(key, pressed),
                    None => return,
                };
                state.refresh_mods();
                if state.debug {
                    let preedit = state.engine().text().to_string();
                    eprintln!(
                        "pliers: 收到 keycode={key} keysym=0x{keysym:04x} {}（shift={} caps={} ctrl/alt/super={} 预编辑={preedit:?}）",
                        if pressed { "按下" } else { "抬起" },
                        state.shift_held,
                        state.caps_lock,
                        state.shortcut_mods,
                    );
                }
                state.handle_key(key, keysym, pressed);
                // 自动重复：放在 handle_key 之后计时，避免冷启动索引/首帧渲染耗时计入长按延迟导致幽灵连击。
                // 修饰键和输入法自己的切换键不重复 —— 按住 Shift 不放会在松手时被当成"轻按 Shift"切模式，
                // 按住 Ctrl+空格不放会来回切中英文
                let repeatable = repeatable(state, keysym);
                state
                    .repeat
                    .key(key, keysym, pressed, repeatable, std::time::Instant::now());
            }

            // 合成器报的修饰键状态。我们自己的判断不靠它（见 xkb 模块），
            // 但既然送来了就顺手同步给虚拟键盘
            grab::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if state.debug {
                    eprintln!(
                        "pliers: 收到 modifiers 事件 depressed={mods_depressed:#x} latched={mods_latched:#x} locked={mods_locked:#x} group={group}"
                    );
                }
                state.sync_mods_to_vk((mods_depressed, mods_latched, mods_locked, group));
            }

            // 合成器报"按住多久开始重复、每秒重复几次"。它自己**不会**替我们重复
            //（协议跟 wl_keyboard 一个规矩），所以这个值是我们唯一的依据
            grab::Event::RepeatInfo { rate, delay } => {
                if state.debug {
                    eprintln!("pliers: 合成器报的重复速率 rate={rate}/s delay={delay}ms");
                }
                state.repeat.set_info(rate, delay);
            }

            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // 只关心缩放：候选框按它决定画几倍像素
        if let wl_output::Event::Scale { factor } = event
            && let Some(index) = state.outputs.iter().position(|it| it.id() == output.id())
        {
            state.output_scales[index] = factor;
            if state.debug {
                eprintln!("pliers: 输出缩放 {factor}x（候选框按这个倍数画）");
            }
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for State {
    fn event(
        state: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // 合成器把这块缓冲区还回来了：现在改写它的内容才安全
        if let wl_buffer::Event::Release = event
            && let Some(popup) = &mut state.popup
        {
            popup.release(buffer);
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn event(
        state: &mut Self,
        surface: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_surface::Event::PreferredBufferScale { factor } = event
            && let Some(popup) = &mut state.popup
            && popup.surface_id() == surface.id()
        {
            popup.set_preferred_scale(factor);
            if state.debug {
                eprintln!("pliers: 候选框表面首选整数缩放 {factor}x");
            }
        }
    }
}

impl Dispatch<frac_scale::WpFractionalScaleV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &frac_scale::WpFractionalScaleV1,
        event: frac_scale::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let frac_scale::Event::PreferredScale { scale } = event
            && let Some(popup) = &mut state.popup
        {
            popup.set_fractional_scale(scale);
            if state.debug {
                eprintln!(
                    "pliers: 候选框分数缩放 {:.3}x ({scale}/120)",
                    scale as f32 / 120.0
                );
            }
        }
    }
}

// 下面这些对象只有请求、没有我们在意的事件，实现一个空的 Dispatch 就能 bind / 创建
macro_rules! ignore {
    ($($iface:ty),* $(,)?) => {$(
        impl Dispatch<$iface, ()> for State {
            fn event(_: &mut Self, _: &$iface, _: <$iface as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}

ignore!(
    wl_seat::WlSeat,
    im_manager::ZwpInputMethodManagerV2,
    vk_manager::ZwpVirtualKeyboardManagerV1,
    vk::ZwpVirtualKeyboardV1,
    wl_compositor::WlCompositor,
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
    wp_viewporter::WpViewporter,
    wp_viewport::WpViewport,
    frac_manager::WpFractionalScaleManagerV1,
);
