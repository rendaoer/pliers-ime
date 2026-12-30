//! 外部统计语言模型（SQLite `bigram` 表，如 `cn-lm` 词包）查询、缓存与冷启动联想。
//!
//! 融合策略：
//! * `static_bigram_bonus(prev, next)`：取所有外部 `bigram` 表与内置 `data/bigram.toml` 的最大值，
//!   既享受百万级统计语料覆盖，又保留内置 283 组精选高频同音消歧规则；
//! * `static_lm_predictions(prev, limit)`：优先取外部 `bigram` 表按分值降序的 top-N 后续词，
//!   再用内置 `data/bigram.toml` 去重补齐。

use rusqlite::Connection;

use super::Dict;

/// `lm_cache` 最多缓存多少个 `(prev, next)` 查分结果，防止长时间运行无限增长
const LM_CACHE_MAX_KEYS: usize = 16_384;

/// 检查 SQLite 连接中是否存在指定表名（启动时查一次，零运行时开销）
pub(super) fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        rusqlite::params![table],
        |_| Ok(true),
    )
    .unwrap_or(false)
}

impl Dict {
    /// 是否挂载了外部统计语言模型表（如 `cn-lm` 词包或内嵌 `bigram` 表的词库）
    pub fn has_external_lm(&self) -> bool {
        self.primary_has_bigram
            || !self.lm_dbs.is_empty()
            || self.extra_dbs.iter().any(|e| e.has_bigram)
    }

    /// 查询静态二元搭配加分（融合外部 SQLite `bigram` 表与内置 `data/bigram.toml`，取最大值）。
    /// 未挂载外部模型时零 SQL 开销，直接回退内置表。
    pub fn static_bigram_bonus(&self, prev: &str, next: &str) -> f64 {
        let builtin = crate::lm::bigram_bonus(prev, next);
        if !self.has_external_lm() || prev.is_empty() || next.is_empty() {
            return builtin;
        }
        let key = (prev.to_string(), next.to_string());
        if let Some(&cached) = self.lm_cache.borrow().get(&key) {
            return cached.max(builtin);
        }
        let mut best: f64 = 0.0;
        for conn in self.bigram_conns() {
            if let Ok(mut stmt) =
                conn.prepare_cached("SELECT score FROM bigram WHERE prev = ?1 AND next = ?2")
                && let Ok(score) =
                    stmt.query_row(rusqlite::params![prev, next], |row| row.get::<_, f64>(0))
                && score.is_finite()
                && score > best
            {
                best = score;
            }
        }
        let mut cache = self.lm_cache.borrow_mut();
        if cache.len() >= LM_CACHE_MAX_KEYS {
            cache.clear();
        }
        cache.insert(key, best);
        best.max(builtin)
    }

    /// 冷启动上屏联想：优先从外部 `bigram` 表按分值降序查后续词，再用内置 `data/bigram.toml` 补齐。
    pub fn static_lm_predictions(&self, prev: &str, limit: usize) -> Vec<String> {
        if prev.is_empty() || limit == 0 {
            return Vec::new();
        }
        let builtin = crate::lm::predictions(prev, limit);
        if !self.has_external_lm() {
            return builtin;
        }
        let mut merged: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        for conn in self.bigram_conns() {
            if let Ok(mut stmt) = conn.prepare_cached(
                "SELECT next, score FROM bigram WHERE prev = ?1 ORDER BY score DESC LIMIT ?2",
            ) && let Ok(mut rows) = stmt.query(rusqlite::params![prev, limit as i64])
            {
                while let Ok(Some(row)) = rows.next() {
                    if let (Ok(next), Ok(score)) = (row.get::<_, String>(0), row.get::<_, f64>(1))
                        && !next.is_empty()
                        && score.is_finite()
                    {
                        merged
                            .entry(next)
                            .and_modify(|old| *old = old.max(score))
                            .or_insert(score);
                    }
                }
            }
        }
        let mut scored: Vec<(String, f64)> = merged.into_iter().collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut out: Vec<String> = scored
            .into_iter()
            .take(limit)
            .map(|(word, _)| word)
            .collect();
        for word in builtin {
            if out.len() >= limit {
                break;
            }
            if !out.contains(&word) {
                out.push(word);
            }
        }
        out
    }

    fn bigram_conns(&self) -> impl Iterator<Item = &Connection> {
        self.primary_has_bigram
            .then_some(&self.conn)
            .into_iter()
            .chain(self.lm_dbs.iter())
            .chain(
                self.extra_dbs
                    .iter()
                    .filter(|e| e.has_bigram)
                    .map(|e| &e.conn),
            )
    }
}
