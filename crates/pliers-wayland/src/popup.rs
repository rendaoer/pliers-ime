//! 候选框的 surface：把一块 `input_popup` role 的 wl_surface 和它的 shm 缓冲区包起来。
//!
//! 关键点：surface 被 `get_input_popup_surface` 指定成 `input_popup` role 之后，
//! **位置就完全由合成器决定了**（niri 会摆在光标下方，放不下就翻到上方），客户端没法
//! 自己挪；能控制的只有"画多大、画什么"。大小 = 你 attach 的 buffer 大小，
//! 而 `attach(None, 0, 0)` 就是隐藏。
//!
//! "画什么" 在 `pliers-popup` crate 里，这里只管怎么贴上去，外加两件事：
//!
//! * **缓冲区轮换**：内容每敲一个字就变，不能一边被合成器显示一边改写，
//!   所以只在收到 `wl_buffer.release`（合成器用完了）之后才重用那块内存
//! * **整数与分数缩放**：优先使用 Wayland `wp_fractional_scale_v1` + `wp_viewporter`
//!   按 1.25x / 1.5x / 1.75x 等实际屏幕缩放 1:1 渲染物理像素；合成器不支持时自动回退
//!   `wl_surface.preferred_buffer_scale`（v6）或 `wl_output.scale` 整数倍缩放。

use std::error::Error;
use std::fs::File;
use std::os::fd::AsFd;

use pliers_engine::Preedit;
use pliers_popup::Painter;
use wayland_client::protocol::{wl_buffer, wl_compositor, wl_shm, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1 as frac_manager, wp_fractional_scale_v1 as frac_scale,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_v2 as im, zwp_input_popup_surface_v2 as popup,
};

use crate::state::State;

/// 最多留几块缓冲区。合成器正常都会及时 release，用不到这么多；
/// 留几块是为了"宽度没变、只是字变了"的时候能原地重画
const MAX_SLOTS: usize = 6;

/// 一块 shm 缓冲区：自己的一块内存 + 尺寸 + "合成器还在用吗"
struct Slot {
    buffer: wl_buffer::WlBuffer,
    file: File,
    width: i32,
    height: i32,
    /// true = 已经 attach 出去了，还没收到 release
    busy: bool,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

struct PendingFrame {
    image: pliers_popup::Image,
    scale: f32,
    use_viewport: bool,
}

pub struct PopupSurface {
    surface: wl_surface::WlSurface,
    /// 留着别 drop：drop 掉候选框就没了
    _popup: popup::ZwpInputPopupSurfaceV2,
    /// 可选 viewporter，用于配合 fractional_scale 设置精确逻辑目标尺寸
    viewport: Option<wp_viewport::WpViewport>,
    /// 留着别 drop：drop 后合成器停止发送分数缩放事件
    _fractional: Option<frac_scale::WpFractionalScaleV1>,
    /// 建新缓冲区的时候要用（存着就不用一路传参）
    shm: wl_shm::WlShm,
    qh: QueueHandle<State>,
    /// 从最久未用到最近使用，淘汰时跳过合成器仍在使用的缓冲区。
    slots: Vec<Slot>,
    /// 合成器未归还任何槽位时，合并尚未显示的帧。
    pending: Option<PendingFrame>,
    /// 上一次告诉合成器的整数 buffer_scale
    scale: i32,
    /// 当前是否对 viewport 设置过非默认 destination
    viewport_active: bool,
    /// `wl_surface::preferred_buffer_scale`（v6 逐屏幕整数缩放）
    preferred_scale: Option<i32>,
    /// `wp_fractional_scale_v1::preferred_scale`（单位 1/120，如 180 = 1.5x）
    fractional_scale_120: Option<u32>,
}

impl PopupSurface {
    pub fn new(
        compositor: &wl_compositor::WlCompositor,
        shm: &wl_shm::WlShm,
        im_obj: &im::ZwpInputMethodV2,
        viewporter: Option<&wp_viewporter::WpViewporter>,
        fractional_manager: Option<&frac_manager::WpFractionalScaleManagerV1>,
        qh: &QueueHandle<State>,
    ) -> Result<Self, Box<dyn Error>> {
        let surface = compositor.create_surface(qh, ());
        // 这一步把 surface 定成 input_popup role（一个 surface 只能定一次 role）
        let popup_obj = im_obj.get_input_popup_surface(&surface, qh, ());
        let viewport = viewporter.map(|vp| vp.get_viewport(&surface, qh, ()));
        let fractional = fractional_manager
            .filter(|_| viewport.is_some())
            .map(|fm| fm.get_fractional_scale(&surface, qh, ()));
        Ok(Self {
            surface,
            _popup: popup_obj,
            viewport,
            _fractional: fractional,
            shm: shm.clone(),
            qh: qh.clone(),
            slots: Vec::with_capacity(MAX_SLOTS),
            pending: None,
            scale: 1,
            viewport_active: false,
            preferred_scale: None,
            fractional_scale_120: None,
        })
    }

    pub fn surface_id(&self) -> wayland_client::backend::ObjectId {
        self.surface.id()
    }

    pub fn set_preferred_scale(&mut self, factor: i32) -> bool {
        if factor > 0 {
            let clamped = Some(factor.clamp(1, 4));
            if self.preferred_scale != clamped {
                self.preferred_scale = clamped;
                return true;
            }
        }
        false
    }

    pub fn set_fractional_scale(&mut self, scale_120: u32) -> bool {
        if scale_120 > 0 {
            let clamped = Some(scale_120.clamp(120, 480));
            if self.fractional_scale_120 != clamped {
                self.fractional_scale_120 = clamped;
                return true;
            }
        }
        false
    }

    /// 决定本帧渲染缩放比例及是否走 `wp_viewport` 分数缩放路径
    fn resolve_scale(&self, fallback: i32, scale_override: Option<i32>) -> (f32, bool) {
        if let Some(ov) = scale_override {
            return (ov.clamp(1, 4) as f32, false);
        }
        if let Some(s120) = self.fractional_scale_120
            && self.viewport.is_some()
        {
            if s120.is_multiple_of(120) {
                return ((s120 / 120).clamp(1, 4) as f32, false);
            }
            return (s120 as f32 / 120.0, true);
        }
        let int_scale = self.preferred_scale.unwrap_or(fallback).clamp(1, 4);
        (int_scale as f32, false)
    }

    /// 贴一帧候选框：按实际缩放（支持分数缩放）画好像素，挑一块能用的缓冲区写进去
    pub fn show(
        &mut self,
        painter: &Painter,
        preedit: &Preedit,
        fallback_scale: i32,
        scale_override: Option<i32>,
    ) {
        let (scale, use_viewport) = self.resolve_scale(fallback_scale, scale_override);
        self.show_image(painter.render_scaled(preedit, scale), scale, use_viewport);
    }

    /// 贴一个中英文模式提示（「中」/「英」）
    pub fn show_notice(
        &mut self,
        painter: &Painter,
        label: &str,
        fallback_scale: i32,
        scale_override: Option<i32>,
    ) {
        let (scale, use_viewport) = self.resolve_scale(fallback_scale, scale_override);
        self.show_image(
            painter.render_notice_scaled(label, scale),
            scale,
            use_viewport,
        );
    }

    /// 贴一帧画好的像素
    fn show_image(&mut self, image: pliers_popup::Image, scale: f32, use_viewport: bool) {
        if image.width <= 0 || image.height <= 0 {
            return; // 没东西可画（正常路径下这会儿该是 hide）
        }

        if self.slots.len() == MAX_SLOTS && self.slots.iter().all(|s| s.busy) {
            self.pending = Some(PendingFrame {
                image,
                scale,
                use_viewport,
            });
            return;
        }
        if let Err(e) = self.prepare_slot(image.width, image.height) {
            eprintln!("pliers: 建候选框缓冲区失败：{e}");
            return;
        }
        let slot = self.slots.last_mut().expect("刚准备好的候选框缓冲区");
        if let Err(e) = pliers_popup::write(&slot.file, 0, &image) {
            eprintln!("pliers: 写候选框像素失败：{e}");
            return;
        }
        slot.busy = true;

        if use_viewport && let Some(vp) = &self.viewport {
            // 分数缩放路径：buffer_scale 固定为 1，用 viewport 指定逻辑目标尺寸，
            // 合成器按物理 buffer 像素 1:1 映射输出，避免 2x→1.5x 二次降采样发糊
            if self.scale != 1 {
                self.surface.set_buffer_scale(1);
                self.scale = 1;
            }
            vp.set_destination(image.logical_width, image.logical_height);
            self.viewport_active = true;
        } else {
            if self.viewport_active
                && let Some(vp) = &self.viewport
            {
                vp.set_destination(-1, -1);
                self.viewport_active = false;
            }
            let int_scale = scale.round().clamp(1.0, 4.0) as i32;
            if int_scale != self.scale {
                self.surface.set_buffer_scale(int_scale);
                self.scale = int_scale;
            }
        }

        self.surface.attach(Some(&slot.buffer), 0, 0);
        // damage 使用 surface 逻辑坐标（整数与分数缩放均直接对应 logical_width / logical_height）
        self.surface
            .damage(0, 0, image.logical_width, image.logical_height);
        self.surface.commit();
    }

    /// attach 一个空 buffer 就是"隐藏"；同时复位 `wp_viewport` destination 符合协议规范
    pub fn hide(&mut self) {
        self.pending = None;
        if self.viewport_active
            && let Some(vp) = &self.viewport
        {
            vp.set_destination(-1, -1);
            self.viewport_active = false;
        }
        self.surface.attach(None, 0, 0);
        self.surface.commit();
    }

    /// 合成器说这块缓冲区用完了，可以重画了
    pub fn release(&mut self, buffer: &wl_buffer::WlBuffer) {
        if let Some(slot) = self.slots.iter_mut().find(|s| s.buffer.id() == buffer.id()) {
            slot.busy = false;
            if let Some(frame) = self.pending.take() {
                self.show_image(frame.image, frame.scale, frame.use_viewport);
            }
        }
    }

    /// 把要使用的槽移到末尾。宽度来回变化时也能复用之前的尺寸。
    fn prepare_slot(&mut self, width: i32, height: i32) -> Result<(), Box<dyn Error>> {
        if let Some(index) = self
            .slots
            .iter()
            .position(|slot| !slot.busy && slot.width == width && slot.height == height)
        {
            self.slots[index..].rotate_left(1);
            return Ok(());
        }
        if self.slots.len() == MAX_SLOTS {
            let index = self
                .slots
                .iter()
                .position(|s| !s.busy)
                .ok_or("没有空闲缓冲区")?;
            self.slots.remove(index);
        }
        let size = (width * height * 4) as usize;
        let file = pliers_popup::shm_file(size)?;
        let pool = self
            .shm
            .create_pool(file.as_fd(), size as i32, &self.qh, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            width * 4,
            wl_shm::Format::Argb8888,
            &self.qh,
            (),
        );
        // wl_buffer 持有底层存储的引用，创建后即可销毁协议中的 pool 对象。
        pool.destroy();
        self.slots.push(Slot {
            buffer,
            file,
            width,
            height,
            busy: false,
        });
        Ok(())
    }
}

impl Dispatch<popup::ZwpInputPopupSurfaceV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &popup::ZwpInputPopupSurfaceV2,
        event: popup::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // 合成器告诉我们光标在候选框坐标系里的位置：只是个提示（位置还是它定），
        // 变化时打一行日志，方便确认这条链路是活的
        if let popup::Event::TextInputRectangle {
            x,
            y,
            width,
            height,
        } = event
            && state.caret != (x, y, width, height)
        {
            state.caret = (x, y, width, height);
            if state.debug {
                eprintln!("pliers: 光标矩形 {width}x{height} @ ({x},{y})（相对候选框左上角）");
            }
        }
    }
}
