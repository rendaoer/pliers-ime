//! 旧布局用户表迁移、多音字历史词频迁移与内存索引加载（音节表 / 二元词对 / 用户词频）。

use super::query::{is_single_cjk_char, is_symbol_only_text};
use super::{Dict, Result};

impl Dict {
    /// 老布局的用户数据（三张表混在词库里）搬到 `user.db` 去。
    ///
    /// 这是**一次性**升级：以前用户数据和词库在同一个文件里，分家之后得把原来那些
    /// `user_word` / `user_phrase` / `user_hidden` 搬过来，不然"选过的词、自己拼的句子、
    /// 拉黑的词"就全丢了。只在"词库里有、用户库里还没有"的时候搬（搬完自然就不再触发），
    /// 两边都有的话不动手 —— 不替用户做合并这种决定
    pub(super) fn migrate_legacy_user_tables(&self) -> Result<()> {
        if !self.has_legacy_user_tables()? {
            return Ok(());
        }
        if self.count("user.user_word")? > 0 || self.count("user.user_phrase")? > 0 {
            return Ok(()); // 用户库里已经有东西了，不合并
        }
        let mut moved = 0;
        for table in ["user_word", "user_phrase", "user_hidden"] {
            moved += self.conn.execute(
                &format!("INSERT OR IGNORE INTO user.{table} SELECT * FROM main.{table}"),
                (),
            )?;
        }
        if moved > 0 {
            eprintln!(
                "pliers: 把词库里的用户数据搬到了 {}（{moved} 条）—— 以后换词库不会丢它们了",
                self.user_path.display()
            );
        }
        Ok(())
    }

    /// 词库那个文件里还有没有老布局的用户表
    pub(super) fn has_legacy_user_tables(&self) -> Result<bool> {
        let mut stmt = self.conn.prepare(
            "SELECT name FROM main.sqlite_master WHERE type = 'table' AND name = 'user_word'",
        )?;
        let mut rows = stmt.query(())?;
        Ok(rows.next()?.is_some())
    }

    /// 数一张表有多少行（`user.xxx` 这种带库名的也认）
    pub(super) fn count(&self, table: &str) -> Result<i64> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT count(*) FROM {table}"))?;
        let mut rows = stmt.query(())?;
        let row = rows.next()?.ok_or("查不到")?;
        Ok(row.get::<_, i64>(0)?)
    }

    /// 合法音节表（切词用）
    pub fn syllables(&self) -> &[String] {
        &self.syllables
    }

    pub(super) fn load_syllables(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT syl FROM syllable ORDER BY syl")?;
        let mut rows = stmt.query(())?;
        let mut out = Vec::with_capacity(512);
        while let Some(row) = rows.next()? {
            out.push(row.get::<_, String>(0)?);
        }
        Ok(out)
    }

    pub(super) fn load_bigrams(&self) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare("SELECT prev, next, count FROM user.user_bigram")?;
        let mut rows = stmt.query(())?;
        let mut map = self.bigrams.borrow_mut();
        while let Some(row) = rows.next()? {
            let prev: String = row.get(0)?;
            let next: String = row.get(1)?;
            let count: i64 = row.get(2)?;
            if count > 0 {
                map.entry(prev).or_default().insert(next, count);
            }
        }
        Ok(())
    }

    pub(super) fn load_user_words(&self) -> Result<()> {
        {
            let mut stmt = self
                .conn
                .prepare("SELECT text, count, last_used FROM user.user_word")?;
            let mut rows = stmt.query(())?;
            let mut map = self.user_words.borrow_mut();
            map.clear();
            while let Some(row) = rows.next()? {
                let text: String = row.get(0)?;
                let count: i64 = row.get(1)?;
                let last_used: i64 = row.get(2)?;
                if count > 0 {
                    map.insert(text, (count, last_used));
                }
            }
        }
        {
            let mut stmt = self
                .conn
                .prepare("SELECT code, text, count, last_used FROM user.user_code_word")?;
            let mut rows = stmt.query(())?;
            let mut map = self.user_code_words.borrow_mut();
            map.clear();
            while let Some(row) = rows.next()? {
                let code: String = row.get(0)?;
                let text: String = row.get(1)?;
                let count: i64 = row.get(2)?;
                let last_used: i64 = row.get(3)?;
                if count > 0 {
                    map.entry(code)
                        .or_default()
                        .insert(text, (count, last_used));
                }
            }
        }
        Ok(())
    }

    /// 一次性升级迁移：把旧版无码 `user_word` 中的**多音汉字**迁到其主读音对应的
    /// `user_code_word(code, text)`，并清理旧版无码表情记录，立刻修复老用户 `ni`→呢、
    /// `di`→的、`hu`→和、`du`→都、`liao`→了、`kuai`→会、`mo`→没/无 等跨读音污染。
    ///
    /// 通过 `PRAGMA user.user_version = 1` 保证只执行一次（后续启动零开销）；
    /// 单读音汉字与多字词保持原样，确保老数据与兼容性无损。
    pub(super) fn migrate_polyphone_user_words(&self) -> Result<()> {
        let version: i64 = self
            .conn
            .query_row("PRAGMA user.user_version", (), |row| row.get(0))
            .unwrap_or(0);
        if version >= 1 {
            return Ok(());
        }

        // 只有在确实挂载了拼音词库数据时才执行迁移并标记版本（避免 open_user_only 提前跳过）
        let has_pinyin = std::iter::once(&self.conn)
            .chain(self.extra_dbs.iter().map(|e| &e.conn))
            .any(|conn| {
                conn.query_row(
                    "SELECT 1 FROM word WHERE scheme = 'pinyin' LIMIT 1",
                    (),
                    |row| row.get::<_, i64>(0),
                )
                .is_ok()
            });
        if !has_pinyin {
            return Ok(());
        }

        let (legacy_singles, legacy_symbols): (Vec<(String, i64, i64)>, Vec<String>) = {
            let uw = self.user_words.borrow();
            let mut singles = Vec::new();
            let mut symbols = Vec::new();
            for (text, &(count, last_used)) in uw.iter() {
                if is_symbol_only_text(text) {
                    symbols.push(text.clone());
                } else if is_single_cjk_char(text) {
                    singles.push((text.clone(), count, last_used));
                }
            }
            (singles, symbols)
        };

        if legacy_singles.is_empty() && legacy_symbols.is_empty() {
            let _ = self.conn.execute("PRAGMA user.user_version = 1", ());
            return Ok(());
        }

        let target_set: std::collections::HashSet<&str> =
            legacy_singles.iter().map(|(t, _, _)| t.as_str()).collect();
        // text -> (不同拼音读音集合, 最高权重读音, 最高权重)
        let mut readings: std::collections::HashMap<
            String,
            (std::collections::HashSet<String>, String, i64),
        > = std::collections::HashMap::new();

        if !target_set.is_empty() {
            let sql = "SELECT text, weight FROM word WHERE scheme = 'pinyin' AND code = ?1";
            let dbs = std::iter::once((&self.conn, None))
                .chain(self.extra_dbs.iter().map(|e| (&e.conn, e.weight_cap)));
            for (conn, cap) in dbs {
                if cap.is_some_and(|c| c <= 500) {
                    continue;
                }
                let Ok(mut stmt) = conn.prepare_cached(sql) else {
                    continue;
                };
                for syl in &self.syllables {
                    let Ok(mut rows) = stmt.query(rusqlite::params![syl]) else {
                        continue;
                    };
                    while let Ok(Some(row)) = rows.next() {
                        let Ok(text) = row.get::<_, String>(0) else {
                            continue;
                        };
                        if !target_set.contains(text.as_str()) {
                            continue;
                        }
                        let Ok(raw_weight) = row.get::<_, i64>(1) else {
                            continue;
                        };
                        let weight = cap.map_or(raw_weight, |c| raw_weight.min(c));
                        readings
                            .entry(text)
                            .and_modify(|(codes, best_code, best_w)| {
                                codes.insert(syl.clone());
                                if weight > *best_w {
                                    *best_w = weight;
                                    *best_code = syl.clone();
                                }
                            })
                            .or_insert_with(|| {
                                let mut codes = std::collections::HashSet::new();
                                codes.insert(syl.clone());
                                (codes, syl.clone(), weight)
                            });
                    }
                }
            }
        }

        self.with_user_tx(|| {
            for (text, count, last_used) in &legacy_singles {
                if let Some((codes, best_code, _)) = readings.get(text)
                    && codes.len() >= 2
                {
                    let _ = self.conn.execute(
                        "INSERT INTO user.user_code_word (code, text, count, last_used)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(code, text) DO UPDATE SET
                             count = MAX(count, ?3),
                             last_used = MAX(last_used, ?4)",
                        rusqlite::params![best_code, text, count, last_used],
                    );
                    let _ = self.conn.execute(
                        "DELETE FROM user.user_word WHERE text = ?1",
                        rusqlite::params![text],
                    );
                }
            }
            for sym in &legacy_symbols {
                let _ = self.conn.execute(
                    "DELETE FROM user.user_word WHERE text = ?1",
                    rusqlite::params![sym],
                );
            }
        });

        let _ = self.conn.execute("PRAGMA user.user_version = 1", ());
        self.load_user_words()?;
        Ok(())
    }
}
