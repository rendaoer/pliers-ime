//! 整句分段查词。

use super::query::is_symbol_only_text;
use super::{
    Dict, Result, SENTENCE_BOOST_AFTER, SINGLE_CHAR_SENTENCE_BOOST, USER_BOOST, USER_BOOST_CAP,
};

impl Dict {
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
            .iter()
            .filter(|(text, _)| !is_symbol_only_text(text))
            .cloned()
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
            .iter()
            .filter(|(text, _)| !is_symbol_only_text(text))
            .cloned()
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
