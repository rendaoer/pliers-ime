//! 用户数据库（`user.db`）的权限收紧、离线维护、词频/整句/二元词对与黑名单读写。

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::{
    ClearScope, Dict, MAX_USER_BIGRAMS, MAX_USER_WORDS, RECENCY_1H, RECENCY_10M, RECENCY_24H,
    Result, STALE_ONE_SHOT_SECS, USER_BOOST, USER_BOOST_CAP, UserStats,
};

/// 将用户数据文件及 SQLite 旁路文件权限收紧为 `0600`（仅当前用户可读写）。
/// 新建或打开已有 `user.db` 时都会自动执行，兼容新老用户。
pub fn restrict_private_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o600);
        if path.exists() {
            let _ = std::fs::set_permissions(path, mode.clone());
        }
        for suffix in ["-wal", "-shm", "-journal"] {
            let sidecar = std::path::PathBuf::from(format!("{}{suffix}", path.display()));
            if sidecar.exists() {
                let _ = std::fs::set_permissions(&sidecar, mode.clone());
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// 为挂接的 `user.db` 启用 WAL + `synchronous=NORMAL`，把空格上屏落盘从多次 fsync(~25ms) 降到 <0.3ms
pub(super) fn tune_user_db(conn: &Connection) {
    let _ = conn.execute_batch(
        "PRAGMA user.journal_mode = WAL;
         PRAGMA user.synchronous = NORMAL;
         PRAGMA user.temp_store = MEMORY;",
    );
}

pub(super) fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 在给定连接与表前缀（`"user."` 或 `""`）上执行隐私淘汰与上限裁剪。
fn prune_tables(conn: &Connection, prefix: &str, now: i64) -> Result<usize> {
    let cutoff = now.saturating_sub(STALE_ONE_SHOT_SECS);
    let mut removed = 0usize;
    removed += conn.execute(
        &format!(
            "DELETE FROM {prefix}user_word WHERE count <= 1 AND last_used > 0 AND last_used < ?1"
        ),
        rusqlite::params![cutoff],
    )?;
    removed += conn.execute(
        &format!(
            "DELETE FROM {prefix}user_code_word WHERE count <= 1 AND last_used > 0 AND last_used < ?1"
        ),
        rusqlite::params![cutoff],
    )?;
    removed += conn.execute(
        &format!(
            "DELETE FROM {prefix}user_bigram WHERE count <= 1 AND last_used > 0 AND last_used < ?1"
        ),
        rusqlite::params![cutoff],
    )?;
    removed += conn.execute(
        &format!(
            "DELETE FROM {prefix}user_word WHERE rowid NOT IN (
                 SELECT rowid FROM {prefix}user_word
                 ORDER BY count DESC, last_used DESC
                 LIMIT ?1
             )"
        ),
        rusqlite::params![MAX_USER_WORDS],
    )?;
    removed += conn.execute(
        &format!(
            "DELETE FROM {prefix}user_code_word WHERE rowid NOT IN (
                 SELECT rowid FROM {prefix}user_code_word
                 ORDER BY count DESC, last_used DESC
                 LIMIT ?1
             )"
        ),
        rusqlite::params![MAX_USER_WORDS],
    )?;
    removed += conn.execute(
        &format!(
            "DELETE FROM {prefix}user_bigram WHERE rowid NOT IN (
                 SELECT rowid FROM {prefix}user_bigram
                 ORDER BY count DESC, last_used DESC
                 LIMIT ?1
             )"
        ),
        rusqlite::params![MAX_USER_BIGRAMS],
    )?;
    Ok(removed)
}

pub(super) fn ensure_standalone_user_tables(conn: &Connection) -> Result<()> {
    for stmt in [
        "CREATE TABLE IF NOT EXISTS user_word (
            text TEXT PRIMARY KEY,
            count INTEGER NOT NULL DEFAULT 0,
            last_used INTEGER NOT NULL DEFAULT 0
        )",
        "CREATE TABLE IF NOT EXISTS user_code_word (
            code TEXT NOT NULL,
            text TEXT NOT NULL,
            count INTEGER NOT NULL DEFAULT 0,
            last_used INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (code, text)
        )",
        "CREATE TABLE IF NOT EXISTS user_phrase (
            code TEXT NOT NULL,
            text TEXT NOT NULL,
            count INTEGER NOT NULL DEFAULT 0,
            last_used INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (code, text)
        )",
        "CREATE TABLE IF NOT EXISTS user_hidden (
            code TEXT NOT NULL,
            text TEXT NOT NULL,
            PRIMARY KEY (code, text)
        )",
        "CREATE TABLE IF NOT EXISTS user_bigram (
            prev TEXT NOT NULL,
            next TEXT NOT NULL,
            count INTEGER NOT NULL DEFAULT 0,
            last_used INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (prev, next)
        )",
    ] {
        conn.execute(stmt, ())?;
    }
    Ok(())
}

/// 直接读取 `user.db` 的隐私数据统计（无需主词库存在）。
pub fn user_stats_at(user_path: &Path) -> Result<UserStats> {
    if !user_path.exists() {
        return Ok(UserStats::default());
    }
    let conn = Connection::open(user_path)?;
    ensure_standalone_user_tables(&conn)?;
    let count_of = |table: &str| -> Result<i64> {
        let mut stmt = conn.prepare(&format!("SELECT count(*) FROM {table}"))?;
        let mut rows = stmt.query(())?;
        let row = rows.next()?.ok_or("查不到")?;
        Ok(row.get::<_, i64>(0)?)
    };
    let file_bytes = std::fs::metadata(user_path).map(|m| m.len()).unwrap_or(0);
    Ok(UserStats {
        words: count_of("user_word")? + count_of("user_code_word")?,
        phrases: count_of("user_phrase")?,
        bigrams: count_of("user_bigram")?,
        hidden: count_of("user_hidden")?,
        file_bytes,
    })
}

/// 按范围清理 `user.db`，随后执行 `VACUUM` 物理擦除已释放页中的明文残留，并确保权限为 `0600`。
pub fn clear_user_data_at(user_path: &Path, scope: ClearScope) -> Result<usize> {
    if !user_path.exists() {
        return Ok(0);
    }
    let conn = Connection::open(user_path)?;
    ensure_standalone_user_tables(&conn)?;
    let removed = match scope {
        ClearScope::All => {
            conn.execute("DELETE FROM user_word", ())?
                + conn.execute("DELETE FROM user_code_word", ())?
                + conn.execute("DELETE FROM user_phrase", ())?
                + conn.execute("DELETE FROM user_bigram", ())?
                + conn.execute("DELETE FROM user_hidden", ())?
        }
        ClearScope::Bigrams => conn.execute("DELETE FROM user_bigram", ())?,
        ClearScope::Words => {
            conn.execute("DELETE FROM user_word", ())?
                + conn.execute("DELETE FROM user_code_word", ())?
        }
        ClearScope::Phrases => conn.execute("DELETE FROM user_phrase", ())?,
        ClearScope::Hidden => conn.execute("DELETE FROM user_hidden", ())?,
    };
    conn.execute("VACUUM", ())?;
    drop(conn);
    restrict_private_permissions(user_path);
    Ok(removed)
}

/// 手动执行陈旧记录淘汰 + 上限裁剪 + `VACUUM` 回收磁盘明文页，并收紧 `0600` 权限。
pub fn prune_user_data_at(user_path: &Path) -> Result<usize> {
    if !user_path.exists() {
        return Ok(0);
    }
    let conn = Connection::open(user_path)?;
    ensure_standalone_user_tables(&conn)?;
    let removed = prune_tables(&conn, "", now_unix_secs())?;
    conn.execute("VACUUM", ())?;
    drop(conn);
    restrict_private_permissions(user_path);
    Ok(removed)
}

/// `user.db` 跨设备备份与同步快照（可由 CLI 序列化为 JSON）
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserBackup {
    /// 快照格式版本号（当前为 1）
    pub version: u32,
    #[serde(default)]
    pub words: Vec<UserWordRow>,
    #[serde(default)]
    pub code_words: Vec<UserCodeWordRow>,
    #[serde(default)]
    pub phrases: Vec<UserPhraseRow>,
    #[serde(default)]
    pub bigrams: Vec<UserBigramRow>,
    #[serde(default)]
    pub hidden: Vec<UserHiddenRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserWordRow {
    pub text: String,
    pub count: i64,
    pub last_used: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserCodeWordRow {
    pub code: String,
    pub text: String,
    pub count: i64,
    pub last_used: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPhraseRow {
    pub code: String,
    pub text: String,
    pub count: i64,
    pub last_used: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserBigramRow {
    pub prev: String,
    pub next: String,
    pub count: i64,
    pub last_used: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserHiddenRow {
    pub code: String,
    pub text: String,
}

/// 导入结果摘要
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UserImportReport {
    pub words: usize,
    pub code_words: usize,
    pub phrases: usize,
    pub bigrams: usize,
    pub hidden: usize,
}

impl UserImportReport {
    pub fn total(self) -> usize {
        self.words + self.code_words + self.phrases + self.bigrams + self.hidden
    }
}

/// 导出 `user.db` 的全部个人学习数据（文件不存在时返回空快照）。
pub fn export_user_data_at(user_path: &Path) -> Result<UserBackup> {
    let mut backup = UserBackup {
        version: 1,
        ..UserBackup::default()
    };
    if !user_path.exists() {
        return Ok(backup);
    }
    let conn = Connection::open(user_path)?;
    ensure_standalone_user_tables(&conn)?;

    {
        let mut stmt = conn.prepare(
            "SELECT text, count, last_used FROM user_word ORDER BY count DESC, last_used DESC",
        )?;
        let mut rows = stmt.query(())?;
        while let Some(row) = rows.next()? {
            backup.words.push(UserWordRow {
                text: row.get(0)?,
                count: row.get(1)?,
                last_used: row.get(2)?,
            });
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT code, text, count, last_used FROM user_code_word ORDER BY count DESC, last_used DESC",
        )?;
        let mut rows = stmt.query(())?;
        while let Some(row) = rows.next()? {
            backup.code_words.push(UserCodeWordRow {
                code: row.get(0)?,
                text: row.get(1)?,
                count: row.get(2)?,
                last_used: row.get(3)?,
            });
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT code, text, count, last_used FROM user_phrase ORDER BY count DESC, last_used DESC",
        )?;
        let mut rows = stmt.query(())?;
        while let Some(row) = rows.next()? {
            backup.phrases.push(UserPhraseRow {
                code: row.get(0)?,
                text: row.get(1)?,
                count: row.get(2)?,
                last_used: row.get(3)?,
            });
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT prev, next, count, last_used FROM user_bigram ORDER BY count DESC, last_used DESC",
        )?;
        let mut rows = stmt.query(())?;
        while let Some(row) = rows.next()? {
            backup.bigrams.push(UserBigramRow {
                prev: row.get(0)?,
                next: row.get(1)?,
                count: row.get(2)?,
                last_used: row.get(3)?,
            });
        }
    }
    {
        let mut stmt = conn.prepare("SELECT code, text FROM user_hidden ORDER BY code, text")?;
        let mut rows = stmt.query(())?;
        while let Some(row) = rows.next()? {
            backup.hidden.push(UserHiddenRow {
                code: row.get(0)?,
                text: row.get(1)?,
            });
        }
    }
    Ok(backup)
}

/// 将备份快照导入 `user.db`：
/// - `replace = false`（默认）：智能合并，相同条目的 `count` 累加、`last_used` 取最新；
/// - `replace = true`：先清空全部现有记录再导入。
///
/// 导入完成后自动执行权限收紧（`0600`）。
pub fn import_user_data_at(
    user_path: &Path,
    backup: &UserBackup,
    replace: bool,
) -> Result<UserImportReport> {
    if backup.version != 0 && backup.version != 1 {
        return Err(format!("不支持的用户数据备份版本：{}", backup.version).into());
    }
    if let Some(dir) = user_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let conn = Connection::open(user_path)?;
    ensure_standalone_user_tables(&conn)?;

    conn.execute("BEGIN", ())?;
    let res = (|| -> Result<UserImportReport> {
        if replace {
            conn.execute("DELETE FROM user_word", ())?;
            conn.execute("DELETE FROM user_code_word", ())?;
            conn.execute("DELETE FROM user_phrase", ())?;
            conn.execute("DELETE FROM user_bigram", ())?;
            conn.execute("DELETE FROM user_hidden", ())?;
        }
        let mut report = UserImportReport::default();

        {
            let mut stmt = conn.prepare(
                "INSERT INTO user_word (text, count, last_used) VALUES (?1, ?2, ?3)
                 ON CONFLICT(text) DO UPDATE SET
                   count = count + excluded.count,
                   last_used = MAX(last_used, excluded.last_used)",
            )?;
            for row in &backup.words {
                if row.text.is_empty() || row.count <= 0 {
                    continue;
                }
                stmt.execute(rusqlite::params![row.text, row.count, row.last_used])?;
                report.words += 1;
            }
        }
        {
            let mut stmt = conn.prepare(
                "INSERT INTO user_code_word (code, text, count, last_used) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(code, text) DO UPDATE SET
                   count = count + excluded.count,
                   last_used = MAX(last_used, excluded.last_used)",
            )?;
            for row in &backup.code_words {
                if row.code.is_empty() || row.text.is_empty() || row.count <= 0 {
                    continue;
                }
                stmt.execute(rusqlite::params![
                    row.code,
                    row.text,
                    row.count,
                    row.last_used
                ])?;
                report.code_words += 1;
            }
        }
        {
            let mut stmt = conn.prepare(
                "INSERT INTO user_phrase (code, text, count, last_used) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(code, text) DO UPDATE SET
                   count = count + excluded.count,
                   last_used = MAX(last_used, excluded.last_used)",
            )?;
            for row in &backup.phrases {
                if row.code.is_empty() || row.text.is_empty() || row.count <= 0 {
                    continue;
                }
                stmt.execute(rusqlite::params![
                    row.code,
                    row.text,
                    row.count,
                    row.last_used
                ])?;
                report.phrases += 1;
            }
        }
        {
            let mut stmt = conn.prepare(
                "INSERT INTO user_bigram (prev, next, count, last_used) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(prev, next) DO UPDATE SET
                   count = count + excluded.count,
                   last_used = MAX(last_used, excluded.last_used)",
            )?;
            for row in &backup.bigrams {
                if row.prev.is_empty() || row.next.is_empty() || row.count <= 0 {
                    continue;
                }
                stmt.execute(rusqlite::params![
                    row.prev,
                    row.next,
                    row.count,
                    row.last_used
                ])?;
                report.bigrams += 1;
            }
        }
        {
            let mut stmt =
                conn.prepare("INSERT OR IGNORE INTO user_hidden (code, text) VALUES (?1, ?2)")?;
            for row in &backup.hidden {
                if row.code.is_empty() || row.text.is_empty() {
                    continue;
                }
                stmt.execute(rusqlite::params![row.code, row.text])?;
                report.hidden += 1;
            }
        }
        Ok(report)
    })();

    match res {
        Ok(report) => {
            conn.execute("COMMIT", ())?;
            drop(conn);
            restrict_private_permissions(user_path);
            Ok(report)
        }
        Err(e) => {
            let _ = conn.execute("ROLLBACK", ());
            Err(e)
        }
    }
}

/// 根据 `last_used` 计算近期动态调频加分（`count == 0` 或无时间戳时为 0）
pub(super) fn recency_bonus(now: i64, last_used: i64) -> i64 {
    if last_used <= 0 || now < last_used {
        return 0;
    }
    let age = now - last_used;
    if age <= 600 {
        RECENCY_10M
    } else if age <= 3_600 {
        RECENCY_1H
    } else if age <= 86_400 {
        RECENCY_24H
    } else {
        0
    }
}

/// `ATTACH '<用户数据文件>' AS user`。路径里的单引号要写成两个（SQL 字符串转义）
pub(super) fn attach_user(path: &Path) -> String {
    format!(
        "ATTACH '{}' AS user",
        path.to_string_lossy().replace('\'', "''")
    )
}

/// 事务内的学习操作会同步修改内存。失败时先让 SQLite 回滚，再恢复三份索引。
/// 正常上屏不复制用户词库。
struct RestoreOnRollback<'a> {
    dict: &'a Dict,
    armed: bool,
}

impl Drop for RestoreOnRollback<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let dict = self.dict;
        dict.bigrams.borrow_mut().clear();
        dict.user_words.borrow_mut().clear();
        dict.user_code_words.borrow_mut().clear();
        if let Err(err) = dict.load_bigrams().and_then(|_| dict.load_user_words()) {
            eprintln!("pliers: 回滚后重读个人词库失败：{err}");
        }
    }
}

impl Dict {
    /// 兼容不返回错误的调用方。内部学习使用 try_user_tx 传播每一笔写入的错误。
    pub fn with_user_tx(&self, f: impl FnOnce()) {
        if let Err(err) = self.try_user_tx(|| {
            f();
            Ok(())
        }) {
            eprintln!("pliers: 用户词库事务失败：{err}");
        }
    }

    pub(crate) fn try_user_tx<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        // 局部变量逆序析构，事务必须比恢复守卫先释放（包括提前返回和展开栈）。
        let mut recovery = RestoreOnRollback {
            dict: self,
            armed: false,
        };
        let tx = self.conn.unchecked_transaction()?;
        recovery.armed = true;
        let value = f()?;
        tx.commit()?;
        recovery.armed = false;
        Ok(value)
    }

    /// 批量计算 `user_word` 带来的调频加分（`min(count, USER_BOOST_CAP) * USER_BOOST + recency`），
    /// 与 [`Dict::exact`] 中的个人调频规则严格一致。
    pub fn user_boost_scores(&self, texts: &[String]) -> std::collections::HashMap<String, i64> {
        let stats = self.user_word_stats(texts);
        let now = now_unix_secs();
        stats
            .into_iter()
            .map(|(text, (count, last_used))| {
                let c = count.min(USER_BOOST_CAP);
                let rec = if c > 0 {
                    recency_bonus(now, last_used)
                } else {
                    0
                };
                (text, c * USER_BOOST + rec)
            })
            .collect()
    }

    /// 按 `(code, text)` 计算个人调频加分（优先 `user_code_word`，未命中再兼容 `user_word`）
    pub fn user_boost_score_for(&self, code: &str, text: &str) -> i64 {
        let now = now_unix_secs();
        self.lookup_user_stat(code, text)
            .map_or(0, |(count, last_used)| {
                let c = count.min(USER_BOOST_CAP);
                let rec = if c > 0 {
                    recency_bonus(now, last_used)
                } else {
                    0
                };
                c * USER_BOOST + rec
            })
    }

    /// 按 `(code, text)` 查用户选中次数（优先 `user_code_word`，未命中再兼容 `user_word`）
    pub fn boost_count_for(&self, code: &str, text: &str) -> i64 {
        self.lookup_user_stat(code, text).map_or(0, |(c, _)| c)
    }

    /// 判断 `text` 在当前输入码 `code` 下是否疑似“走错读音”：
    /// 若用户从未在 `code` 下选过 `text`，却在别的输入码下选过 `text`（例如只在 `ne` 下选过「呢」，
    /// 从未在 `ni` 下选过「呢」），则上文 bigram 不应把它跨读音顶到 `code` 的首位。
    pub fn has_only_other_code_usage(&self, code: &str, text: &str) -> bool {
        // 加载时只保留正计数，删掉最后一个编码时同时移除文字。
        self.user_code_words
            .borrow()
            .get(text)
            .is_some_and(|codes| !codes.contains_key(code))
    }

    /// 批量查 `user_word` 的 `(count, last_used)`（直接读内存缓存，零 SQL）
    fn user_word_stats(&self, texts: &[String]) -> std::collections::HashMap<String, (i64, i64)> {
        let mut out = std::collections::HashMap::new();
        if texts.is_empty() {
            return out;
        }
        let uw = self.user_words.borrow();
        for text in texts {
            if let Some(&stat) = uw.get(text) {
                out.insert(text.clone(), stat);
            }
        }
        out
    }

    /// 这批词里用户各选过多少次（`user_word` 内存缓存，O(1) 零 SQL）。英文候选靠它把"你用过的词"往前排
    pub fn boosts(&self, texts: &[String]) -> std::collections::HashMap<String, i64> {
        let mut out = std::collections::HashMap::new();
        if texts.is_empty() {
            return out;
        }
        let uw = self.user_words.borrow();
        for text in texts {
            if let Some(&(count, _)) = uw.get(text) {
                out.insert(text.clone(), count);
            }
        }
        out
    }

    /// 这个键（用户敲的原文）上，他自己拼过的句子。按用得多的排前面
    pub fn phrases(&self, code: &str, limit: usize) -> Vec<String> {
        self.query(
            "SELECT text, count FROM user.user_phrase WHERE code = ?1
             ORDER BY count DESC, last_used DESC LIMIT ?2",
            &[code.to_string().into(), (limit as i64).into()],
        )
        .into_iter()
        .map(|(text, _)| text)
        .collect()
    }

    /// 记一句"用户自己分段拼出来的话"：同一个键 + 同一句话再拼一次就加一笔
    pub fn note_phrase(&self, code: &str, text: &str) -> Result<()> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        self.conn.execute(
            "INSERT INTO user.user_phrase (code, text, count, last_used) VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(code, text) DO UPDATE SET count = count + 1, last_used = ?3",
            rusqlite::params![code, text, now],
        )?;
        Ok(())
    }

    /// 把某个键上的一句"用户自己拼的话"删掉（候选框里按 Del）。
    /// 返回是否真的删掉了一行 —— 词库（`word` 表）里的词条不动，那是导入出来的
    pub fn forget_phrase(&self, code: &str, text: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "DELETE FROM user.user_phrase WHERE code = ?1 AND text = ?2",
            rusqlite::params![code, text],
        )?;
        Ok(changed > 0)
    }

    /// 这串键上"用户删掉过"的词（候选框里按 Del）。查候选时要按它过滤
    pub fn hidden(&self, code: &str) -> Vec<String> {
        self.query(
            "SELECT text, 0 FROM user.user_hidden WHERE code = ?1",
            &[code.to_string().into()],
        )
        .into_iter()
        .map(|(text, _)| text)
        .collect()
    }

    /// 记下"这串键上别再给我这个词"（`Del` 用）。返回是不是新记的
    pub fn hide(&self, code: &str, text: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "INSERT OR IGNORE INTO user.user_hidden (code, text) VALUES (?1, ?2)",
            rusqlite::params![code, text],
        )?;
        Ok(changed > 0)
    }

    /// 清掉"我用过这个词"的偏好（`user_word` 与 `user_code_word` 里所有相关记录）。
    /// 词条本身留着 —— 词库里真有的词不该因为一次误操作就消失
    pub fn forget_boost(&self, text: &str) -> Result<bool> {
        let changed = self.try_user_tx(|| {
            let plain = self
                .conn
                .execute("DELETE FROM user.user_word WHERE text = ?1", [text])?;
            let coded = self
                .conn
                .execute("DELETE FROM user.user_code_word WHERE text = ?1", [text])?;
            Ok(plain + coded)
        })?;
        self.user_words.borrow_mut().remove(text);
        self.user_code_words.borrow_mut().remove(text);
        Ok(changed > 0)
    }

    /// 仅清掉某个读音/输入码 `code` 下对 `text` 的偏好（不误伤该词在其它读音下的词频）；
    /// 若旧版无码 `user_word` 里也存在该词（兼容老数据），一并清掉确保 Del 立即见效
    pub fn forget_boost_for(&self, code: &str, text: &str) -> Result<bool> {
        let changed = self.try_user_tx(|| {
            let coded = self.conn.execute(
                "DELETE FROM user.user_code_word WHERE code = ?1 AND text = ?2",
                rusqlite::params![code, text],
            )?;
            let plain = self
                .conn
                .execute("DELETE FROM user.user_word WHERE text = ?1", [text])?;
            Ok(coded + plain)
        })?;
        self.user_words.borrow_mut().remove(text);
        let mut by_text = self.user_code_words.borrow_mut();
        if let Some(codes) = by_text.get_mut(text) {
            codes.remove(code);
            if codes.is_empty() {
                by_text.remove(text);
            }
        }
        Ok(changed > 0)
    }

    /// 记一笔相邻词：`prev` 之后紧接着上屏了 `next`（次数 +1）
    pub fn note_bigram(&self, prev: &str, next: &str) -> Result<()> {
        if prev.is_empty() || next.is_empty() {
            return Ok(());
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        self.conn.execute(
            "INSERT INTO user.user_bigram (prev, next, count, last_used) VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(prev, next) DO UPDATE SET count = count + 1, last_used = ?3",
            rusqlite::params![prev, next, now],
        )?;
        let mut map = self.bigrams.borrow_mut();
        *map.entry(prev.to_string())
            .or_default()
            .entry(next.to_string())
            .or_insert(0) += 1;
        Ok(())
    }

    /// 上一个词是 `prev` 时，`next` 紧跟在它后面出现过几次（走内存缓存，零延迟）
    pub fn bigram_count(&self, prev: &str, next: &str) -> i64 {
        self.bigrams
            .borrow()
            .get(prev)
            .and_then(|nexts| nexts.get(next))
            .copied()
            .unwrap_or(0)
    }

    /// 上一个词是 `prev` 时，最常紧跟在它后面的词（按次数和最近使用排）
    pub fn next_words(&self, prev: &str, limit: usize) -> Vec<String> {
        if prev.is_empty() || limit == 0 {
            return Vec::new();
        }
        self.query(
            "SELECT next, count FROM user.user_bigram WHERE prev = ?1
             ORDER BY count DESC, last_used DESC LIMIT ?2",
            &[prev.to_string().into(), (limit as i64).into()],
        )
        .into_iter()
        .map(|(text, _)| text)
        .collect()
    }

    /// 忘掉一条个人 bigram 搭配（联想列表里按 Del 用）
    pub fn forget_bigram(&self, prev: &str, next: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "DELETE FROM user.user_bigram WHERE prev = ?1 AND next = ?2",
            rusqlite::params![prev, next],
        )?;
        let mut map = self.bigrams.borrow_mut();
        if let Some(nexts) = map.get_mut(prev) {
            nexts.remove(next);
            if nexts.is_empty() {
                map.remove(prev);
            }
        }
        Ok(changed > 0)
    }

    /// 用户选了某个词（无码版本，供英文词与向后兼容调用）：次数 +1
    pub fn note_used(&self, text: &str) -> Result<()> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let mut stmt = self.conn.prepare_cached(
            "INSERT INTO user.user_word (text, count, last_used) VALUES (?1, 1, ?2)
             ON CONFLICT(text) DO UPDATE SET count = count + 1, last_used = ?2",
        )?;
        stmt.execute(rusqlite::params![text, now])?;
        let mut map = self.user_words.borrow_mut();
        map.entry(text.to_string())
            .and_modify(|(c, ts)| {
                *c += 1;
                *ts = now;
            })
            .or_insert((1, now));
        Ok(())
    }

    /// 用户在指定输入码 `code`（如 `"ne"`、`"ni hao"`、`"wqiy"`）下选了某个词：
    /// 仅增加该 `(code, text)` 的个人词频，绝不污染该词的其他读音/编码
    pub fn note_used_for(&self, code: &str, text: &str) -> Result<()> {
        if code.is_empty() {
            return self.note_used(text);
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let mut stmt = self.conn.prepare_cached(
            "INSERT INTO user.user_code_word (code, text, count, last_used) VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(code, text) DO UPDATE SET count = count + 1, last_used = ?3",
        )?;
        stmt.execute(rusqlite::params![code, text, now])?;
        let mut map = self.user_code_words.borrow_mut();
        map.entry(text.to_string())
            .or_default()
            .entry(code.to_string())
            .and_modify(|(c, ts)| {
                *c += 1;
                *ts = now;
            })
            .or_insert((1, now));
        Ok(())
    }

    /// 自动淘汰陈旧一次性记录并按上限裁剪 `user_word` / `user_code_word` / `user_bigram`（保护隐私与库体积）。
    pub fn prune_stale(&self) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let removed = prune_tables(&tx, "user.", now_unix_secs())?;
        tx.commit()?;
        if removed > 0 {
            self.bigrams.borrow_mut().clear();
            self.load_bigrams()?;
            self.load_user_words()?;
        }
        Ok(removed)
    }

    /// 统计当前 `user.db` 各类个人数据条数与文件大小
    pub fn user_stats(&self) -> Result<UserStats> {
        let file_bytes = std::fs::metadata(&self.user_path)
            .map(|m| m.len())
            .unwrap_or(0);
        Ok(UserStats {
            words: self.count("user.user_word")? + self.count("user.user_code_word")?,
            phrases: self.count("user.user_phrase")?,
            bigrams: self.count("user.user_bigram")?,
            hidden: self.count("user.user_hidden")?,
            file_bytes,
        })
    }
}
