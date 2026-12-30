//! 托盘右键菜单构建：极简平铺设计（零二级子菜单、零滚动条），
//! 仅保留高频即时操作；完整与连续配置交给全屏交互 TUI 面板（`pliers config` / `pliers dict`）。

use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};

use super::launch::open_panel;
use super::{CHINESE, ENGLISH, PliersTray, Snapshot, fire, save};

/// 顶部快捷中英文切换项
pub(super) fn mode_toggle_item(s: &Snapshot) -> MenuItem<PliersTray> {
    let (label, enabled) = match s.mode {
        CHINESE => ("切换为英文模式", true),
        ENGLISH => ("切换为中文模式", true),
        _ => ("切换中英文", false),
    };
    StandardItem {
        label: label.into(),
        enabled,
        activate: Box::new(|tray: &mut PliersTray, _| {
            tray.toggle_mode();
        }),
        ..Default::default()
    }
    .into()
}

/// 精简高频即时开关：只保留打字中途真正会临时拨动一次的 3 项，保持菜单干净克制
pub(super) fn quick_switches(s: &Snapshot) -> Vec<MenuItem<PliersTray>> {
    vec![
        CheckmarkItem {
            label: "中文标点".into(),
            checked: s.punctuation,
            activate: Box::new(|tray: &mut PliersTray, _| {
                let next = !tray.snapshot.punctuation;
                tray.snapshot.punctuation = next;
                save(tray, format!("engine.chinese_punctuation {next}"));
            }),
            ..Default::default()
        }
        .into(),
        CheckmarkItem {
            label: "繁体输出".into(),
            checked: s.traditional,
            activate: Box::new(|tray: &mut PliersTray, _| {
                let next = !tray.snapshot.traditional;
                tray.snapshot.traditional = next;
                save(tray, format!("engine.traditional {next}"));
            }),
            ..Default::default()
        }
        .into(),
        CheckmarkItem {
            label: "隐私模式（暂停学习）".into(),
            checked: !s.learn,
            activate: Box::new(|tray: &mut PliersTray, _| {
                let next = !tray.snapshot.learn;
                tray.snapshot.learn = next;
                save(tray, format!("engine.learn {next}"));
            }),
            ..Default::default()
        }
        .into(),
    ]
}

/// 底部操作区：拉起独立全屏配置/词库面板（可连续修改多项配置不关闭），以及重载配置
pub(super) fn panel_and_footer_items() -> Vec<MenuItem<PliersTray>> {
    vec![
        StandardItem {
            label: "打开配置面板…".into(),
            activate: Box::new(|tray: &mut PliersTray, _| {
                open_panel(tray.socket.clone(), "pliers 配置", "config");
            }),
            ..Default::default()
        }
        .into(),
        StandardItem {
            label: "管理词库…".into(),
            activate: Box::new(|tray: &mut PliersTray, _| {
                open_panel(tray.socket.clone(), "pliers 词库", "dict");
            }),
            ..Default::default()
        }
        .into(),
        StandardItem {
            label: "重新加载配置".into(),
            activate: Box::new(|tray: &mut PliersTray, _| {
                fire(tray.socket.clone(), "reload");
            }),
            ..Default::default()
        }
        .into(),
    ]
}
