//! 配置文件、词库、短语、词包等路径解析与热监听路径列表。

use std::path::{Path, PathBuf};

use super::{Config, SchemeConfig};
use crate::custom_scheme;

/// 默认配置文件路径（找不到就用内置默认值）
pub fn config_path() -> PathBuf {
    if let Some(path) = std::env::var_os("PLIERS_CONFIG") {
        return PathBuf::from(path);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    base.join("pliers").join("config.toml")
}

/// 默认自定义短语文件路径（`~/.config/pliers/snippets.toml`，紧挨 `config.toml`）
pub fn default_snippets_path() -> PathBuf {
    config_path()
        .parent()
        .map(|dir| dir.join("snippets.toml"))
        .unwrap_or_else(|| PathBuf::from("snippets.toml"))
}

/// 默认外部辅助码表路径（`~/.config/pliers/aux.txt`，紧挨 `config.toml`）
pub fn default_aux_path() -> PathBuf {
    config_path()
        .parent()
        .map(|dir| dir.join("aux.txt"))
        .unwrap_or_else(|| PathBuf::from("aux.txt"))
}

/// 默认词库路径（拼音）。跟 `wubi.db` / `english.db` 一个命名法：
/// 一个库一个文件，文件名就是它的种类
pub fn default_dict_path() -> PathBuf {
    data_dir().join("pinyin.db")
}

/// 默认的**码表库**路径（五笔/郑码/仓颉）。它跟拼音词库**分开一个文件**：
/// 码跟拼音不是一回事，各建各的、各换各的 —— 重导拼音词库不会再抹掉五笔
pub fn default_wubi_path() -> PathBuf {
    data_dir().join("wubi.db")
}

/// 默认的**用户数据**路径。跟词库放在同一个目录，但是**两个文件** ——
/// 词库是派生物（重新下载/重建会整个换掉），用户数据是你自己的
pub fn default_user_path() -> PathBuf {
    data_dir().join("user.db")
}

/// 默认的**英文词表**库路径。它也是个独立文件：可以单独更新（`pliers fetch english`），
/// 换词库、重装输入法都不影响它
pub fn default_english_path() -> PathBuf {
    data_dir().join("english.db")
}

/// 默认的**分类词包目录**（`~/.local/share/pliers/packs/`，下分 `pinyin/` 与 `english/`）
pub fn default_packs_dir() -> PathBuf {
    data_dir().join("packs")
}

fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local").join("share"))
        .join("pliers")
}

/// 这几个环境变量里第一个有值的（给"新名字 + 老名字"用）
fn env_path(names: &[&str]) -> Option<PathBuf> {
    names.iter().find_map(std::env::var_os).map(PathBuf::from)
}

/// 改过名的库过渡：拼音词库以前叫 `dict.db`，现在跟 `wubi.db` / `english.db` 对齐叫
/// `pinyin.db`。**只在新名字那份还没有的时候**把老的改名过来 —— 派生文件，改名不丢东西，
/// 连 `-wal` / 下载到一半的 `.part` / sha256 小抄一起搬（小抄搬过去，`pliers update`
/// 才不会觉得"这份没小抄"又白下 27 MB）。只做一次，之后自然不再触发。
///
/// 改不动（只读文件系统之类）就继续用老名字那份 —— 能用最重要
fn adopt_legacy_name(path: PathBuf) -> PathBuf {
    if path.exists() || path.file_name() != Some(std::ffi::OsStr::new("pinyin.db")) {
        return path;
    }
    let legacy = path.with_file_name("dict.db");
    if !legacy.exists() {
        return path;
    }
    let moved = std::fs::rename(&legacy, &path).is_ok();
    for suffix in ["-wal", "-shm", ".part", ".asset-sha256"] {
        let from = PathBuf::from(format!("{}{suffix}", legacy.display()));
        if from.exists() {
            let _ = std::fs::rename(&from, PathBuf::from(format!("{}{suffix}", path.display())));
        }
    }
    if moved { path } else { legacy }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 把路径里的 `~` 展开（TOML 里写 `~/.local/...` 比写死 /home/xxx 舒服）
pub fn expand(path: &str) -> PathBuf {
    expand_with_home(path, &home())
}

/// [`expand`] 的本体：家目录显式传进来，测试就不用去改全局的 `HOME`
///（`cargo test` 是多线程跑的，改环境变量会跟别的测试打架）
pub(super) fn expand_with_home(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    }
}

impl Config {
    /// 拼音词库文件路径（展开过 `~`）。
    /// `PLIERS_PINYIN` 环境变量优先级最高 —— 临时换个库看看效果时很方便
    ///（以前叫 `PLIERS_DICT`，还认）
    pub fn dict_path(&self) -> PathBuf {
        let path = match env_path(&["PLIERS_PINYIN", "PLIERS_DICT"]) {
            Some(path) => path,
            None => expand(&self.dict.path),
        };
        adopt_legacy_name(path)
    }

    /// 码表库文件路径（`PLIERS_WUBI` 优先，跟词库一个规矩）
    pub fn wubi_path(&self) -> PathBuf {
        match std::env::var_os("PLIERS_WUBI") {
            Some(path) => PathBuf::from(path),
            None => expand(&self.dict.wubi_path),
        }
    }

    /// 自定义短语文件路径（优先 `[engine] snippets`，留空则默认 `~/.config/pliers/snippets.toml`）
    pub fn snippets_path(&self) -> PathBuf {
        let trimmed = self.engine.snippets.trim();
        if trimmed.is_empty() {
            default_snippets_path()
        } else {
            expand(trimmed)
        }
    }

    /// 辅助码表文件路径（优先 `[engine] aux_table`，留空则默认 `~/.config/pliers/aux.txt`）
    pub fn aux_path(&self) -> PathBuf {
        let trimmed = self.engine.aux_table.trim();
        if trimmed.is_empty() {
            default_aux_path()
        } else {
            expand(trimmed)
        }
    }

    /// 需要热监听的所有路径：`config.toml`、`snippets.toml`、启用的 `aux.txt`、词库与分类词包目录/文件、
    /// 自定义皮肤文件与自定义方案文件（刻意不含 `user.db`，避免每次选词触发重载）。
    pub fn watched_paths(&self) -> Vec<PathBuf> {
        let mut paths = vec![
            config_path(),
            self.snippets_path(),
            self.active_dict_path(),
            self.english_path(),
            self.packs_dir()
                .join(crate::packs::PackKind::Pinyin.as_str()),
            self.packs_dir()
                .join(crate::packs::PackKind::English.as_str()),
        ];
        if self.engine.aux_code {
            paths.push(self.aux_path());
        }
        paths.extend(self.active_pinyin_packs());
        paths.extend(self.active_english_packs());
        if let Ok(resolved) = self.resolve_skin()
            && let Some(skin_path) = resolved.source_path
        {
            paths.push(skin_path);
        }
        if let SchemeConfig::Custom { name } = &self.scheme
            && !name.trim().is_empty()
        {
            let scheme_path = custom_scheme::scheme_file_path(name);
            if let Ok((file, path)) = custom_scheme::load(name) {
                if let Some(dict_path) = file.resolve_dict_path(&path)
                    && !custom_scheme::is_sqlite_path(&dict_path)
                {
                    paths.push(dict_path);
                }
                paths.push(path);
            } else {
                paths.push(scheme_path);
            }
        }
        paths
    }

    /// **现在这套方案**该开哪个库：码表方案开码表库，自定义方案按其 `dict` 决定，拼音那几套开拼音词库
    pub fn active_dict_path(&self) -> PathBuf {
        match &self.scheme {
            SchemeConfig::Wubi { dict: Some(d), .. } if !d.trim().is_empty() => expand(d),
            SchemeConfig::Wubi { .. } => self.wubi_path(),
            SchemeConfig::Custom { name } => {
                if let Ok((file, path)) = custom_scheme::load(name) {
                    if let Some(dict) = file.resolve_dict_path(&path) {
                        return dict;
                    }
                    if file.kind == "table" || file.kind == "wubi" {
                        return self.wubi_path();
                    }
                }
                self.dict_path()
            }
            _ => self.dict_path(),
        }
    }

    /// 用户数据文件路径（展开过 `~`）。`PLIERS_USER_DB` 优先级最高，跟词库一个规矩
    pub fn user_path(&self) -> PathBuf {
        match std::env::var_os("PLIERS_USER_DB") {
            Some(path) => PathBuf::from(path),
            None => expand(&self.dict.user_path),
        }
    }

    /// 分类词包根目录（展开过 `~`）。`PLIERS_PACKS_DIR` 优先级最高
    pub fn packs_dir(&self) -> PathBuf {
        match std::env::var_os("PLIERS_PACKS_DIR") {
            Some(path) => PathBuf::from(path),
            None => expand(&self.dict.packs_dir),
        }
    }

    /// 当前启用的中文分类词包路径列表
    pub fn active_pinyin_packs(&self) -> Vec<PathBuf> {
        crate::packs::active_pack_paths(
            &self.packs_dir(),
            crate::packs::PackKind::Pinyin,
            &self.dict.packs,
        )
    }

    /// 当前启用的英文分类词包路径列表
    pub fn active_english_packs(&self) -> Vec<PathBuf> {
        crate::packs::active_pack_paths(
            &self.packs_dir(),
            crate::packs::PackKind::English,
            &self.english.packs,
        )
    }

    /// 英文词表文件路径（`PLIERS_ENGLISH` 优先，跟词库/用户数据一个规矩）
    pub fn english_path(&self) -> PathBuf {
        match std::env::var_os("PLIERS_ENGLISH") {
            Some(path) => PathBuf::from(path),
            None => expand(&self.english.path),
        }
    }
}
