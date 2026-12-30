//! 控制 socket 遥控命令处理（`status` / `mode` / `toggle` / `reload` / `set` / `save`）与配置热重载。

use std::error::Error;

use crate::control::{self, Control};
use crate::state::State;
use crate::watch_stamp;
use pliers_engine::{Config, Engine, Mode, Preedit};
use pliers_popup::Painter;

impl State {
    // ---- 命令行遥控（`pliers status` / `mode` / `toggle` / `reload` / `set ...`）----

    /// 命令 socket 上来的请求：收一条办一条。
    /// 一轮尽量把排队的都办完（accept 到 WouldBlock 为止）
    pub(crate) fn serve_control(&mut self) {
        while let Some(mut stream) = self.control.as_ref().and_then(Control::accept) {
            let answer = match control::read_request(&stream) {
                // 连上就关：`Control::bind` 在查"这个 socket 上还有没有活实例"。
                // 不用回话，更不该把它当成一条空命令（回过去只会撞上 Broken pipe）
                Ok(control::Request::Closed) => continue,
                Ok(control::Request::Line(request)) if request.is_empty() => {
                    "ERR 空命令（试试 status / reload）".to_string()
                }
                Ok(control::Request::Line(request)) => self.run_command(&request),
                Err(e) => format!("ERR 读请求失败：{e}"),
            };
            if self.debug {
                eprintln!("pliers: 命令回话：{answer}");
            }
            match control::reply(&mut stream, &answer) {
                // 客户端先走了（timeout 掐掉、管道关了）：这句回复本来也没人收，
                // 安静收工。以前这里会把 Broken pipe 当成错误刷屏
                Ok(true) => {}
                Ok(false) if self.debug => eprintln!("pliers: 命令没送出去：客户端已经走了"),
                Ok(false) => {}
                Err(e) => eprintln!("pliers: 回命令失败：{e}"),
            }
        }
    }

    /// 执行一条命令，返回给命令行看的一行（`OK ...` / `ERR ...`）
    fn run_command(&mut self, request: &str) -> String {
        let mut parts = request.splitn(3, ' ');
        let (command, rest) = (parts.next().unwrap_or(""), parts.next());
        // 托盘点击用 `toggle quiet`：图标本身就是反馈，不用再在光标处弹「中/英」
        let quiet = command == "toggle" && rest == Some("quiet");
        match command {
            // 状态是一堆 tab 分隔的 `名=值`：怎么排版（换行、对齐）是命令行的事，
            // 这样 `socat` 之类自己接上来也能一眼看懂
            "status" => format!("OK\t{}", self.status_fields()),

            // 状态栏/脚本用：只回一行"现在是中还是英"，别把整份 status 拼出来。
            // `mode chinese` / `mode english` 可以直接定模式（托盘右键菜单走这条）。
            "mode" => {
                let quiet = parts.next() == Some("quiet");
                match rest {
                    None => format!("OK\tmode={}", self.engine().mode().label()),
                    Some("chinese" | "中" | "中文") => self.switch_mode(Mode::Chinese, quiet),
                    Some("english" | "英" | "英文") => self.switch_mode(Mode::English, quiet),
                    Some(other) => {
                        format!("ERR mode 只认 chinese / english（给的是 {other:?}）")
                    }
                }
            }

            // 从状态栏/脚本切一下中英文：跟 Ctrl+空格 一个规矩 ——
            // 打了一半的拼音先上屏，再切；`quiet` 时不弹提示
            "toggle" => {
                let mode = self.engine().mode().toggle();
                self.switch_mode(mode, quiet)
            }

            // 重新读配置文件：读坏了、写得不对，都保持原样继续跑（正在打字的人不该被打断）
            "reload" => match Config::load() {
                Ok(config) => match self.apply_config(config) {
                    Ok(()) => format!("OK\t{}", self.status_fields()),
                    Err(e) => format!("ERR 配置有问题，保持原样：{e}"),
                },
                Err(e) => format!("ERR 读配置失败，保持原样：{e}"),
            },

            // 改一项并**写回配置文件**（托盘右键菜单走这条：菜单里改的应该留下来）。
            // 先备份旧文件；新配置起不来（比如切五笔但没有 wubi.db）就恢复，
            // 别让下次启动直接挂掉。
            "save" => {
                let Some(key) = rest else {
                    return "ERR 用法：save <项> <值>".to_string();
                };
                let value = match parts.next() {
                    Some(v) => v,
                    None if is_clearable_key(key) => "",
                    None => return "ERR 用法：save <项> <值>".to_string(),
                };
                let path = pliers_engine::config::config_path();
                // 配置文件只读（Nix/Hjem 生成的 symlink，或 444）：写不回去，
                // 就只改内存、不落盘（托盘改的设置重启后回到配置文件里的值）
                if pliers_engine::config::config_is_read_only(&path) {
                    return self.set_in_memory(key, value);
                }
                let before = std::fs::read_to_string(&path).ok();
                if let Err(e) = pliers_engine::config::write_setting(&path, key, value) {
                    return format!("ERR {e}");
                }
                // 纯界面项（候选框皮肤/布局/字体）不影响引擎，别为它重开词库
                let applied = match Config::load() {
                    Ok(config) if key.starts_with("popup.") => {
                        match config.resolve_skin_for(self.system_theme) {
                            Ok(skin) => {
                                self.config.popup = config.popup;
                                if let Some(painter) = self.painter.as_mut() {
                                    painter.apply_skin(skin);
                                    let checker = painter.glyph_checker();
                                    self.engine().set_glyph_filter(checker);
                                }
                                Ok(())
                            }
                            Err(e) => Err(e.into()),
                        }
                    }
                    Ok(config) => self.apply_config(config),
                    Err(e) => Err(e),
                };
                match applied {
                    Ok(()) => {
                        // 文件是我们刚写的：把 mtime 记下来，别再让自动重读白跑一遍
                        self.config_stamp = watch_stamp(&self.config);
                        self.notify_tray();
                        format!("OK\tchanged={key} = {value}")
                    }
                    Err(e) => {
                        match &before {
                            Some(text) => {
                                let _ = std::fs::write(&path, text);
                            }
                            None => {
                                let _ = std::fs::remove_file(&path);
                            }
                        }
                        format!("ERR {e}（已经恢复原来的配置）")
                    }
                }
            }

            // 改一项：先改内存里的配置，重建失败就整个回滚
            "set" => {
                let Some(key) = rest else {
                    return "ERR 用法：pliers config set <项> <值> --temp（pliers config --help 看能改哪些）"
                        .to_string();
                };
                let value = match parts.next() {
                    Some(v) => v,
                    None if is_clearable_key(key) => "",
                    None => {
                        return "ERR 用法：pliers config set <项> <值> --temp（pliers config --help 看能改哪些）"
                            .to_string();
                    }
                };
                self.set_in_memory(key, value)
            }

            // 优雅退出当前实例（供 `pliers --replace` 接管 seat 与控制 socket）
            "quit" => {
                self.quit = true;
                "OK\tquit=true".to_string()
            }

            other => {
                format!(
                    "ERR 不认识的命令 {other:?}（能用的：status / mode / toggle / reload / set <项> <值> / quit）"
                )
            }
        }
    }

    /// 检测系统浅色/深色主题是否变化；变化且当前配置为跟随系统时立即刷新候选框皮肤
    pub(crate) fn sync_system_theme(&mut self) {
        let Some(watcher) = self.theme_watcher.as_ref() else {
            return;
        };
        watcher.drain();
        let next = watcher.current();
        if next == self.system_theme {
            return;
        }
        self.system_theme = next;
        if let Ok(skin) = self.config.resolve_skin_for(next)
            && let Some(painter) = self.painter.as_mut()
            && painter.skin() != &skin
        {
            if self.debug {
                eprintln!("pliers: 候选框随系统切换主题 → {}", skin.name);
            }
            painter.apply_skin(skin);
            // 若当前正在展示候选框，立即重绘一帧
            let preedit = self.engine().preedit();
            if !preedit.candidates.is_empty() {
                self.sync_popup(&preedit);
            }
        }
        self.notify_tray();
    }

    /// 配置文件、词包目录/词库、短语文件、自定义皮肤或自定义方案变化时自动热重载。
    ///
    /// - 若 `config.toml` 本身发生变化，重新从磁盘读取配置并重建引擎；
    /// - 若仅是词包目录、词库文件、`snippets.toml`、皮肤或方案文件发生变化，
    ///   则保留当前内存中的 `self.config`（不覆盖只读 Nix 配置下通过 `set`/`dict` 临时生效的词包设置）直接重建引擎。
    pub(crate) fn reload_if_config_changed(&mut self) {
        let stamp = watch_stamp(&self.config);
        if stamp == self.config_stamp {
            return;
        }
        let cfg_file = pliers_engine::config::config_path();
        let old_cfg_meta = self
            .config_stamp
            .iter()
            .find(|(p, _)| *p == cfg_file)
            .and_then(|(_, m)| *m);
        let new_cfg_meta = stamp
            .iter()
            .find(|(p, _)| *p == cfg_file)
            .and_then(|(_, m)| *m);
        let config_file_changed = old_cfg_meta != new_cfg_meta;
        self.config_stamp = stamp;

        let next_config = if config_file_changed {
            match Config::load() {
                Ok(config) => config,
                Err(e) => {
                    eprintln!("pliers: 重读配置失败，继续用旧的：{e}");
                    return;
                }
            }
        } else {
            self.config.clone()
        };

        match self.apply_config(next_config) {
            Ok(()) => {
                self.config_stamp = watch_stamp(&self.config);
                if let Some(watcher) = self.file_watcher.as_mut() {
                    watcher.sync_paths(&self.config.watched_paths());
                }
                if self.debug {
                    eprintln!("pliers: 配置或词库/短语/皮肤已变化，已经自动热重载");
                }
            }
            Err(e) => eprintln!("pliers: 热重载失败，继续用旧的：{e}"),
        }
    }

    /// 按配置重建引擎与候选框皮肤。失败就把错误原样返回，**不动**现有的引擎
    fn apply_config(&mut self, config: Config) -> Result<(), Box<dyn Error>> {
        let mode = self.engine().mode();
        let composing = self.engine().text().to_string();

        let skin = config.resolve_skin_for(self.system_theme)?;
        let mut engine = Engine::from_config(&config)?;
        let sensitive = self.is_sensitive_field();
        if let Some(painter) = self.painter.as_mut() {
            painter.apply_skin(skin);
            engine.set_glyph_filter(painter.glyph_checker());
        }
        self.engine = Some(engine);
        self.engine().set_mode(mode);
        self.engine().set_sensitive(sensitive);
        self.config = config;
        self.update_field_mode();

        if composing.is_empty() || self.engine().mode() != mode {
            self.set_preedit(&Preedit::default());
        } else {
            self.engine().set_text(&composing);
            let preedit = self.engine().preedit();
            self.set_preedit(&preedit);
        }
        self.notify_tray();
        Ok(())
    }

    /// 只改内存里的配置、不落盘（`set` 命令，以及只读配置文件时的 `save` 回退）。
    /// 重建引擎失败就整体回滚到改之前。
    fn set_in_memory(&mut self, key: &str, value: &str) -> String {
        let before = self.config.clone();
        if let Err(e) = self.config.set(key, value) {
            return format!("ERR {e}");
        }
        let applied: Result<(), Box<dyn Error>> = if key.starts_with("popup.") {
            match self.config.resolve_skin_for(self.system_theme) {
                Ok(skin) => {
                    if let Some(painter) = self.painter.as_mut() {
                        painter.apply_skin(skin);
                        let checker = painter.glyph_checker();
                        self.engine().set_glyph_filter(checker);
                    }
                    Ok(())
                }
                Err(e) => Err(e.into()),
            }
        } else {
            self.apply_config(self.config.clone())
        };
        match applied {
            Ok(()) => {
                self.config_stamp = watch_stamp(&self.config);
                if let Some(watcher) = self.file_watcher.as_mut() {
                    watcher.sync_paths(&self.config.watched_paths());
                }
                self.notify_tray();
                format!(
                    "OK\tchanged={key} = {value}{}\t{}",
                    self.status_note(key),
                    self.status_fields()
                )
            }
            Err(e) => {
                self.config = before;
                format!("ERR {e}（没改成）")
            }
        }
    }

    /// 切到指定模式：正在组的半截拼音先上屏（跟 Ctrl+空格 一个规矩），
    /// `quiet` 时不弹「中/英」提示。返回控制 socket 的一行回复。
    fn switch_mode(&mut self, mode: Mode, quiet: bool) -> String {
        self.manual_mode_selected();
        let leftover = self.engine().take_raw();
        self.engine().set_mode(mode);
        if let Some(text) = leftover {
            self.commit_text(&text);
        }
        if !quiet {
            self.show_notice(mode.label());
        }
        self.notify_tray();
        format!("OK\tmode={}", mode.label())
    }

    /// 现状：tab 分隔的 `名=值`，排版（换行、对齐）交给命令行
    pub(crate) fn status_fields(&mut self) -> String {
        // 先把要用的几样读出来，再借引擎（不然同时可变 + 不可变借用 self）
        let mode = self.engine().mode().label();
        let scheme_label = self.engine().scheme_label();
        // 词条数：导入工具把总数写进了 meta，这里只是读小抄（不会扫 100 万行）
        let stats = self.engine().dict_stats().ok();
        let resolved_skin = self
            .config
            .resolve_skin_for(self.system_theme)
            .unwrap_or_default();
        let actual_font = self
            .painter
            .as_ref()
            .and_then(Painter::font_name)
            .unwrap_or("")
            .to_string();
        let config = &self.config;
        let dict_path = config.active_dict_path();
        let dict = match std::fs::metadata(&dict_path) {
            Ok(meta) => format!("{}（{} MB）", dict_path.display(), meta.len() / 1024 / 1024),
            Err(_) => format!("{}（打不开？）", dict_path.display()),
        };
        let user_path = config.user_path();
        let user = match std::fs::metadata(&user_path) {
            Ok(meta) => format!(
                "{}（{} KB）",
                user_path.display(),
                meta.len().max(1024) / 1024
            ),
            Err(_) => format!("{}（还没有，用着会自动建）", user_path.display()),
        };
        let (kind, layout, name, sentence, fuzzy, typo_correct) = match &config.scheme {
            pliers_engine::SchemeConfig::FullPinyin {
                sentence,
                fuzzy,
                typo_correct,
            } => (
                "full-pinyin",
                String::new(),
                String::new(),
                *sentence,
                fuzzy.join(","),
                *typo_correct,
            ),
            pliers_engine::SchemeConfig::DoublePinyin {
                layout,
                sentence,
                fuzzy,
                typo_correct,
                ..
            } => (
                "double-pinyin",
                layout.clone(),
                String::new(),
                *sentence,
                fuzzy.join(","),
                *typo_correct,
            ),
            pliers_engine::SchemeConfig::Wubi { name, .. } => (
                "wubi",
                String::new(),
                name.clone(),
                false,
                String::new(),
                false,
            ),
            pliers_engine::SchemeConfig::Custom { name } => (
                "custom",
                String::new(),
                name.clone(),
                false,
                String::new(),
                false,
            ),
        };
        [
            format!("kind={kind}"),
            format!("layout={layout}"),
            format!("name={name}"),
            format!("scheme_label={scheme_label}"),
            format!("sentence={sentence}"),
            format!("fuzzy={fuzzy}"),
            format!("typo_correct={typo_correct}"),
            format!("dict={dict}"),
            format!("dict_path={}", dict_path.display()),
            // 词条数（实例自己报，命令行就不用再去开一次词库、还被锁住）
            format!(
                "dict_words={}",
                stats.as_ref().map_or(0, |stats| stats.words)
            ),
            format!(
                "dict_singles={}",
                stats.as_ref().map_or(0, |stats| stats.singles)
            ),
            // 码表库是另一个文件（方案是 wubi 时上面那个 dict_path 就是它）——
            // 交互菜单里要能看/能改，所以两个都报
            format!("wubi_path={}", config.wubi_path().display()),
            // 托盘菜单用它决定「五笔」能不能点：没有 wubi.db 时点了也起不来
            format!("wubi_ready={}", config.wubi_path().exists()),
            format!("user={user}"),
            format!("user_path={}", user_path.display()),
            format!("candidates={}", config.dict.max_candidates),
            format!("pool={}", config.dict.pool_size),
            format!("toggle={}", config.engine.toggle_keys.join(",")),
            format!("shift_tap_ms={}", config.engine.shift_tap_ms),
            format!(
                "auto_english_purpose={}",
                config.engine.auto_english_purpose
            ),
            format!("page_keys={}", config.engine.page_keys.join(",")),
            format!("left_right={}", config.engine.left_right.as_str()),
            format!(
                "start={}",
                match config.engine.start_mode {
                    Mode::Chinese => "chinese",
                    Mode::English => "english",
                }
            ),
            format!("indicator={}", config.engine.indicator),
            format!("chinese_punctuation={}", config.engine.chinese_punctuation),
            format!("predict={}", config.engine.predict),
            format!("learn={}", config.engine.learn),
            format!("bracket_pick={}", config.engine.bracket_pick),
            format!("quick_pick={}", config.engine.quick_pick),
            format!("aux_code={}", config.engine.aux_code),
            format!("aux_table={}", config.engine.aux_table),
            format!("snippets_path={}", config.snippets_path().display()),
            format!("auto_space={}", config.engine.auto_space),
            format!("calculator={}", config.engine.calculator),
            format!("quick_symbol={}", config.engine.quick_symbol),
            format!("traditional={}", config.engine.traditional),
            format!("capital_english={}", config.engine.capital_english),
            format!("english={}", config.english.enabled),
            // 当前生效的词包启用列表（只读配置下 `pliers dict` 用它显示实时状态）
            "packs_reported=true".to_string(),
            format!("dict_packs={}", config.dict.packs.join(",")),
            format!("english_packs={}", config.english.packs.join(",")),
            format!("popup_theme={}", config.popup.theme),
            format!(
                "popup_theme_light={}",
                config.popup.theme_light.as_deref().unwrap_or("")
            ),
            format!(
                "popup_theme_dark={}",
                config.popup.theme_dark.as_deref().unwrap_or("")
            ),
            format!("system_theme={}", self.system_theme.as_str()),
            format!("effective_theme={}", resolved_skin.name),
            format!("popup_layout={}", resolved_skin.layout.as_str()),
            format!("popup_font={}", resolved_skin.font.as_deref().unwrap_or("")),
            format!("popup_font_actual={actual_font}"),
            format!("popup_font_size={}", resolved_skin.font_size),
            format!("popup_show_preedit={}", resolved_skin.show_preedit),
            format!("popup_preedit_pinyin={}", resolved_skin.preedit_pinyin),
            format!("popup_shadow={}", resolved_skin.shadow),
            format!("english_limit={}", config.english.limit),
            format!("english_path={}", config.english.path),
            format!("english_extra={}", config.english.extra),
            format!(
                "english_words={}",
                self.engine().english_words().unwrap_or(0)
            ),
            format!(
                "english_source={}",
                self.engine().english_source().unwrap_or_default()
            ),
            format!("mode={mode}"),
            format!("config={}", pliers_engine::config::config_path().display()),
            format!(
                "socket={}",
                match &self.control {
                    Some(control) => control.path().display().to_string(),
                    None => "（没建起来）".to_string(),
                }
            ),
        ]
        .join("\t")
    }

    /// 改完某一项之后，补一句"这项什么时候生效 / 有什么前提"
    fn status_note(&self, key: &str) -> String {
        match key {
            "engine.start_mode" => "；start_mode 下次启动才生效".to_string(),
            // PLIERS_PINYIN 的优先级比配置文件高，指了它的话改 dict.path 是白改
            "dict.path" if std::env::var_os("PLIERS_PINYIN").is_some() => {
                "；但 PLIERS_PINYIN 环境变量优先级更高，实际用的还是它".to_string()
            }
            "dict.path" => "；词库已经重新打开了，用户词频在 user.db 里、不受影响".to_string(),
            // 跟 dict.path 一个道理，但这个是码表库：只有方案是码表时它才真的被打开
            "dict.wubi_path" if std::env::var_os("PLIERS_WUBI").is_some() => {
                "；但 PLIERS_WUBI 环境变量优先级更高，实际用的还是它".to_string()
            }
            "dict.wubi_path" => "；换成五笔（scheme.kind = wubi）时就会用这个库".to_string(),
            "scheme.kind" => {
                "；换方案会重新开对应的库（拼音 pinyin.db / 码表 wubi.db）".to_string()
            }
            "dict.user_path" => "；用户数据换了个文件，选过的词也跟着换了".to_string(),
            // 词表是起引擎的时候读进内存的，改完 path/extra 得重新读一遍 —— 这里重建引擎了
            "english.path" | "english.extra" | "english.enabled" => {
                "；英文词表已经重新读了".to_string()
            }
            "english.limit" if self.config.english.enabled => {
                "；只影响一次给几个英文候选".to_string()
            }
            "popup.font" => {
                let actual = self
                    .painter
                    .as_ref()
                    .and_then(Painter::font_name)
                    .unwrap_or("自动");
                format!("；候选框字体已切换为 {actual}")
            }
            _ => String::new(),
        }
    }
}

fn is_clearable_key(key: &str) -> bool {
    matches!(
        key,
        "popup.font"
            | "popup.theme_light"
            | "popup.theme_dark"
            | "english.extra"
            | "scheme.fuzzy"
            | "engine.snippets"
            | "engine.aux_table"
    )
}
