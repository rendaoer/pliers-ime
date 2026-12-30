//! 输入法引擎：只做"这个按键该干什么"的决定，完全不碰 Wayland。
//!
//! 引擎自己不管拼音怎么切、候选怎么排 —— 那些在 `scheme`（输入方案）和
//! `dict`（SQLite 词库）里。引擎只负责**按键的状态机**：
//!
//! ```text
//! 按键 ──► KeyInput ──► Engine ──► Action ──► 协议层照做
//!                        │
//!                        ├── scheme：这串键对应哪些码（全拼切音节 / 双拼解码 / 五笔码）
//!                        ├── dict  ：这些码对应哪些词、谁排前面（词频 + 用户习惯）
//!                        └── english：不像拼音的那串字母，拿去补全英文单词（hel → hello）
//! ```
//!
//! 拆开的好处：换输入方案（全拼↔双拼↔五笔）改配置文件就行；加词、调权重改数据库就行；
//! 都不需要动这个文件。

pub mod aux;
pub mod calc;
pub mod config;
pub mod custom_scheme;
pub mod dict;
mod engine;
pub mod english;
pub mod fetch;
pub mod key;
mod lm;
pub mod packs;
mod pinyin;
mod scheme;
mod sentence;
pub mod skin;
pub mod snippets;
pub mod symbols;
mod types;
pub mod zhconv;

pub use config::{Config, EXAMPLE as EXAMPLE_CONFIG, SchemeConfig};
pub use dict::Dict;
pub use engine::{CandidateExplanation, Engine};
pub use english::Words;
pub use key::{Key, KeyInput};
pub use pinyin::SYLLABLES;
pub use scheme::{CodeTable, DoublePinyin, FullPinyin, FuzzyRules, Layout, Scheme, TableOptions};
pub use sentence::SentenceScore;
pub use skin::{PopupLayout, ResolvedSkin, SkinColors, SystemColorScheme};
pub use types::{
    Action, Candidate, GlyphFilter, LeftRightMode, Mode, PageKeys, Preedit, Settings, ToggleKeys,
};
