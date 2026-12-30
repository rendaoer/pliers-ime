//! 新词库按简拼键直接查表。旧词库利用 (scheme, code) 索引缩小到前两声母对应的范围。
use rusqlite::{Connection, params};

use super::{ABBR_MIN_WEIGHT, ABBR_PER_KEY, Dict, Result, is_symbol_only_text, table_exists};

const CACHE_KEYS: usize = 512;
type Entry = (String, i64, String);

fn initials(code: &str) -> Option<String> {
    let mut key = String::with_capacity(6);
    for syllable in code.split(' ') {
        let initial = syllable.as_bytes().first()?;
        if !initial.is_ascii_lowercase() || key.len() == 6 {
            return None;
        }
        key.push(*initial as char);
    }
    (key.len() >= 2).then_some(key)
}

/// 只在构建拼音词包时调用。表与数据在同一事务中发布，旧词库不会被自动改写。
pub fn build_abbreviation_table(conn: &Connection) -> Result<usize> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS abbreviation (
        abbr TEXT NOT NULL, weight INTEGER NOT NULL, text TEXT NOT NULL, code TEXT NOT NULL,
        PRIMARY KEY (abbr, weight DESC, text, code)
    ) WITHOUT ROWID;
    DELETE FROM abbreviation;",
    )?;
    let mut count = 0;
    {
        let mut select = tx.prepare(
            "SELECT code, text, weight FROM word WHERE scheme='pinyin' AND weight>=?1 AND code LIKE '% %'")?;
        let mut insert =
            tx.prepare("INSERT INTO abbreviation (abbr,weight,text,code) VALUES (?1,?2,?3,?4)")?;
        let mut rows = select.query([ABBR_MIN_WEIGHT])?;
        while let Some(row) = rows.next()? {
            let code: String = row.get(0)?;
            let text: String = row.get(1)?;
            if !is_symbol_only_text(&text)
                && let Some(key) = initials(&code)
            {
                count += insert.execute(params![key, row.get::<_, i64>(2)?, text, code])?;
            }
        }
    }
    tx.commit()?;
    Ok(count)
}

impl Dict {
    /// 查询全拼首字母简拼（例如 wsm → 为什么），保留当前用户调频。
    pub fn abbreviations(&self, abbr: &str, limit: usize) -> Vec<(String, i64)> {
        self.abbreviations_with_code(abbr, limit)
            .into_iter()
            .map(|(text, score, _)| (text, score))
            .collect()
    }

    pub(crate) fn abbreviations_with_code(&self, abbr: &str, limit: usize) -> Vec<Entry> {
        if limit == 0
            || !(2..=6).contains(&abbr.len())
            || !abbr.bytes().all(|b| b.is_ascii_lowercase())
        {
            return Vec::new();
        }
        let mut cache = self.abbr_cache.borrow_mut();
        if cache.len() >= CACHE_KEYS && !cache.contains_key(abbr) {
            cache.clear();
        }
        let entries = cache
            .entry(abbr.to_owned())
            .or_insert_with(|| self.abbreviation_entries(abbr));
        let mut scored = entries.clone();
        for (text, score, code) in &mut scored {
            *score = score.saturating_add(self.user_boost_score_for(code, text));
        }
        scored.sort_by_key(|(_, score, _)| std::cmp::Reverse(*score));
        scored.truncate(limit);
        scored
    }

    fn abbreviation_entries(&self, abbr: &str) -> Vec<Entry> {
        let mut entries = Vec::new();
        let dbs = std::iter::once((&self.conn, None))
            .chain(self.extra_dbs.iter().map(|e| (&e.conn, e.weight_cap)));
        for (conn, cap) in dbs {
            if cap.is_some_and(|c| c < ABBR_MIN_WEIGHT) {
                continue;
            }
            if let Err(err) = self.read_abbreviation(conn, cap, abbr, &mut entries)
                && !self.complained.replace(true)
            {
                eprintln!("pliers: 简拼查词失败：{err}");
            }
        }
        // 先按纯词频选出不重复的前 16 个词，再应用个人调频。相同权重时保留稳定顺序。
        entries.sort_unstable_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| a.2.cmp(&b.2))
        });
        let mut best = Vec::with_capacity(ABBR_PER_KEY);
        for entry in entries {
            if !best.iter().any(|old: &Entry| old.0 == entry.0) {
                best.push(entry);
                if best.len() == ABBR_PER_KEY {
                    break;
                }
            }
        }
        best
    }

    fn read_abbreviation(
        &self,
        conn: &Connection,
        cap: Option<i64>,
        abbr: &str,
        out: &mut Vec<Entry>,
    ) -> rusqlite::Result<()> {
        let cap = cap.unwrap_or(i64::MAX);
        if table_exists(conn, "abbreviation") {
            let mut stmt =
                conn.prepare_cached("SELECT text,weight,code FROM abbreviation WHERE abbr=?1")?;
            let mut rows = stmt.query([abbr])?;
            while let Some(row) = rows.next()? {
                out.push((row.get(0)?, row.get::<_, i64>(1)?.min(cap), row.get(2)?));
            }
        } else {
            // 例如 ws 分解为 [wa s, wa t)、[wai s, wai t)…，只读小范围，避免扫描百万词。
            let mut stmt = conn.prepare_cached(
                "SELECT code,text,weight FROM word WHERE scheme='pinyin' AND code>=?1 AND code<?2 AND weight>=?3")?;
            let second = abbr.as_bytes()[1];
            for first in self.syllables.iter().filter(|s| s.starts_with(&abbr[..1])) {
                let start = format!("{first} {}", second as char);
                let end = format!("{first} {}", (second + 1) as char);
                let mut rows = stmt.query(params![start, end, ABBR_MIN_WEIGHT])?;
                while let Some(row) = rows.next()? {
                    let code: String = row.get(0)?;
                    if initials(&code).as_deref() != Some(abbr) {
                        continue;
                    }
                    let text: String = row.get(1)?;
                    if !is_symbol_only_text(&text) {
                        out.push((text, row.get::<_, i64>(2)?.min(cap), code));
                    }
                }
            }
        }
        Ok(())
    }
}
