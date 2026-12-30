//! 统一多标签全屏 TUI 管理中心：在同一终端会话中无缝切换「配置 / 词库 / 皮肤 / 方案 / 数据」5 个管理页。

use crate::tui::Session;
use crate::{Result, config_cmd, dict_cmd, scheme_cmd, skin_cmd, user_cmd};

/// 顶栏标签名称（与 [`HubTab`] 下标一一对应）
pub const TAB_LABELS: &[&str] = &["配置", "词库", "皮肤", "方案", "数据"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubTab {
    Config = 0,
    Dict = 1,
    Skin = 2,
    Scheme = 3,
    User = 4,
}

impl HubTab {
    pub fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Config,
            1 => Self::Dict,
            2 => Self::Skin,
            3 => Self::Scheme,
            _ => Self::User,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// 跨页面切换结果：`Some(tab)` 表示切换到目标标签页，`None` 表示退出管理面板
pub type TabOutcome = Option<usize>;

/// 打开统一多标签管理中心，默认落到 `initial` 所在标签页；按 `Tab` / `1-5` 零闪烁无缝切页。
pub fn run(
    initial: HubTab,
    config_target: config_cmd::Target,
    dict_offline: bool,
    dict_mirror: Option<&str>,
) -> Result<()> {
    let mut session = Session::enter()?;
    let mut current = initial;
    let mut config_nav = config_cmd::navigation();
    let mut cursors = [0usize; 5];

    let temp = config_target == config_cmd::Target::Runtime;

    loop {
        let next = match current {
            HubTab::Config => {
                config_cmd::run_in_session(&mut session, &mut config_nav, config_target)?
            }
            HubTab::Dict => {
                dict_cmd::run_in_session(&mut session, &mut cursors[1], dict_offline, dict_mirror)?
            }
            HubTab::Skin => skin_cmd::run_in_session(&mut session, &mut cursors[2], temp)?,
            HubTab::Scheme => scheme_cmd::run_in_session(&mut session, &mut cursors[3], temp)?,
            HubTab::User => user_cmd::run_in_session(&mut session, &mut cursors[4])?,
        };
        match next {
            Some(idx) => current = HubTab::from_index(idx),
            None => break,
        }
    }
    Ok(())
}
