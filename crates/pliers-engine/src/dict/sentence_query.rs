//! 简拼倒排索引与整句分段查词。

use super::query::is_symbol_only_text;
use super::{
    ABBR_MIN_WEIGHT, ABBR_PER_KEY, AbbrIndex, Dict, Result, SENTENCE_BOOST_AFTER,
    SINGLE_CHAR_SENTENCE_BOOST, USER_BOOST, USER_BOOST_CAP,
};

impl Dict {
    /// 全拼首字母简拼查询（`nh` → 你好、`wsm` → 为什么、`srf` → 输入法）。
    ///
    /// 仅支持 2..=6 个小写字母；索引首次被查询时懒加载一次，之后 O(1) 命中。
    /// 候选同样叠加用户词频与近期活跃加分。
    pub fn abbreviations(&self, abbr: &str, limit: usize) -> Vec<(String, i64)> {
        self.abbreviations_with_code(abbr, limit)
            .into_iter()
            .map(|(text, score, _)| (text, score))
            .collect()
    }

    /// 与 [`Dict::abbreviations`] 相同，同时带回每个候选对应的完整拼音码（供按码记录调频）
    pub(crate) fn abbreviations_with_code(
        &self,
        abbr: &str,
        limit: usize,
    ) -> Vec<(String, i64, String)> {
        if limit == 0
            || !(2..=6).contains(&abbr.len())
            || !abbr.bytes().all(|b| b.is_ascii_lowercase())
        {
            return Vec::new();
        }
        let index = self.abbr_index.get_or_init(|| self.build_abbr_index());
        let Some(entries) = index.get(abbr) else {
            return Vec::new();
        };
        if entries.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(String, i64, String)> = entries
            .iter()
            .map(|(text, weight, code)| {
                let extra = self.user_boost_score_for(code, text);
                (text.clone(), weight.saturating_add(extra), code.clone())
            })
            .collect();
        scored.sort_by_key(|(_, score, _)| std::cmp::Reverse(*score));
        scored.truncate(limit);
        scored
    }

    /// 扫描高频多音节拼音词，按每个音节首字母建立简拼倒排表（每个键仅留 top [`ABBR_PER_KEY`]）
    fn build_abbr_index(&self) -> AbbrIndex {
        let mut map: AbbrIndex = std::collections::HashMap::new();
        let dbs = std::iter::once((&self.conn, None))
            .chain(self.extra_dbs.iter().map(|e| (&e.conn, e.weight_cap)));
        for (conn, cap) in dbs {
            // 温和封顶低于简拼阈值的无权重百科词包（如 zhwiki）直接跳过，避免百万冷门词条拖慢并污染简拼
            if cap.is_some_and(|c| c < ABBR_MIN_WEIGHT) {
                continue;
            }
            let Ok(mut stmt) = conn.prepare(
                "SELECT code, text, weight
                 FROM word
                 WHERE scheme = 'pinyin' AND weight >= ?1 AND code LIKE '% %'",
            ) else {
                continue;
            };
            let Ok(mut rows) = stmt.query(rusqlite::params![ABBR_MIN_WEIGHT]) else {
                continue;
            };
            while let Ok(Some(row)) = rows.next() {
                let Ok(code) = row.get::<_, String>(0) else {
                    continue;
                };
                let Ok(text) = row.get::<_, String>(1) else {
                    continue;
                };
                if is_symbol_only_text(&text) {
                    continue;
                }
                let Ok(raw_weight) = row.get::<_, i64>(2) else {
                    continue;
                };
                let weight = cap.map_or(raw_weight, |c| raw_weight.min(c));
                let mut key = String::with_capacity(6);
                let mut valid = true;
                for syl in code.split(' ') {
                    let Some(first) = syl.bytes().next() else {
                        valid = false;
                        break;
                    };
                    if !first.is_ascii_lowercase() {
                        valid = false;
                        break;
                    }
                    key.push(first as char);
                    if key.len() > 6 {
                        valid = false;
                        break;
                    }
                }
                if !valid || key.len() < 2 {
                    continue;
                }
                let list = map.entry(key).or_default();
                if let Some(existing) = list.iter_mut().find(|(old, _, _)| *old == text) {
                    if weight > existing.1 {
                        existing.1 = weight;
                        existing.2 = code;
                    }
                } else {
                    list.push((text, weight, code));
                }
            }
        }
        for list in map.values_mut() {
            list.sort_by_key(|(_, weight, _)| std::cmp::Reverse(*weight));
            list.truncate(ABBR_PER_KEY);
        }
        map
    }

    /// 整句候选用的查词：用户词频要选过 [`SENTENCE_BOOST_AFTER`] 次以上才参与。
    ///
    /// 单字/整词的候选可以选一次就调频；整句是"这串音节怎么切词"的问题，
    /// 一次误选不该把之后的切法带偏。`count` 超过门槛之后照常按 [`USER_BOOST`] 加分。
    pub fn exact_sentence(&self, scheme: &str, code: &str, limit: usize) -> Vec<(String, i64)> {
        if self.extra_dbs.is_empty() {
            return self.query(
                "SELECT w.text,
                        w.weight + MAX(0, MIN(COALESCE(uc.count, u.count, 0), ?3) - ?4) * ?5 AS score
                 FROM word w
                 LEFT JOIN user.user_code_word uc ON uc.code = w.code AND uc.text = w.text
                 LEFT JOIN user.user_word u ON u.text = w.text
                 WHERE w.scheme = ?1 AND w.code = ?2
                 ORDER BY score DESC
                 LIMIT ?6",
                &[
                    scheme.to_string().into(),
                    code.to_string().into(),
                    USER_BOOST_CAP.into(),
                    SENTENCE_BOOST_AFTER.into(),
                    USER_BOOST.into(),
                    (limit as i64).into(),
                ],
            );
        }
        let per_db = (limit.saturating_mul(2) + 8) as i64;
        let merged = self.collect_exact_weights(scheme, code, per_db);
        if merged.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<(String, i64)> = merged
            .into_iter()
            .filter(|(text, _)| !is_symbol_only_text(text))
            .map(|(text, weight)| {
                let count = self.lookup_user_stat(code, &text).map_or(0, |(c, _)| c);
                let excess = (count.min(USER_BOOST_CAP) - SENTENCE_BOOST_AFTER).max(0);
                (
                    text,
                    weight.saturating_add(excess.saturating_mul(USER_BOOST)),
                )
            })
            .collect();
        out.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
        out.truncate(limit);
        out
    }

    /// 整句 Viterbi 专用的查词：把**纯词库基础权重** `w.weight` 与**用户词频次数** `u.count`
    /// 分开返回，让整句模型既能算出不受用户词频膨胀污染的纯语料基线分 `base_score`，
    /// 又能对单字边与多字词边分别施加恰当的调频幅度（避免高频单字把真实词拆碎）。
    pub(crate) fn exact_sentence_parts(
        &self,
        scheme: &str,
        code: &str,
        limit: usize,
    ) -> Vec<(String, i64, i64)> {
        if self.extra_dbs.is_empty() {
            let sql = "SELECT w.text,
                              w.weight,
                              COALESCE(uc.count, u.count, 0) AS ucount
                       FROM word w
                       LEFT JOIN user.user_code_word uc ON uc.code = w.code AND uc.text = w.text
                       LEFT JOIN user.user_word u ON u.text = w.text
                       WHERE w.scheme = ?1 AND w.code = ?2
                       ORDER BY CASE
                                  WHEN length(w.text) = 1 THEN
                                      w.weight + MAX(0, MIN(COALESCE(uc.count, u.count, 0), ?3) - ?4) * ?6
                                  ELSE
                                      w.weight + MAX(0, MIN(COALESCE(uc.count, u.count, 0), ?3) - ?4) * ?5
                                END DESC
                       LIMIT ?7";
            let params: [rusqlite::types::Value; 7] = [
                scheme.to_string().into(),
                code.to_string().into(),
                USER_BOOST_CAP.into(),
                SENTENCE_BOOST_AFTER.into(),
                USER_BOOST.into(),
                SINGLE_CHAR_SENTENCE_BOOST.into(),
                (limit as i64).into(),
            ];
            let result = (|| -> Result<Vec<(String, i64, i64)>> {
                let mut stmt = self.conn.prepare_cached(sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    let text: String = row.get(0)?;
                    if is_symbol_only_text(&text) {
                        continue;
                    }
                    out.push((text, row.get(1)?, row.get(2)?));
                }
                Ok(out)
            })();
            return match result {
                Ok(rows) => rows,
                Err(e) => {
                    if !self.complained.replace(true) {
                        eprintln!("pliers: 查词库失败：{e}");
                    }
                    Vec::new()
                }
            };
        }

        let per_db = (limit.saturating_mul(2) + 8) as i64;
        let merged = self.collect_exact_weights(scheme, code, per_db);
        if merged.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(String, i64, i64, i64)> = merged
            .into_iter()
            .filter(|(text, _)| !is_symbol_only_text(text))
            .map(|(text, weight)| {
                let count = self.lookup_user_stat(code, &text).map_or(0, |(c, _)| c);
                let excess = (count.min(USER_BOOST_CAP) - SENTENCE_BOOST_AFTER).max(0);
                let unit = if text.chars().count() == 1 {
                    SINGLE_CHAR_SENTENCE_BOOST
                } else {
                    USER_BOOST
                };
                let rank = weight.saturating_add(excess.saturating_mul(unit));
                (text, weight, count, rank)
            })
            .collect();
        scored.sort_by_key(|(_, _, _, rank)| std::cmp::Reverse(*rank));
        scored.truncate(limit);
        scored
            .into_iter()
            .map(|(text, weight, count, _)| (text, weight, count))
            .collect()
    }
}
