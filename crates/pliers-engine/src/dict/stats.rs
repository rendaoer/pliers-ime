//! 词库与用户数据统计摘要及 SQLite 本地日期时间查询。

use super::{Dict, Result};

/// 本地日期时间快照（由 SQLite 内置 `localtime` 算出，跨平台且零 `unsafe`）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// `0` = 星期日，`1..=6` = 星期一..星期六（同 SQLite `%w`）
    pub weekday: u32,
    /// 当前 Unix 秒级时间戳（UTC）
    pub unix_secs: i64,
    /// 本地时区相对 UTC 的偏移分钟数（例如东八区 `+480`）
    pub tz_offset_mins: i32,
}

impl LocalDateTime {
    pub fn weekday_zh(self) -> &'static str {
        match self.weekday {
            0 => "日",
            1 => "一",
            2 => "二",
            3 => "三",
            4 => "四",
            5 => "五",
            6 => "六",
            _ => "日",
        }
    }

    /// 格式化为带本地时区偏移的 ISO 8601 字符串（如 `2026-12-26T17:30:45+08:00`）
    pub fn iso8601(self) -> String {
        let sign = if self.tz_offset_mins >= 0 { '+' } else { '-' };
        let abs = self.tz_offset_mins.unsigned_abs();
        let tz_h = abs / 60;
        let tz_m = abs % 60;
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second, sign, tz_h, tz_m
        )
    }
}

/// 用户数据文件（`user.db`）的统计摘要
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UserStats {
    pub words: i64,
    pub phrases: i64,
    pub bigrams: i64,
    pub hidden: i64,
    pub file_bytes: u64,
}

/// 清理 `user.db` 时的作用范围
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearScope {
    /// 全部个人数据（词频、自造句、相邻词搭配、黑名单）
    All,
    /// 仅相邻词搭配（`user_bigram`，隐私敏感度最高）
    Bigrams,
    /// 仅个人词频（`user_word`）
    Words,
    /// 仅自造句（`user_phrase`）
    Phrases,
    /// 仅黑名单（`user_hidden`）
    Hidden,
}

/// `Dict::stats` 的结果
#[derive(Debug, Clone)]
pub struct Stats {
    /// word 表里的行数（多音字、多音词各算一行）
    pub words: i64,
    /// 其中单字行
    pub singles: i64,
    /// 其中词/词组行
    pub phrasal: i64,
    /// 用户选过多少次（user_word）
    pub user_words: i64,
    /// 用户自己拼出来的句子（user_phrase）
    pub user_phrases: i64,
    /// 每种方案各多少行：`[("pinyin", 1234), ("wubi", 56)]`
    pub schemes: Vec<(String, i64)>,
}

impl Dict {
    /// 取本地当前日期时间（可带天数偏移，如 `+1` 明天、`-1` 昨天）。
    /// 复用 SQLite 内置 `strftime(..., 'localtime')`，跨平台支持系统时区且零额外依赖。
    pub fn local_datetime(&self, day_offset: i32) -> Option<LocalDateTime> {
        let modifier = if day_offset >= 0 {
            format!("+{day_offset} days")
        } else {
            format!("{day_offset} days")
        };
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT strftime('%Y|%m|%d|%H|%M|%S|%w', 'now', ?1, 'localtime'), \
                        strftime('%s', 'now'), \
                        (CAST(strftime('%s', datetime('now', 'localtime')) AS INTEGER) \
                         - CAST(strftime('%s', 'now') AS INTEGER)) / 60",
            )
            .ok()?;
        let (formatted, unix_str, tz_offset_mins): (String, String, i32) = stmt
            .query_row(rusqlite::params![modifier], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .ok()?;
        let mut parts = formatted.split('|');
        let year = parts.next()?.parse().ok()?;
        let month = parts.next()?.parse().ok()?;
        let day = parts.next()?.parse().ok()?;
        let hour = parts.next()?.parse().ok()?;
        let minute = parts.next()?.parse().ok()?;
        let second = parts.next()?.parse().ok()?;
        let weekday = parts.next()?.parse().ok()?;
        let unix_secs = unix_str.parse().ok()?;
        Some(LocalDateTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
            weekday,
            unix_secs,
            tz_offset_mins,
        })
    }

    /// 取一条 meta（词库来源、导入时间之类）
    pub fn meta(&self, key: &str) -> Option<String> {
        let mut stmt = self
            .conn
            .prepare("SELECT value FROM meta WHERE key = ?1")
            .ok()?;
        let mut rows = stmt.query(rusqlite::params![key]).ok()?;
        let row = rows.next().ok()??;
        row.get::<_, String>(0).ok()
    }

    /// 数一下这个库里有多少东西 —— 刚下载完 / 刚导入完拿它验一验，
    /// `pliers status pinyin` 也用它报数。
    ///
    /// **不要每次都去 `count(*)`**：100 万行的词库上光这一条就要 4 秒多，
    /// 每次 `pliers status` 都扫一遍，命令行会卡得像死机。导入工具早就把
    /// `words` / `singles` / `schemes` 写进 `meta` 了，这里先读小抄；
    /// 只有老库（meta 里没这些键）才退回全表扫。
    pub fn stats(&self) -> Result<Stats> {
        let count = |sql: &str| -> Result<i64> {
            let mut stmt = self.conn.prepare(sql)?;
            let mut rows = stmt.query(())?;
            let row = rows.next()?.ok_or("查不到")?;
            Ok(row.get::<_, i64>(0)?)
        };
        // 用户数据在 user.db 里，只有几十 KB —— 这里 count 一下不心疼
        let user_words = count("SELECT count(*) FROM user.user_word")?;
        let user_phrases = count("SELECT count(*) FROM user.user_phrase")?;

        let meta_number = |key: &str| -> Option<i64> {
            self.meta(key).and_then(|value| value.trim().parse().ok())
        };
        let words = meta_number("words");
        let singles = meta_number("singles");
        let schemes = match self.scheme_counts_from_meta() {
            Some(schemes) => schemes,
            // 有总数、meta 里却没写 schemes：说明是这一版导入工具写的，只是没写多方案小抄。
            // 拼音库没写 `scheme`（默认就是 pinyin），码表库写了
            None if words.is_some() => {
                let name = self.meta("scheme").unwrap_or_else(|| "pinyin".to_string());
                vec![(name, words.unwrap_or(0))]
            }
            // 更老的布局（用户数据也混在词库里那种）：老老实实扫一遍
            None => self.scan_schemes()?,
        };
        let mut words = match words {
            Some(words) => words,
            None => count("SELECT count(*) FROM word")?,
        };
        let mut singles = match singles {
            Some(singles) => singles,
            None => count("SELECT count(*) FROM word WHERE length(text) = 1")?,
        };
        for extra in &self.extra_dbs {
            let conn = &extra.conn;
            let extra_words = conn
                .query_row("SELECT value FROM meta WHERE key = 'words'", (), |r| {
                    r.get::<_, String>(0)
                })
                .ok()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or_else(|| {
                    conn.query_row("SELECT count(*) FROM word", (), |r| r.get::<_, i64>(0))
                        .unwrap_or(0)
                });
            let extra_singles = conn
                .query_row("SELECT value FROM meta WHERE key = 'singles'", (), |r| {
                    r.get::<_, String>(0)
                })
                .ok()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or_else(|| {
                    conn.query_row(
                        "SELECT count(*) FROM word WHERE length(text) = 1",
                        (),
                        |r| r.get::<_, i64>(0),
                    )
                    .unwrap_or(0)
                });
            words += extra_words;
            singles += extra_singles;
        }
        Ok(Stats {
            words,
            singles,
            phrasal: (words - singles).max(0),
            user_words,
            user_phrases,
            schemes,
        })
    }

    /// `meta.schemes` 里的小抄：`pinyin=996446\twubi=2`。没有就返回 None
    fn scheme_counts_from_meta(&self) -> Option<Vec<(String, i64)>> {
        let raw = self.meta("schemes")?;
        let parsed: Vec<(String, i64)> = raw
            .split('\t')
            .filter_map(|entry| {
                let (name, count) = entry.rsplit_once('=')?;
                Some((name.to_string(), count.trim().parse().ok()?))
            })
            .collect();
        (!parsed.is_empty()).then_some(parsed)
    }

    /// 全表扫一遍每种方案各多少行（只有老库会走到这儿）
    fn scan_schemes(&self) -> Result<Vec<(String, i64)>> {
        let mut schemes = Vec::new();
        let mut stmt = self
            .conn
            .prepare("SELECT scheme, count(*) FROM word GROUP BY scheme ORDER BY count(*) DESC")?;
        let mut rows = stmt.query(())?;
        while let Some(row) = rows.next()? {
            schemes.push((row.get::<_, String>(0)?, row.get::<_, i64>(1)?));
        }
        Ok(schemes)
    }
}
