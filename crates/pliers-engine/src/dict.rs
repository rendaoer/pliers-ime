//! 词库：放在 SQLite 里（用 SQLite 读写）。
//!
//! 为什么是 SQLite 而不是一个内存里的 HashMap：
//!
//! * 词表有 **150 万行**，全塞进内存要几百 MB，而输入法大部分时间在闲着
//! * 词库、权重、用户词频都是"数据"，可以随时用 SQL 改、加、导出，不用重新编译
//! * 一次装好，多进程共享；以后要做设置界面也直接读这个库
//!
//! **词库和用户数据分成两个文件**（`pinyin.db` / `user.db`）：
//!
//! ```sql
//! -- pinyin.db：派生物，随时可以从语料重新生成、下载覆盖
//! word(scheme, code, text, weight)   -- 词库本体：'pinyin' / 'wubi' / …
//! syllable(syl)                      -- 412 个合法音节，切词用
//! meta(key, value)                   -- 词库来源 / 导入时间之类
//!
//! -- user.db：用户自己的东西，换词库/重建词库都不碰它
//! user_word(text, count, last_used)  -- 你选过多少次（调频用）
//! user_phrase(code, text, …)         -- 你自己分段拼出来的整句（记性）
//! user_hidden(code, text)            -- 你按 Del 拉黑的词
//! ```
//!
//! 分成两个文件是因为**它们的生命周期完全不一样**：词库 86 MB、是别人整理的数据、
//! `pliers fetch pinyin --force` / `pliers build pinyin` 会把它整个换掉（导入工具是直接把
//! 输出文件删了重建的）；用户数据只有几十 KB，是你自己的东西，换词库时丢一次就再也不
//! 想用了。分家之后 `pinyin.db` 随便删、随便换。
//!
//! 两个文件用 SQLite 的 `ATTACH` 连起来，
//! 所以排序还是**一条 SQL**：`... LEFT JOIN user.user_word u ON u.text = w.text
//! ORDER BY w.weight + ... DESC`。查询全都写成 `user.xxx`，主库里没有这几张表。
//!
//! **查询只有两种，而且都是精确/短前缀**，这一点很关键：SQLite（以及任何 SQL 引擎）
//! 做"按前缀扫一大片再排序"会慢到没法用 —— 实测在 20 万行上，`code LIKE 'ni%'`
//! 这种宽前缀查询要 280ms。所以切词的活交给 [`crate::pinyin`] 在内存里做，
//! 数据库这边永远只回答"这个**完整的拼音码**对应哪些词"。

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

/// **词库**的 DDL（`pinyin.db`）。导入工具（`pliers-dict`）和运行时共用同一份，免得两边写岔。
///
/// 注意是一条一条执行的：SQLite 的 `execute()` 一次只认一条语句
/// （把几条 DDL 拼成一个字符串喂进去，它只会建第一张表）
pub const DICT_SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS word (
        scheme TEXT NOT NULL,
        code   TEXT NOT NULL,
        text   TEXT NOT NULL,
        weight INTEGER NOT NULL,
        PRIMARY KEY (scheme, code, text)
    )",
    "CREATE INDEX IF NOT EXISTS idx_word_lookup ON word (scheme, code, weight DESC)",
    "CREATE TABLE IF NOT EXISTS syllable (syl TEXT PRIMARY KEY)",
    "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
];

/// **用户数据**的 DDL（`user.db`，挂在 `ATTACH` 进来的 `user` 库上，所以表名都带前缀）。
///
/// 导入工具**不碰**这几张表 —— 它只建 [`DICT_SCHEMA`]，所以新构建出来的词库里
/// 根本没有用户表（以前是有的，混在一起）
pub const USER_SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS user.user_word (
        text TEXT PRIMARY KEY,
        count INTEGER NOT NULL DEFAULT 0,
        last_used INTEGER NOT NULL DEFAULT 0
    )",
    // 按「输入码 + 词」维度记录个人词频（如 `ne`→呢 与 `ni`→呢 严格隔离，
    // 防止多音字/多码表情的高频读音跨读音污染冷门读音）
    "CREATE TABLE IF NOT EXISTS user.user_code_word (
        code      TEXT NOT NULL,
        text      TEXT NOT NULL,
        count     INTEGER NOT NULL DEFAULT 0,
        last_used INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (code, text)
    )",
    // 用户用"分段上屏"自己拼出来的句子：键是**他敲的那串原文**，
    // 下次敲同一串就直接把这句话给他。跟 user_word 分开是因为这里要带拼音（键）
    "CREATE TABLE IF NOT EXISTS user.user_phrase (
        code      TEXT NOT NULL,
        text      TEXT NOT NULL,
        count     INTEGER NOT NULL DEFAULT 0,
        last_used INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (code, text)
    )",
    // 用户在候选框里按 Del"删掉"的词：这个词/这句话以后不再出现在这串键的候选里。
    // 词库里的词条不动（那是导入出来的），所以另开一张"黑名单"。
    // 英文候选的黑名单也在这儿（`code` 固定是 `#english`）
    "CREATE TABLE IF NOT EXISTS user.user_hidden (
        code TEXT NOT NULL,
        text TEXT NOT NULL,
        PRIMARY KEY (code, text)
    )",
    // 个人 bigram：「上一个上屏的词 → 这一个」各出现过几次。
    // 候选排序时，上一个词是 prev 的话，next 命中的候选往前挪（见引擎的 rank_by_context）
    "CREATE TABLE IF NOT EXISTS user.user_bigram (
        prev      TEXT NOT NULL,
        next      TEXT NOT NULL,
        count     INTEGER NOT NULL DEFAULT 0,
        last_used INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (prev, next)
    )",
];

/// 建词库的表（幂等）。导入工具用它 —— 它只建词库那几张表
pub fn create_schema(conn: &Connection) -> Result<()> {
    for statement in DICT_SCHEMA {
        conn.execute(statement, ())?;
    }
    Ok(())
}

/// 用户每选一次词，加多少分。
/// 词频权重最大到 8000 万（导入时统一缩放到这个上限），所以这个值让"用过十次"的词
/// 能压过绝大多数常用词 —— 但也压不过「的」「你」这种顶级高频词，避免一次误选就再也翻不了身
pub const USER_BOOST: i64 = 1_000_000;
/// 用户词频最多算多少次（防止某一个词被刷到天上去）
pub const USER_BOOST_CAP: i64 = 50;
/// 近期刚用过的词的额外活跃加分（10 分钟 / 1 小时 / 24 小时衰减）。
/// 让刚选过的新词/专有名词立刻浮到常用词前面，同时一次误选仍压不过「你/是/的」等顶级高频字
pub const RECENCY_10M: i64 = 1_200_000;
pub const RECENCY_1H: i64 = 600_000;
pub const RECENCY_24H: i64 = 250_000;
/// 整句候选里，用户词频要选过**几次**才开始算。
///
/// 单个词可以选一次就往前挪；整句是"这几个音节怎么切词"的问题，
/// 一次误选（比如 `nawoxmz` 顺手点了「那我先」）不该把之后的切法带偏。
/// 选过 3 次还这样，那就是真的习惯，按用户来。
pub const SENTENCE_BOOST_AFTER: i64 = 2;
/// 整句候选查单字边时，SQL 粗排给高频单字的线性加分（远低于多字词的 [`USER_BOOST`]），
/// 防止日常高频单字（是/的/吗/了）把同音次选挤出 `EDGE_WORDS` 窗口，同时让真正常用的同音字仍能入选
const SINGLE_CHAR_SENTENCE_BOOST: i64 = 150_000;
/// `user_word` 自动保留上限（超出时优先淘汰低频且最久未用的条目，限制隐私留存规模）
pub const MAX_USER_WORDS: i64 = 5_000;
/// `user_bigram` 自动保留上限（相邻词对隐私敏感度最高，超出时淘汰低频陈旧搭配）
pub const MAX_USER_BIGRAMS: i64 = 8_000;
/// 仅出现过 1 次的记录超过 90 天未再使用则自动淘汰
pub const STALE_ONE_SHOT_SECS: i64 = 90 * 86_400;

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
/// 全拼简拼索引收录的最低词频权重（只收录高频多音节词，控制在 ~5.5 万条以内）
const ABBR_MIN_WEIGHT: i64 = 2_000;
/// 每个简拼键最多保留多少个候选词
const ABBR_PER_KEY: usize = 16;
/// `exact_cache` 每个 `(scheme, code)` 最多缓存的词条数与总键上限
const EXACT_CACHE_PER_CODE: i64 = 64;
const EXACT_CACHE_MAX_KEYS: usize = 8_192;

/// 为只读词库连接开启大内存映射与页缓存，避免频繁 `read()` 系统调用与页抖动
fn tune_read_conn(conn: &Connection, read_only: bool) {
    let _ = conn.execute_batch(
        "PRAGMA mmap_size = 268435456;
         PRAGMA cache_size = -32000;
         PRAGMA temp_store = MEMORY;",
    );
    if read_only {
        let _ = conn.execute_batch("PRAGMA query_only = ON;");
    }
}

/// 为挂接的 `user.db` 启用 WAL + `synchronous=NORMAL`，把空格上屏落盘从多次 fsync(~25ms) 降到 <0.3ms
fn tune_user_db(conn: &Connection) {
    let _ = conn.execute_batch(
        "PRAGMA user.journal_mode = WAL;
         PRAGMA user.synchronous = NORMAL;
         PRAGMA user.temp_store = MEMORY;",
    );
}

fn now_unix_secs() -> i64 {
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

fn ensure_standalone_user_tables(conn: &Connection) -> Result<()> {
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

/// 根据 `last_used` 计算近期动态调频加分（`count == 0` 或无时间戳时为 0）
fn recency_bonus(now: i64, last_used: i64) -> i64 {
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
fn attach_user(path: &Path) -> String {
    format!(
        "ATTACH '{}' AS user",
        path.to_string_lossy().replace('\'', "''")
    )
}

/// 英文候选的黑名单键（`user_hidden.code`）。
///
/// 中文候选的黑名单是"**这串键**上别再给我这个词"（`code` 就是用户敲的那串字母），
/// 英文候选却是"补全"：同一个词在 `con`/`conf`/`confi` 上都会冒出来，按字母串记等于没记。
/// 所以英文词用这个固定键，效果是"这个词以后别给我了"。`#` 不是拼音字符，不会撞车
pub const ENGLISH_HIDE_KEY: &str = "#english";

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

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
fn is_single_cjk_char(text: &str) -> bool {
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

/// 检测某个只读中文词包是否需要运行时权重封顶：
///
/// 1. 抽样前 500 行若所有词条权重完全相同且 > 5000（典型如旧版 `pliers-dict` 把无权重 `zhwiki`
///    整张表错误放大到 8000 万），自动封顶到 500，确保冷门百科词条不会碾压主词库日常词；
/// 2. 非独立主词库（不含完整单字表的纯扩展包，如 `cn-ext` / `cn-tencent`）若最大权重被误放大到
///    >= 5000 万，则封顶到 20 万，避免压过主词库核心常用词。
fn detect_pack_weight_cap(pack: &Path, conn: &Connection) -> Option<i64> {
    let sample: std::result::Result<(Option<i64>, Option<i64>, i64), _> = conn.query_row(
        "SELECT MIN(weight), MAX(weight), COUNT(*) FROM (SELECT weight FROM word LIMIT 500)",
        (),
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    );
    if let Ok((Some(min_w), Some(max_w), count)) = sample {
        if count >= 2 && min_w == max_w && max_w > 5_000 {
            return Some(500);
        }
        if max_w >= 50_000_000
            && !crate::packs::has_standalone_base_pack(std::slice::from_ref(&pack.to_path_buf()))
        {
            return Some(200_000);
        }
    }
    None
}

type ExactCache = std::collections::HashMap<(String, String), Vec<(String, i64)>>;
type UserStat = (i64, i64);
type UserCodeWords =
    std::collections::HashMap<String, std::collections::HashMap<String, UserStat>>;
type AbbrIndex = std::collections::HashMap<String, Vec<(String, i64, String)>>;
type ExactCandidateRow = (String, i64, Option<UserStat>);

/// 只读分类词包连接及运行时权重封顶
struct ExtraDb {
    conn: Connection,
    /// 非空时，该词包查出的词条基础权重会被封顶（防止无权重百科词包或旧版误放大扩展包压垮主词库常用词）
    weight_cap: Option<i64>,
}

/// 词库
pub struct Dict {
    /// 主词库连接（挂着 `user` 库）；仅用分类词包时为内存空库
    conn: Connection,
    /// 额外的只读分类词包连接（`packs/pinyin/*.db`），按需合并查询
    extra_dbs: Vec<ExtraDb>,
    /// 用户数据那个文件（`user` 库）。换词库/重建词库都不碰它
    user_path: std::path::PathBuf,
    /// 合法音节表（从库里读出来，412 个）
    syllables: Vec<String>,
    /// 出错只吼一次，别每个按键都刷屏
    complained: std::cell::Cell<bool>,
    /// 个人 bigram 缓存：prev -> (next -> count)，启动时从 user.user_bigram 读一次，
    /// 写入/删除同步更新。整句 Viterbi 内层循环查它不走 SQL（零延迟）
    bigrams: std::cell::RefCell<std::collections::HashMap<String, std::collections::HashMap<String, i64>>>,
    /// 个人词频缓存（无码兼容/英文词）：text -> (count, last_used)，启动时从 user.user_word 读一次，
    /// 写入/删除/淘汰同步更新。多词包查词与英文调频直接走内存 O(1)（零 SQL 延迟）
    user_words: std::cell::RefCell<std::collections::HashMap<String, UserStat>>,
    /// 按码隔离的个人词频缓存：code -> (text -> (count, last_used))，启动时从 user.user_code_word 读一次，
    /// 写入/删除/淘汰同步更新，杜绝多音字（如 `ne`→呢 污染 `ni`→你）与多码表情跨读音串频
    user_code_words: std::cell::RefCell<UserCodeWords>,
    /// 只读词条基础权重缓存：`(scheme, code) -> 按权重降序的 top-N 词`。
    /// 连续打字时相邻按键反复查同一批音节/词段，命中后完全跳过 SQLite（零延迟）
    exact_cache: std::cell::RefCell<ExactCache>,
    /// 全拼首字母简拼索引（懒加载）：`abbr -> Vec<(text, weight, code)>`，
    /// 首次查简拼时构建一次，双拼/码表方案完全不触发（零启动开销）
    abbr_index: std::cell::OnceCell<AbbrIndex>,
}

impl Dict {
    /// 打开词库 + 用户数据。缺表 / 缺数据都会返回明确的错误，提示去跑导入工具。
    ///
    /// `user_path` 是**用户数据那个文件**（`user.db`）：它被 `ATTACH` 进来当 `user` 库，
    /// 不存在就建一个空的。词库本身换掉（重新下载/重建）不会碰到它
    pub fn open(path: &Path, user_path: &Path) -> Result<Self> {
        if !path.exists() {
            return Err(format!(
                "词库不存在：{}\n装一份（写配置 + 下载词库）：\n  pliers --init\n\
                 也可以用你自己的词表构建：pliers build pinyin（或 pliers-dict --help）",
                path.display(),
            )
            .into());
        }
        if let Some(dir) = user_path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("建不了目录 {}：{e}", dir.display()))?;
        }
        // `ATTACH` 是标准 SQLite 语法，直接认 `user.xxx` 这种跨库写法
        let conn = Connection::open(path)?;
        tune_read_conn(&conn, false);
        // 用户数据那个文件挂成 `user` 库（文件不存在的话 SQLite 会建一个）
        conn.execute(&attach_user(user_path), ())
            .map_err(|e| format!("挂不上用户数据 {}：{e}", user_path.display()))?;
        tune_user_db(&conn);
        // 顺手补一下表结构：全是 CREATE TABLE IF NOT EXISTS，成本可以忽略，
        // 但老库（新加的表）就不用重新导入了 —— 加新表时省事
        create_schema(&conn)?;
        for statement in USER_SCHEMA {
            conn.execute(statement, ())?;
        }
        restrict_private_permissions(user_path);
        let mut dict = Self {
            conn,
            extra_dbs: Vec::new(),
            user_path: user_path.to_path_buf(),
            syllables: Vec::new(),
            complained: std::cell::Cell::new(false),
            bigrams: std::cell::RefCell::new(std::collections::HashMap::new()),
            user_words: std::cell::RefCell::new(std::collections::HashMap::new()),
            user_code_words: std::cell::RefCell::new(std::collections::HashMap::new()),
            exact_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
            abbr_index: std::cell::OnceCell::new(),
        };
        dict.migrate_legacy_user_tables()?;
        let _ = dict.prune_stale();
        dict.syllables = dict.load_syllables()?;
        if dict.syllables.is_empty() {
            return Err(format!(
                "词库里没有音节表（syllable 表是空的）：{}\n重新导入一次吧",
                path.display()
            )
            .into());
        }
        dict.load_bigrams()?;
        dict.load_user_words()?;
        let _ = dict.migrate_polyphone_user_words();
        Ok(dict)
    }

    /// 只挂载用户数据文件（主库为空内存库）：给纯内联/纯文本自定义码表方案使用，
    /// 无需下载任何 `.db` 词库即可运行，同时照常支持用户调频、自造句与黑名单。
    pub fn open_user_only(user_path: &Path) -> Result<Self> {
        if let Some(dir) = user_path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("建不了目录 {}：{e}", dir.display()))?;
        }
        let conn = Connection::open_in_memory()?;
        conn.execute(&attach_user(user_path), ())
            .map_err(|e| format!("挂不上用户数据 {}：{e}", user_path.display()))?;
        tune_user_db(&conn);
        create_schema(&conn)?;
        for statement in USER_SCHEMA {
            conn.execute(statement, ())?;
        }
        restrict_private_permissions(user_path);
        let syllables: Vec<String> = crate::pinyin::SYLLABLES
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let dict = Self {
            conn,
            extra_dbs: Vec::new(),
            user_path: user_path.to_path_buf(),
            syllables,
            complained: std::cell::Cell::new(false),
            bigrams: std::cell::RefCell::new(std::collections::HashMap::new()),
            user_words: std::cell::RefCell::new(std::collections::HashMap::new()),
            user_code_words: std::cell::RefCell::new(std::collections::HashMap::new()),
            exact_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
            abbr_index: std::cell::OnceCell::new(),
        };
        let _ = dict.prune_stale();
        dict.load_bigrams()?;
        dict.load_user_words()?;
        Ok(dict)
    }

    /// 打开主词库（可选）+ 多个只读分类词包（`packs/pinyin/*.db`）+ 用户数据文件。
    ///
    /// * `primary` 为 `Some(p)` 且存在时作为主库打开；否则主库为内存空库，完全由 `packs` 供词；
    /// * 每个分类词包以只读模式打开，互不阻塞，支持随时增删启停而无需重建整库。
    pub fn open_with_packs(
        primary: Option<&Path>,
        packs: &[std::path::PathBuf],
        user_path: &Path,
    ) -> Result<Self> {
        let mut dict = match primary {
            Some(p) if p.exists() => Self::open(p, user_path)?,
            _ => {
                if packs.iter().all(|p| !p.exists()) {
                    return Err(
                        "找不到任何可用的拼音词库或分类词包\n\
                         运行 `pliers init` 选择下载，或 `pliers dict install cn-base`"
                            .into(),
                    );
                }
                Self::open_user_only(user_path)?
            }
        };
        let mut syl_set: std::collections::BTreeSet<String> =
            dict.syllables.iter().cloned().collect();
        for pack in packs {
            if !pack.exists() {
                continue;
            }
            let conn = Connection::open_with_flags(
                pack,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|e| format!("打不开词包 {}：{e}", pack.display()))?;
            tune_read_conn(&conn, true);
            if let Ok(mut stmt) = conn.prepare("SELECT syl FROM syllable")
                && let Ok(mut rows) = stmt.query(())
            {
                while let Ok(Some(row)) = rows.next() {
                    if let Ok(syl) = row.get::<_, String>(0) {
                        syl_set.insert(syl);
                    }
                }
            }
            let weight_cap = detect_pack_weight_cap(pack, &conn);
            dict.extra_dbs.push(ExtraDb { conn, weight_cap });
        }
        if !syl_set.is_empty() {
            dict.syllables = syl_set.into_iter().collect();
        }
        let _ = dict.migrate_polyphone_user_words();
        Ok(dict)
    }

    /// 用户数据那个文件在哪（`pliers status` 报给用户看）
    pub fn user_path(&self) -> &Path {
        &self.user_path
    }

    /// 老布局的用户数据（三张表混在词库里）搬到 `user.db` 去。
    ///
    /// 这是**一次性**升级：以前用户数据和词库在同一个文件里，分家之后得把原来那些
    /// `user_word` / `user_phrase` / `user_hidden` 搬过来，不然"选过的词、自己拼的句子、
    /// 拉黑的词"就全丢了。只在"词库里有、用户库里还没有"的时候搬（搬完自然就不再触发），
    /// 两边都有的话不动手 —— 不替用户做合并这种决定
    fn migrate_legacy_user_tables(&self) -> Result<()> {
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
    fn has_legacy_user_tables(&self) -> Result<bool> {
        let mut stmt = self.conn.prepare(
            "SELECT name FROM main.sqlite_master WHERE type = 'table' AND name = 'user_word'",
        )?;
        let mut rows = stmt.query(())?;
        Ok(rows.next()?.is_some())
    }

    /// 数一张表有多少行（`user.xxx` 这种带库名的也认）
    fn count(&self, table: &str) -> Result<i64> {
        let mut stmt =
            self.conn.prepare(&format!("SELECT count(*) FROM {table}"))?;
        let mut rows = stmt.query(())?;
        let row = rows.next()?.ok_or("查不到")?;
        Ok(row.get::<_, i64>(0)?)
    }

    /// 合法音节表（切词用）
    pub fn syllables(&self) -> &[String] {
        &self.syllables
    }

    fn load_syllables(&self) -> Result<Vec<String>> {
        let mut stmt =
            self.conn.prepare("SELECT syl FROM syllable ORDER BY syl")?;
        let mut rows = stmt.query(())?;
        let mut out = Vec::with_capacity(512);
        while let Some(row) = rows.next()? {
            out.push(row.get::<_, String>(0)?);
        }
        Ok(out)
    }

    fn load_bigrams(&self) -> Result<()> {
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

    fn load_user_words(&self) -> Result<()> {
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
                    map.entry(code).or_default().insert(text, (count, last_used));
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
    fn migrate_polyphone_user_words(&self) -> Result<()> {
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

    /// 按 `(code, text)` 查个人词频 `(count, last_used)`：
    /// 优先命中按码隔离的 `user_code_word`，未命中且非纯符号/表情时再回退兼容无码 `user_word`
    fn lookup_user_stat(&self, code: &str, text: &str) -> Option<(i64, i64)> {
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
                    let rec = if c > 0 { recency_bonus(now, last_used) } else { 0 };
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

    /// 把一轮上屏触发的多笔 `user.db` 写入合并进单个事务，避免多次落盘开销
    pub fn with_user_tx<F>(&self, f: F)
    where
        F: FnOnce(),
    {
        if self.conn.execute("BEGIN", ()).is_ok() {
            f();
            if self.conn.execute("COMMIT", ()).is_err() {
                let _ = self.conn.execute("ROLLBACK", ());
            }
        } else {
            f();
        }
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
    fn collect_exact_weights(
        &self,
        scheme: &str,
        code: &str,
        per_db: i64,
    ) -> Vec<(String, i64)> {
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

    /// 批量计算 `user_word` 带来的调频加分（`min(count, USER_BOOST_CAP) * USER_BOOST + recency`），
    /// 与 [`Dict::exact`] 中的个人调频规则严格一致。
    pub fn user_boost_scores(&self, texts: &[String]) -> std::collections::HashMap<String, i64> {
        let stats = self.user_word_stats(texts);
        let now = now_unix_secs();
        stats
            .into_iter()
            .map(|(text, (count, last_used))| {
                let c = count.min(USER_BOOST_CAP);
                let rec = if c > 0 { recency_bonus(now, last_used) } else { 0 };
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
                let rec = if c > 0 { recency_bonus(now, last_used) } else { 0 };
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
        let by_code = self.user_code_words.borrow();
        if by_code
            .get(code)
            .and_then(|m| m.get(text))
            .is_some_and(|&(c, _)| c > 0)
        {
            return false;
        }
        by_code
            .iter()
            .any(|(other, m)| other != code && m.get(text).is_some_and(|&(c, _)| c > 0))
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
                (text, weight.saturating_add(excess.saturating_mul(USER_BOOST)))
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

    fn query(&self, sql: &str, params: &[rusqlite::types::Value]) -> Vec<(String, i64)> {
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

    fn try_query(&self, sql: &str, params: &[rusqlite::types::Value]) -> Result<Vec<(String, i64)>> {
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
        let changed = self.conn.execute(
            "DELETE FROM user.user_word WHERE text = ?1",
            rusqlite::params![text],
        )? + self.conn.execute(
            "DELETE FROM user.user_code_word WHERE text = ?1",
            rusqlite::params![text],
        )?;
        self.user_words.borrow_mut().remove(text);
        let mut by_code = self.user_code_words.borrow_mut();
        by_code.retain(|_, entries| {
            entries.remove(text);
            !entries.is_empty()
        });
        Ok(changed > 0)
    }

    /// 仅清掉某个读音/输入码 `code` 下对 `text` 的偏好（不误伤该词在其它读音下的词频）；
    /// 若旧版无码 `user_word` 里也存在该词（兼容老数据），一并清掉确保 Del 立即见效
    pub fn forget_boost_for(&self, code: &str, text: &str) -> Result<bool> {
        let mut changed = self.conn.execute(
            "DELETE FROM user.user_code_word WHERE code = ?1 AND text = ?2",
            rusqlite::params![code, text],
        )?;
        let mut by_code = self.user_code_words.borrow_mut();
        if let Some(entries) = by_code.get_mut(code) {
            entries.remove(text);
            if entries.is_empty() {
                by_code.remove(code);
            }
        }
        drop(by_code);

        if self.user_words.borrow().contains_key(text) {
            changed += self.conn.execute(
                "DELETE FROM user.user_word WHERE text = ?1",
                rusqlite::params![text],
            )?;
            self.user_words.borrow_mut().remove(text);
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
        map.entry(code.to_string())
            .or_default()
            .entry(text.to_string())
            .and_modify(|(c, ts)| {
                *c += 1;
                *ts = now;
            })
            .or_insert((1, now));
        Ok(())
    }

    /// 自动淘汰陈旧一次性记录并按上限裁剪 `user_word` / `user_code_word` / `user_bigram`（保护隐私与库体积）。
    pub fn prune_stale(&self) -> Result<usize> {
        let removed = prune_tables(&self.conn, "user.", now_unix_secs())?;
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
        let mut stmt =
            self.conn.prepare("SELECT value FROM meta WHERE key = ?1").ok()?;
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
        let mut stmt =
            self.conn.prepare(
                "SELECT scheme, count(*) FROM word GROUP BY scheme ORDER BY count(*) DESC",
            )?;
        let mut rows = stmt.query(())?;
        while let Some(row) = rows.next()? {
            schemes.push((row.get::<_, String>(0)?, row.get::<_, i64>(1)?));
        }
        Ok(schemes)
    }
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::testing::sample_dict;
    use super::*;

    /// 只关心词，不关心分数
    fn words(rows: Vec<(String, i64)>) -> Vec<String> {
        rows.into_iter().map(|(text, _)| text).collect()
    }

    /// 每个测试一个干净的临时目录
    fn temp_dir(tag: &str) -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pliers-dict-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 目录要活到进程结束：SQLite 随时可能回写 -wal / -shm
        super::testing::keep_dir(dir.clone());
        dir
    }

    #[test]
    fn 查得到就按权重排() {
        let dict = sample_dict();
        assert_eq!(words(dict.exact("pinyin", "ni", 3)), ["你", "尼", "泥"]);
        // 词库里 ni 的字挺多，限 9 就该给满 9 个
        assert_eq!(words(dict.exact("pinyin", "ni", 9)).len(), 9);
        assert_eq!(words(dict.exact("pinyin", "ni hao", 9)), ["你好", "妮好"]);
    }

    #[test]
    fn 查不到就是空的() {
        let dict = sample_dict();
        assert!(dict.exact("pinyin", "zhong guo", 9).is_empty());
        assert!(dict.exact("wubi", "ni", 9).is_empty()); // 方案也要对上
    }

    #[test]
    fn 音节表读得出来() {
        let dict = sample_dict();
        let syllables = dict.syllables();
        assert!(syllables.len() > 400, "音节表有 {} 个？", syllables.len());
        assert!(syllables.contains(&"ni".to_string()));
        assert!(syllables.contains(&"zhuang".to_string()));
    }

    #[test]
    fn 用户选过的词会往前排() {
        let dict = sample_dict();
        assert_eq!(words(dict.exact("pinyin", "ni", 3)), ["你", "尼", "泥"]);
        // 连选三次「泥」：7000 + 300 万 > 你的 234 万，它该窜到最前面
        for _ in 0..3 {
            dict.note_used("泥").unwrap();
        }
        assert_eq!(words(dict.exact("pinyin", "ni", 3))[0], "泥");
    }

    #[test]
    fn 分段拼出来的句子记得住() {
        let dict = sample_dict();
        assert!(dict.phrases("nihaoma", 9).is_empty(), "还没拼过呢");
        dict.note_phrase("nihaoma", "你好吗").unwrap();
        dict.note_phrase("nihaoma", "你号码").unwrap();
        dict.note_phrase("nihaoma", "你好吗").unwrap();
        // 同一个键下按用的次数排：拼过两次的「你好吗」在前
        assert_eq!(dict.phrases("nihaoma", 9), ["你好吗", "你号码"]);
        // 换个键就查不到（键是用户敲的原样那串）
        assert!(dict.phrases("nihao", 9).is_empty());
    }

    #[test]
    fn 能把拼过的句子和偏好忘掉() {
        let dict = sample_dict();
        dict.note_phrase("nihaoma", "你好马").unwrap();
        assert_eq!(dict.phrases("nihaoma", 9), ["你好马"]);
        assert!(dict.forget_phrase("nihaoma", "你好马").unwrap());
        assert!(dict.phrases("nihaoma", 9).is_empty(), "删掉就该查不到了");
        // 再删一次：没这行，返回 false
        assert!(!dict.forget_phrase("nihaoma", "你好马").unwrap());

        // 偏好（user_word）也是：清了之后词还在，只是不再被顶到前面
        dict.note_used("泥").unwrap();
        assert!(dict.forget_boost("泥").unwrap());
        assert!(!dict.forget_boost("泥").unwrap(), "第二次就没得清了");
        assert_eq!(words(dict.exact("pinyin", "ni", 3)), ["你", "尼", "泥"]);
    }

    #[test]
    fn 删掉的词记进黑名单() {
        let dict = sample_dict();
        assert!(dict.hidden("nihaoma").is_empty());
        assert!(dict.hide("nihaoma", "你好马").unwrap());
        assert!(!dict.hide("nihaoma", "你好马").unwrap(), "第二次就没得记了");
        assert_eq!(dict.hidden("nihaoma"), ["你好马"]);
        // 只对"这串键"生效，别的键不受影响
        assert!(dict.hidden("nihao").is_empty());
    }

    #[test]
    fn 用户词频存在单独的表里() {
        let dict = sample_dict();
        dict.note_used("你好").unwrap();
        dict.note_used("你好").unwrap();
        // 重新打开词库，用户数据还在（词库本身是只读的派生物）
        assert_eq!(
            words(dict.exact("pinyin", "ni hao", 9))[0],
            "你好",
            "选过两次的词该稳居第一"
        );
    }

    #[test]
    fn 前缀查得到() {
        let dict = sample_dict();
        let hits = words(dict.prefix("pinyin", "ni", 20));
        assert!(hits.contains(&"你好".to_string()), "{hits:?}");
        assert!(hits.contains(&"你".to_string()), "{hits:?}");

        // 半截音节：拿 `ni ha` 去搜，`ni hao` 里的词也得出来
        let hits = words(dict.prefix("pinyin", "ni ha", 9));
        assert!(hits.contains(&"你好".to_string()), "{hits:?}");
        assert!(hits.contains(&"你哈".to_string()), "{hits:?}");
    }

    // ---- 词库和用户数据分成两个文件 ----------------------------------------

    /// 造一个临时的库文件（`legacy = true` 时按**老布局**把用户表也建在里面）
    fn make_dict(path: &Path, legacy: bool) {
        let conn = Connection::open(path).unwrap();
        create_schema(&conn).unwrap();
        if legacy {
            // 老版本的 DDL：三张用户表就建在词库这个文件里
            for statement in [
                "CREATE TABLE user_word (
                    text TEXT PRIMARY KEY,
                    count INTEGER NOT NULL DEFAULT 0,
                    last_used INTEGER NOT NULL DEFAULT 0
                )",
                "CREATE TABLE user_phrase (
                    code TEXT NOT NULL, text TEXT NOT NULL,
                    count INTEGER NOT NULL DEFAULT 0, last_used INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (code, text)
                )",
                "CREATE TABLE user_hidden (code TEXT NOT NULL, text TEXT NOT NULL,
                    PRIMARY KEY (code, text))",
            ] {
                conn.execute(statement, ()).unwrap();
            }
            conn.execute(
                "INSERT INTO user_word (text, count) VALUES ('泥', 3),
                        ('你好马', 5)",
                (),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO user_phrase (code, text, count) VALUES ('nihaoma', '你好马', 2)",
                (),
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO word (scheme, code, text, weight)
             VALUES ('pinyin', 'ni', '泥', 7000), ('pinyin', 'ni', '你', 2345870)",
            (),
        )
        .unwrap();
        for syllable in ["ni", "hao", "ma"] {
            conn.execute(
                "INSERT INTO syllable (syl) VALUES (?1)",
                rusqlite::params![syllable],
            )
            .unwrap();
        }
    }

    /// 单独打开一个文件数行数（不 attach 任何东西）。表不存在就返回 Err
    fn rows_in(path: &Path, sql: &str) -> Result<i64> {
        let conn = Connection::open(path)?;
        let mut stmt = conn.prepare(sql)?;
        let mut rows = stmt.query(())?;
        let row = rows.next()?.ok_or("查不到")?;
        Ok(row.get::<_, i64>(0)?)
    }

    #[test]
    fn 用户数据写在另一个文件里() {
        let dir = temp_dir("split");
        let dict_path = dir.join("pinyin.db");
        let user_path = dir.join("user.db");
        make_dict(&dict_path, false);

        {
            let dict = Dict::open(&dict_path, &user_path).unwrap();
            // 三次：一次（+100 万）还压不过「你」的 234 万
            for _ in 0..3 {
                dict.note_used("泥").unwrap();
            }
            dict.note_phrase("nihaoma", "你好马").unwrap();
            dict.hide("nihaoma", "你好马").unwrap();
            assert_eq!(dict.user_path(), user_path, "报出来的路径该是 user.db");
            assert_eq!(dict.boosts(&["泥".to_string()]).get("泥"), Some(&3));
        }

        // 词库那个文件里**没有**用户表
        assert!(
            rows_in(&dict_path, "SELECT count(*) FROM user_word").is_err(),
            "词库里不该再有 user_word 表"
        );
        // 用户数据在自己的文件里
        assert_eq!(
            rows_in(&user_path, "SELECT count(*) FROM user_word").unwrap(),
            1
        );
        assert_eq!(
            rows_in(&user_path, "SELECT count(*) FROM user_phrase").unwrap(),
            1
        );
        assert_eq!(
            rows_in(&user_path, "SELECT count(*) FROM user_hidden").unwrap(),
            1
        );

        // 重新打开：用户数据还在，而且照样参与排序 / 过滤
        let dict = Dict::open(&dict_path, &user_path).unwrap();
        assert_eq!(
            words(dict.exact("pinyin", "ni", 2))[0],
            "泥",
            "选过的排前面"
        );
        assert_eq!(dict.phrases("nihaoma", 9), ["你好马"]);
        assert_eq!(dict.hidden("nihaoma"), ["你好马"]);
    }

    #[test]
    fn 换掉词库也不丢用户数据() {
        let dir = temp_dir("swap");
        let dict_path = dir.join("pinyin.db");
        let user_path = dir.join("user.db");
        make_dict(&dict_path, false);
        {
            let dict = Dict::open(&dict_path, &user_path).unwrap();
            for _ in 0..3 {
                dict.note_used("泥").unwrap();
            }
        }

        // 模拟 pliers build pinyin / fetch --force：把词库文件删了重建一份新的
        std::fs::remove_file(&dict_path).unwrap();
        make_dict(&dict_path, false);

        let dict = Dict::open(&dict_path, &user_path).unwrap();
        assert_eq!(
            rows_in(&user_path, "SELECT count(*) FROM user_word").unwrap(),
            1,
            "用户数据该在 user.db 里活着"
        );
        assert_eq!(words(dict.exact("pinyin", "ni", 2))[0], "泥", "偏好也还在");
    }

    #[test]
    fn 老布局的用户数据会搬到新文件() {
        // 以前用户表和词库混在一个文件里：升级之后得把原来那些数据搬过来，
        // 不然"选过的词、自己拼的句子"就丢了
        let dir = temp_dir("legacy");
        let dict_path = dir.join("pinyin.db");
        let user_path = dir.join("user.db");
        make_dict(&dict_path, true);

        let dict = Dict::open(&dict_path, &user_path).unwrap();
        assert_eq!(
            words(dict.exact("pinyin", "ni", 2))[0],
            "泥",
            "搬过来的偏好生效"
        );
        assert_eq!(dict.phrases("nihaoma", 9), ["你好马"]);
        assert_eq!(
            rows_in(&user_path, "SELECT count(*) FROM user_word").unwrap(),
            2,
            "两行都搬过来了"
        );

        // 搬完之后不再重复搬：往用户库里加一行，再开一次还是 2+1 行
        {
            let dict = Dict::open(&dict_path, &user_path).unwrap();
            dict.note_used("你").unwrap();
        }
        let dict = Dict::open(&dict_path, &user_path).unwrap();
        assert_eq!(
            rows_in(&user_path, "SELECT count(*) FROM user_word").unwrap(),
            3
        );
        assert_eq!(words(dict.exact("pinyin", "ni", 2)).len(), 2);
    }

    #[test]
    fn 统计优先读导入时写下的_meta() {
        let dict = sample_dict();
        // 真库导入时会把总数写进 meta（100 万行上 count(*) 要 4 秒多）。
        // 这里故意写一组跟真实行数对不上的数：stats 该信 meta，而不是去扫表
        for (key, value) in [
            ("words", "999"),
            ("singles", "9"),
            ("schemes", "pinyin=999\twubi=1"),
        ] {
            dict.conn.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
                rusqlite::params![key, value],
            )
            .unwrap();
        }
        let stats = dict.stats().unwrap();
        assert_eq!(stats.words, 999);
        assert_eq!(stats.singles, 9);
        assert_eq!(stats.phrasal, 990, "phrasal = words - singles");
        assert_eq!(
            stats.schemes,
            vec![("pinyin".to_string(), 999), ("wubi".to_string(), 1)]
        );
    }

    #[test]
    fn 缺词库时报错要说人话() {
        let message = match Dict::open(
            Path::new("/nonexistent/pliers.db"),
            Path::new("/nonexistent/user.db"),
        ) {
            Ok(_) => panic!("不该打开成功"),
            Err(e) => e.to_string(),
        };
        assert!(message.contains("词库不存在"), "{message}");
        assert!(
            message.contains("pliers-dict"),
            "错误信息里该告诉用户怎么导入：{message}"
        );
    }

    #[test]
    fn 个人bigram跨重启持久化并可遗忘() {
        let dir = temp_dir("bigram");
        let dict_path = dir.join("pinyin.db");
        let user_path = dir.join("user.db");
        make_dict(&dict_path, false);

        {
            let dict = Dict::open(&dict_path, &user_path).unwrap();
            dict.note_bigram("你", "好").unwrap();
            dict.note_bigram("你", "号").unwrap();
            dict.note_bigram("你", "号").unwrap();
            assert_eq!(dict.bigram_count("你", "号"), 2);
            assert_eq!(dict.bigram_count("你", "好"), 1);
            assert_eq!(dict.next_words("你", 5), ["号", "好"]);
        }

        let dict = Dict::open(&dict_path, &user_path).unwrap();
        assert_eq!(dict.bigram_count("你", "号"), 2, "重开后缓存要恢复");
        assert_eq!(dict.next_words("你", 5), ["号", "好"]);

        assert!(dict.forget_bigram("你", "号").unwrap());
        assert!(!dict.forget_bigram("你", "号").unwrap());
        assert_eq!(dict.bigram_count("你", "号"), 0);
        assert_eq!(dict.next_words("你", 5), ["好"]);
    }

    #[test]
    fn 近期活跃调频按时间衰减() {
        let dict = sample_dict();
        // 「好」(925k) 原高于「号」(500k)：
        // 把「好」设为 3 天前选过 1 次（无近期加分），把「号」设为刚刚选过 1 次（有 10 分钟内加分）
        let old_ts = now_unix_secs() - 3 * 86_400;
        let now_ts = now_unix_secs();
        dict.conn
            .execute(
                "INSERT INTO user.user_word (text, count, last_used) VALUES ('好', 1, ?1), ('号', 1, ?2)",
                rusqlite::params![old_ts, now_ts],
            )
            .unwrap();
        let rows = dict.exact("pinyin", "hao", 3);
        assert_eq!(
            rows[0].0, "号",
            "刚选过的「号」应借近期活跃加分排在三天前选过的「好」前面：{rows:?}"
        );
    }

    #[test]
    fn 用户库权限自动收紧为0600且支持淘汰与清理() {
        let dir = temp_dir("privacy");
        let dict_path = dir.join("pinyin.db");
        let user_path = dir.join("user.db");
        make_dict(&dict_path, false);

        {
            let dict = Dict::open(&dict_path, &user_path).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&user_path).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "新建 user.db 权限应为 0600，实际 {:04o}", mode);
            }
            dict.note_used("你好").unwrap();
            dict.note_bigram("你", "好").unwrap();
            dict.note_phrase("nihaoma", "你好吗").unwrap();
            dict.hide("nihaoma", "你号码").unwrap();

            // 塞一条 120 天前的一次性陈旧记录，验证自动淘汰
            let stale_ts = now_unix_secs() - 120 * 86_400;
            dict.conn
                .execute(
                    "INSERT INTO user.user_word (text, count, last_used) VALUES ('陈旧词', 1, ?1)",
                    rusqlite::params![stale_ts],
                )
                .unwrap();
            dict.conn
                .execute(
                    "INSERT INTO user.user_bigram (prev, next, count, last_used) VALUES ('陈', '旧', 1, ?1)",
                    rusqlite::params![stale_ts],
                )
                .unwrap();
            let pruned = dict.prune_stale().unwrap();
            assert_eq!(pruned, 2, "120 天前的一次性记录应被淘汰");
            let stats = dict.user_stats().unwrap();
            assert_eq!(stats.words, 1);
            assert_eq!(stats.bigrams, 1);
            assert_eq!(stats.phrases, 1);
            assert_eq!(stats.hidden, 1);
        }

        // 单独清 bigrams 后不影响 words/phrases，且 VACUUM 后权限仍为 0600
        let cleared_bi = clear_user_data_at(&user_path, ClearScope::Bigrams).unwrap();
        assert_eq!(cleared_bi, 1);
        let after_bi = user_stats_at(&user_path).unwrap();
        assert_eq!(after_bi.bigrams, 0);
        assert_eq!(after_bi.words, 1);

        // 全部清空
        let cleared_all = clear_user_data_at(&user_path, ClearScope::All).unwrap();
        assert_eq!(cleared_all, 3);
        let after_all = user_stats_at(&user_path).unwrap();
        assert_eq!(
            (after_all.words, after_all.bigrams, after_all.phrases, after_all.hidden),
            (0, 0, 0, 0)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&user_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn 多个分类中文词包可独立挂载并合并查词与调频() {
        let dir = temp_dir("multipack");
        let packs_dir = dir.join("packs");
        let user_path = dir.join("user.db");

        let p1 = dir.join("base.txt");
        std::fs::write(&p1, "你\tni\t2000000\n好\thao\t1000000\n你好\tni hao\t3000000\n").unwrap();
        let p2 = dir.join("ext.txt");
        std::fs::write(&p2, "钳子\tqian zi\t50000\n你好\tni hao\t500\n").unwrap();

        let (db1, _) = crate::packs::import_pinyin_pack(&packs_dir, "cn-base", &[p1]).unwrap();
        let (db2, _) = crate::packs::import_pinyin_pack(&packs_dir, "cn-ext", &[p2]).unwrap();

        // 无需整库 pinyin.db，直接挂载两个分类词包即可查词、算整句和记用户调频
        let dict = Dict::open_with_packs(None, &[db1, db2], &user_path).unwrap();
        assert_eq!(dict.exact("pinyin", "ni hao", 5)[0], ("你好".into(), 3_000_000));
        assert_eq!(dict.exact("pinyin", "qian zi", 5)[0].0, "钳子");
        dict.note_used("钳子").unwrap();
        assert!(dict.exact("pinyin", "qian zi", 5)[0].1 > 1_000_000);
        assert_eq!(dict.stats().unwrap().words, 5);
    }

    #[test]
    fn 无权重八千万百科词包运行时自动封顶不压垮常用词() {
        let dir = temp_dir("flat-wiki-cap");
        let packs_dir = dir.join("packs");
        let user_path = dir.join("user.db");

        // 模拟主词库（正常有区分权重）
        let base_src = dir.join("base.txt");
        std::fs::write(
            &base_src,
            "的\tde\t80000000\n不是\tbu shi\t1080000\n时候\tshi hou\t900000\n",
        )
        .unwrap();
        let (base_db, _) =
            crate::packs::import_pinyin_pack(&packs_dir, "cn-wanxiang", &[base_src]).unwrap();

        // 模拟旧版 Release 里被错误放大到 8000 万的无权重 zhwiki 词包
        let wiki_db = crate::packs::pack_path(&packs_dir, crate::packs::PackKind::Pinyin, "cn-zhwiki");
        {
            let conn = Connection::open(&wiki_db).unwrap();
            create_schema(&conn).unwrap();
            conn.execute(
                "INSERT INTO word (scheme, code, text, weight) VALUES ('pinyin', 'bu shi', '卜筮', 80000000)",
                (),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO word (scheme, code, text, weight) VALUES ('pinyin', 'shi hou', '视后', 80000000)",
                (),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO word (scheme, code, text, weight) VALUES ('pinyin', 'ya li shan da', '亚历山大', 80000000)",
                (),
            )
            .unwrap();
        }

        let dict = Dict::open_with_packs(None, &[base_db, wiki_db], &user_path).unwrap();
        // 常用词不被百科冷门词压倒
        assert_eq!(dict.exact("pinyin", "bu shi", 5)[0].0, "不是");
        assert_eq!(dict.exact("pinyin", "shi hou", 5)[0].0, "时候");
        // 百科独有专有名词依然查得到，且权重温和封顶为 500
        assert_eq!(
            dict.exact("pinyin", "ya li shan da", 5),
            vec![("亚历山大".to_string(), 500)]
        );
    }

    #[test]
    fn 简拼索引能查到高频词且支持个人调频() {
        let dict = sample_dict();
        assert_eq!(words(dict.abbreviations("nh", 5)), ["你好"]);
        assert_eq!(words(dict.abbreviations("bn", 5)), ["不能"]);
        assert_eq!(words(dict.abbreviations("sj", 5)), ["时间"]);
        assert!(dict.abbreviations("n", 5).is_empty(), "单字母不走简拼");
        assert!(dict.abbreviations("zzzz", 5).is_empty());
    }

    #[test]
    fn 按码隔离多音字调频且老库多音字自动迁移() {
        let dir = temp_dir("polyphone-isolation");
        let dict_path = dir.join("pinyin.db");
        let user_path = dir.join("user.db");
        {
            let conn = Connection::open(&dict_path).unwrap();
            create_schema(&conn).unwrap();
            for (code, text, weight) in [
                ("ne", "呢", 1_365_343),
                ("ni", "你", 2_563_537),
                ("ni", "呢", 881),
                ("ni", "泥", 7_000),
                ("de", "的", 80_000_000),
                ("di", "地", 610_459),
                ("di", "的", 712),
                ("zan", "赞", 66_000),
                ("zan", "👍", 4_600),
                ("bang", "帮", 200_000),
                ("bang", "👍", 4_500),
            ] {
                conn.execute(
                    "INSERT INTO word (scheme, code, text, weight) VALUES ('pinyin', ?1, ?2, ?3)",
                    rusqlite::params![code, text, weight],
                )
                .unwrap();
            }
            for syl in ["ne", "ni", "de", "di", "zan", "bang"] {
                conn.execute("INSERT INTO syllable (syl) VALUES (?1)", [syl])
                    .unwrap();
            }
        }
        // 模拟老版本 user.db：多音字「呢/的」与表情「👍」都存在无码 user_word 中
        {
            let uconn = Connection::open(&user_path).unwrap();
            ensure_standalone_user_tables(&uconn).unwrap();
            uconn
                .execute(
                    "INSERT INTO user_word (text, count, last_used)
                     VALUES ('呢', 10, 0), ('的', 80, 0), ('👍', 3, 0)",
                    (),
                )
                .unwrap();
        }

        // 首次打开即自动把多音字迁到主读音 user_code_word、清理无码表情
        let dict = Dict::open(&dict_path, &user_path).unwrap();
        assert_eq!(words(dict.exact("pinyin", "ni", 3))[0], "你");
        assert_eq!(words(dict.exact("pinyin", "di", 3))[0], "地");
        assert_eq!(words(dict.exact("pinyin", "bang", 3))[0], "帮");
        // 主读音词频完整保留
        assert_eq!(dict.boost_count_for("ne", "呢"), 10);
        assert_eq!(dict.boost_count_for("de", "的"), 80);
        assert_eq!(dict.boost_count_for("ni", "呢"), 0);

        // 后续在 ne 下继续选「呢」、在 zan 下选 👍，均不污染 ni / bang
        for _ in 0..5 {
            dict.note_used_for("ne", "呢").unwrap();
            dict.note_used_for("zan", "👍").unwrap();
        }
        assert_eq!(words(dict.exact("pinyin", "ni", 3))[0], "你");
        assert_eq!(words(dict.exact("pinyin", "bang", 3))[0], "帮");
        assert_eq!(words(dict.exact("pinyin", "zan", 3))[0], "👍");
    }

    #[test]
    fn 未调频表情不抢占正常汉字首位() {
        let dict = testing::sample_dict_with(&[
            ("kun", "困", 4_115),
            ("kun", "昆", 3_704),
            ("kun", "😪", 4_200),
            ("kun", "🥱", 4_000),
        ]);
        let rows = words(dict.exact("pinyin", "kun", 4));
        assert_eq!(rows[0], "困", "未调频表情不能压过首位汉字：{rows:?}");
        assert_eq!(rows[1], "😪", "表情应紧随首字方便速选：{rows:?}");

        // 用户显式在 kun 下选中 😪 后，正常按码调频生效
        dict.note_used_for("kun", "😪").unwrap();
        assert_eq!(words(dict.exact("pinyin", "kun", 4))[0], "😪");
    }
}

/// 测试用的小词库。
///
/// 真库有上百万行，测试里当然不能去开它 —— 这里现造一个几十行的，
/// 权重照着真库的量级写（导入时最大权重缩放到 8000 万），排出来的顺序才跟真机一致
#[cfg(test)]
pub(crate) mod testing {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::pinyin::SYLLABLES;

    /// 每个测试一个独立的库文件。cargo test 是多线程跑的，
    /// 用序号就必须是原子的，否则两个测试会撞到同一个文件（SQLite 会报 database is locked）
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    thread_local! {
        /// 临时目录要活到进程结束：SQLite 随时可能回写 -wal / -shm 文件
        static DIRS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    /// 把临时目录记下来，活到进程结束（SQLite 随时可能回写 -wal / -shm 文件）
    pub fn keep_dir(dir: PathBuf) {
        DIRS.with(|dirs| dirs.borrow_mut().push(dir));
    }

    /// 造一份小词库
    pub fn sample_dict() -> Dict {
        sample_dict_with(&[])
    }

    /// 造一份小词库，并在 `pinyin` 方案里额外塞几条自定义词条
    pub fn sample_dict_with(extra: &[(&str, &str, i64)]) -> Dict {
        let dir = std::env::temp_dir().join(format!(
            "pliers-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        DIRS.with(|dirs| dirs.borrow_mut().push(dir.clone()));
        let path = dir.join("pinyin.db");

        {
            let conn = Connection::open(&path).unwrap();
            create_schema(&conn).unwrap();
            for (code, text, weight) in [
                ("ni", "你", 2_345_870),
                ("ni", "尼", 80_000),
                ("ni", "泥", 7_000),
                ("ni", "拟", 6_000),
                ("ni", "逆", 5_000),
                ("ni", "妮", 4_900),
                ("ni", "呢", 4_800),
                ("ni", "匿", 4_700),
                ("ni", "腻", 4_600),
                ("ni", "溺", 4_500),
                ("ni", "倪", 4_400),
                ("ni", "昵", 4_300),
                ("ni", "铌", 4_200),
                ("ni", "猊", 4_100),
                ("ni", "怩", 4_000),
                ("ni", "伲", 3_900),
                ("ni", "旎", 3_800),
                ("ni", "鲵", 3_700),
                ("ni", "蜺", 3_600),
                ("ni", "麑", 3_500),
                ("hao", "好", 925_430),
                ("hao", "号", 500_000),
                ("hao", "浩", 30_000),
                ("ni hao", "你好", 3_000_000),
                ("ni hao", "妮好", 20),
                ("ni ha", "你哈", 30),
                ("bu neng", "不能", 4_000_000),
                // 整句候选要用：单字 + 词，让"库里没有整词也能拼出来"有得测
                ("bu", "不", 1_900_000),
                ("ma", "吗", 212_450),
                ("shi", "是", 7_969_910),
                ("jian", "见", 589_650),
                ("shi jian", "时间", 332_880),
                ("hao ma", "号码", 9_800),
                // 半截音节拼整句（`nawoxmz` → 那我现在）：真词库里
                // 「那我先」是个权重 1 的边角词，会把「那我」+「现在」的路挤掉
                ("na", "那", 5_000_000),
                ("wo", "我", 8_000_000),
                ("xian", "先", 900_000),
                ("xian", "现", 1_408_369),
                ("zai", "在", 4_000_000),
                ("na wo", "那我", 49_321),
                ("xian zai", "现在", 1_408_369),
                ("na wo xian", "那我先", 1),
                // 补成 zuo 的「那我先做」比补成 zai 的「那我现在」低一大截，
                // 用来测半截句尾的分数门槛（不该把噪音列出来）
                ("zuo", "做", 1_149_586),
            ]
            .into_iter()
            .chain(extra.iter().copied())
            {
                conn.execute(
                    "INSERT INTO word (scheme, code, text, weight) VALUES ('pinyin', ?1, ?2, ?3)",
                    rusqlite::params![code, text, weight],
                )
                .unwrap();
            }
            // 音节表：切词要用，给全套
            let mut stmt =
                conn.prepare("INSERT INTO syllable (syl) VALUES (?1)").unwrap();
            for syllable in SYLLABLES.split_whitespace() {
                stmt.execute(rusqlite::params![syllable]).unwrap();
            }
        }

        // 用户数据是**另一个文件**：测试里也分开建，跟真机一致
        Dict::open(&path, &dir.join("user.db")).unwrap()
    }
}
