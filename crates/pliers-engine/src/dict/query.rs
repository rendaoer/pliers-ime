//! 词库精确查词、前缀查词、整句分段查词、简拼倒排索引与融合调频排序。

use super::user_db::{now_unix_secs, recency_bonus};
use super::{
    ABBR_MIN_WEIGHT, ABBR_PER_KEY, AbbrIndex, Dict, EXACT_CACHE_MAX_KEYS, EXACT_CACHE_PER_CODE,
    ExactCandidateRow, Result, SENTENCE_BOOST_AFTER, SINGLE_CHAR_SENTENCE_BOOST, USER_BOOST,
    USER_BOOST_CAP,
};

/// 判断词条是否为纯表情/符号（不含汉字与字母数字），用于避免 Emoji 混入整句 Viterbi、简拼索引，
/// 以及避免无个人调频的表情抢占正常汉字词的第 1 位候选
pub(crate) fn is_symbol_only_text(text: &str) -> bool {
    !text.is_empty()
        && !text.chars().any(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(
                    ch as u32,
                    0x3400..=0x4DBF
                        | 0x4E00..=0x9FFF
                        | 0xF900..=0xFAFF
                        | 0x20000..=0x323AF
                )
        })
}

/// 判断单个字符是否为 CJK 汉字（用于识别旧版无码 `user_word` 中的多音单字）
pub(super) fn is_single_cjk_char(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(ch) = chars.next() else {
        return false;
    };
    if chars.next().is_some() {
        return false;
    }
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x323AF
    )
}

/// 兼容已下载的旧版万象词库：库里把「嗯」及其短语存成 `n` / `ng`（如 `ng ng` = 嗯嗯、`ng heng` = 嗯哼）。
/// 查拼音码且包含独立音节 `en` 时，额外补查对应的 `ng` / `n` 别名码（结果会进 `exact_cache`，仅查一次）。
fn pinyin_code_variants(scheme: &str, code: &str) -> Vec<String> {
    let mut out = vec![code.to_string()];
    if scheme != "pinyin" || !code.split(' ').any(|s| s == "en") {
        return out;
    }
    let tokens: Vec<&str> = code.split(' ').collect();
    let en_positions: Vec<usize> = tokens
        .iter()
        .enumerate()
        .filter_map(|(i, &s)| (s == "en").then_some(i))
        .collect();
    if en_positions.is_empty() {
        return out;
    }
    // 先尝试全部替换成 `ng` 和全部替换成 `n`（覆盖 嗯 / 嗯嗯 / 嗯哼 / 嗯好 / 嗯了一声）
    for repl in ["ng", "n"] {
        let mut alt = tokens.clone();
        for &pos in &en_positions {
            alt[pos] = repl;
        }
        let joined = alt.join(" ");
        if !out.contains(&joined) {
            out.push(joined);
        }
    }
    // 2~3 个 `en` 时再补常见混合形式（如 `ng ng n` = 嗯嗯嗯）
    if en_positions.len() == 3 {
        let mut alt = tokens.clone();
        alt[en_positions[0]] = "ng";
        alt[en_positions[1]] = "ng";
        alt[en_positions[2]] = "n";
        let joined = alt.join(" ");
        if !out.contains(&joined) {
            out.push(joined);
        }
    }
    out
}

impl Dict {
    /// 优先命中按码隔离的 `user_code_word`，未命中且非纯符号/表情时再回退兼容无码 `user_word`
    pub(super) fn lookup_user_stat(&self, code: &str, text: &str) -> Option<(i64, i64)> {
        if let Some(&stat) = self
            .user_code_words
            .borrow()
            .get(code)
            .and_then(|m| m.get(text))
        {
            return Some(stat);
        }
        if is_symbol_only_text(text) {
            return None;
        }
        self.user_words.borrow().get(text).copied()
    }

    /// 对同一 `code` 下的一组 `(text, base_weight, user_stat)` 叠加个人调频并排序：
    /// 1. 优先按 `(code, text)` 命中 `user_code_word`，避免多音字跨读音串频；
    /// 2. 未被用户显式选过的纯表情/符号候选绝不抢占非符号正常词的第 1 位（仍留在第一页便于速选）
    fn rank_exact_with_stats(
        candidates: Vec<ExactCandidateRow>,
        limit: usize,
    ) -> Vec<(String, i64)> {
        if candidates.is_empty() || limit == 0 {
            return Vec::new();
        }
        let now = now_unix_secs();
        let mut scored: Vec<(String, i64, bool, bool)> = candidates
            .into_iter()
            .map(|(text, weight, stat)| {
                let is_sym = is_symbol_only_text(&text);
                let boost = stat.map_or(0, |(count, last_used)| {
                    let c = count.min(USER_BOOST_CAP);
                    let rec = if c > 0 {
                        recency_bonus(now, last_used)
                    } else {
                        0
                    };
                    c * USER_BOOST + rec
                });
                (text, weight.saturating_add(boost), is_sym, boost > 0)
            })
            .collect();

        if let Some(top_normal) = scored
            .iter()
            .filter(|(_, _, is_sym, _)| !*is_sym)
            .map(|(_, score, _, _)| *score)
            .max()
        {
            let cap = top_normal.saturating_sub(1);
            for (_, score, is_sym, has_boost) in &mut scored {
                if *is_sym && !*has_boost && *score > cap {
                    *score = cap;
                }
            }
        }

        scored.sort_by_key(|(_, score, _, _)| std::cmp::Reverse(*score));
        scored.truncate(limit);
        scored
            .into_iter()
            .map(|(text, score, _, _)| (text, score))
            .collect()
    }

    /// 一个**完整**的码对应哪些词，按权重从高到低（融合按码隔离的历史词频与近期活跃加分）。
    /// 返回 `(词, 分数)`：一次输入可能对应好几个码（`xian` 既是「先」也是「西安」），
    /// 要把它们并起来重新排序，所以分数得一起带出来
    pub fn exact(&self, scheme: &str, code: &str, limit: usize) -> Vec<(String, i64)> {
        if limit == 0 {
            return Vec::new();
        }
        if self.extra_dbs.is_empty() {
            let fetch_limit = (limit.saturating_mul(2) + 16).max(32) as i64;
            let sql = "SELECT w.text, w.weight,
                              uc.count, uc.last_used,
                              u.count, u.last_used
                       FROM word w
                       LEFT JOIN user.user_code_word uc ON uc.code = w.code AND uc.text = w.text
                       LEFT JOIN user.user_word u ON u.text = w.text
                       WHERE w.scheme = ?1 AND w.code = ?2
                       ORDER BY w.weight + MIN(COALESCE(uc.count, u.count, 0), ?3) * ?4 DESC
                       LIMIT ?5";
            let params: [rusqlite::types::Value; 5] = [
                scheme.to_string().into(),
                code.to_string().into(),
                USER_BOOST_CAP.into(),
                USER_BOOST.into(),
                fetch_limit.into(),
            ];
            let result = (|| -> Result<Vec<ExactCandidateRow>> {
                let mut stmt = self.conn.prepare_cached(sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    let text: String = row.get(0)?;
                    let weight: i64 = row.get(1)?;
                    let uc_count: Option<i64> = row.get(2)?;
                    let uc_ts: Option<i64> = row.get(3)?;
                    let u_count: Option<i64> = row.get(4)?;
                    let u_ts: Option<i64> = row.get(5)?;
                    let stat = if let Some(c) = uc_count.filter(|&c| c > 0) {
                        Some((c, uc_ts.unwrap_or(0)))
                    } else if !is_symbol_only_text(&text) {
                        u_count.filter(|&c| c > 0).map(|c| (c, u_ts.unwrap_or(0)))
                    } else {
                        None
                    };
                    out.push((text, weight, stat));
                }
                Ok(out)
            })();
            let raw = match result {
                Ok(rows) => rows,
                Err(e) => {
                    if !self.complained.replace(true) {
                        eprintln!("pliers: 查词库失败：{e}");
                    }
                    Vec::new()
                }
            };
            return Self::rank_exact_with_stats(raw, limit);
        }

        // 多词包模式：优先命中只读词条内存缓存，再直接从内存叠加按码隔离的调频与近期分（零 SQL）
        let per_db = (limit.saturating_mul(2) + 12) as i64;
        let cached = self.collect_exact_weights(scheme, code, per_db);
        let with_stats: Vec<ExactCandidateRow> = cached
            .into_iter()
            .map(|(text, weight)| {
                let stat = self.lookup_user_stat(code, &text);
                (text, weight, stat)
            })
            .collect();
        Self::rank_exact_with_stats(with_stats, limit)
    }

    /// 跨主库 + 所有分类词包收集 `scheme/code` 命中的词及最大基础权重（带只读结果缓存 + 预编译语句）
    fn collect_exact_weights(&self, scheme: &str, code: &str, per_db: i64) -> Vec<(String, i64)> {
        let fetch_limit = per_db.max(EXACT_CACHE_PER_CODE);
        let cacheable = per_db <= EXACT_CACHE_PER_CODE;
        if cacheable
            && let Some(hit) = self
                .exact_cache
                .borrow()
                .get(&(scheme.to_string(), code.to_string()))
        {
            return hit.clone();
        }

        let mut merged: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        let sql = "SELECT text, weight FROM word WHERE scheme = ?1 AND code = ?2 ORDER BY weight DESC LIMIT ?3";
        let is_single_syl = !code.contains(' ');
        let variants = pinyin_code_variants(scheme, code);
        let dbs = std::iter::once((&self.conn, None))
            .chain(self.extra_dbs.iter().map(|e| (&e.conn, e.weight_cap)));
        for (conn, cap) in dbs {
            // 无权重百科词包（封顶 <= 500，如 zhwiki）主要是多字词条，主词库已命中单音节时直接跳过，
            // 可省掉双拼奇数键 20~35 次无效的 178MB SQLite 查询
            if is_single_syl && cap.is_some_and(|c| c <= 500) && !merged.is_empty() {
                continue;
            }
            let Ok(mut stmt) = conn.prepare_cached(sql) else {
                continue;
            };
            for query_code in &variants {
                let Ok(mut rows) = stmt.query(rusqlite::params![scheme, query_code, fetch_limit])
                else {
                    continue;
                };
                while let Ok(Some(row)) = rows.next() {
                    if let (Ok(text), Ok(raw_weight)) =
                        (row.get::<_, String>(0), row.get::<_, i64>(1))
                    {
                        let weight = cap.map_or(raw_weight, |c| raw_weight.min(c));
                        merged
                            .entry(text)
                            .and_modify(|old| *old = (*old).max(weight))
                            .or_insert(weight);
                    }
                }
            }
        }
        let mut out: Vec<(String, i64)> = merged.into_iter().collect();
        out.sort_by_key(|(_, weight)| std::cmp::Reverse(*weight));
        if cacheable {
            let mut cache = self.exact_cache.borrow_mut();
            if cache.len() >= EXACT_CACHE_MAX_KEYS {
                cache.clear();
            }
            cache.insert((scheme.to_string(), code.to_string()), out.clone());
        }
        out
    }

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

    /// 查 `(scheme, code, text)` 的纯词库基础权重（不含用户调频），用于上文 bigram 排序时避免
    /// 把极冷门多音字读音（如 `ni`→呢、`di`→的、`hu`→和）强行顶到高频正音之前
    pub fn base_weight(&self, scheme: &str, code: &str, text: &str) -> Option<i64> {
        if !self.extra_dbs.is_empty() {
            let cached = self.collect_exact_weights(scheme, code, 32);
            if let Some((_, w)) = cached.into_iter().find(|(t, _)| t == text) {
                return Some(w);
            }
        }
        let dbs = std::iter::once((&self.conn, None))
            .chain(self.extra_dbs.iter().map(|e| (&e.conn, e.weight_cap)));
        let mut best: Option<i64> = None;
        for (conn, cap) in dbs {
            if let Ok(mut stmt) = conn.prepare_cached(
                "SELECT weight FROM word WHERE scheme = ?1 AND code = ?2 AND text = ?3 LIMIT 1",
            ) && let Ok(raw) = stmt.query_row(rusqlite::params![scheme, code, text], |r| {
                r.get::<_, i64>(0)
            }) {
                let w = cap.map_or(raw, |c| raw.min(c));
                best = Some(best.map_or(w, |old| old.max(w)));
            }
        }
        best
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

    /// 前缀查询：码表类方案（五笔等码长只有几位）用。
    ///
    /// 注意这是**唯一**会扫一大片的查询，码表很大时可能会慢 —— 见文件头的说明，
    /// 以后要提速就在导入时按前缀预算好 top-N
    pub fn prefix(&self, scheme: &str, prefix: &str, limit: usize) -> Vec<(String, i64)> {
        self.prefix_with_code(scheme, prefix, limit)
            .into_iter()
            .map(|(text, score, _)| (text, score))
            .collect()
    }

    /// 与 [`Dict::prefix`] 相同，同时返回命中的完整码（供码表方案按码记录个人调频）
    pub(crate) fn prefix_with_code(
        &self,
        scheme: &str,
        prefix: &str,
        limit: usize,
    ) -> Vec<(String, i64, String)> {
        let upper = format!("{prefix}\u{10ffff}"); // 排在所有以 prefix 开头的串之后
        let sql = "SELECT w.text,
                          w.weight + MIN(COALESCE(uc.count, u.count, 0), ?4) * ?5 AS score,
                          w.code
                   FROM word w
                   LEFT JOIN user.user_code_word uc ON uc.code = w.code AND uc.text = w.text
                   LEFT JOIN user.user_word u ON u.text = w.text
                   WHERE w.scheme = ?1 AND w.code >= ?2 AND w.code < ?3
                   ORDER BY score DESC
                   LIMIT ?6";
        let params: [rusqlite::types::Value; 6] = [
            scheme.to_string().into(),
            prefix.to_string().into(),
            upper.into(),
            USER_BOOST_CAP.into(),
            USER_BOOST.into(),
            (limit as i64).into(),
        ];
        let result = (|| -> Result<Vec<(String, i64, String)>> {
            let mut stmt = self.conn.prepare_cached(sql)?;
            let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                out.push((row.get(0)?, row.get(1)?, row.get(2)?));
            }
            Ok(out)
        })();
        match result {
            Ok(rows) => rows,
            Err(e) => {
                if !self.complained.replace(true) {
                    eprintln!("pliers: 查词库失败：{e}");
                }
                Vec::new()
            }
        }
    }

    pub(super) fn query(&self, sql: &str, params: &[rusqlite::types::Value]) -> Vec<(String, i64)> {
        match self.try_query(sql, params) {
            Ok(texts) => texts,
            Err(e) => {
                // 查库失败不该让输入法崩掉：当成"没有候选"，吼一次就够了
                if !self.complained.replace(true) {
                    eprintln!("pliers: 查词库失败：{e}");
                }
                Vec::new()
            }
        }
    }

    fn try_query(
        &self,
        sql: &str,
        params: &[rusqlite::types::Value],
    ) -> Result<Vec<(String, i64)>> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let text: String = row.get(0)?;
            let score: i64 = row.get(1)?;
            out.push((text, score));
        }
        Ok(out)
    }
}
