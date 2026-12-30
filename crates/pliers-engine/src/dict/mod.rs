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

use rusqlite::Connection;

mod lm_query;
mod migrate;
mod query;
mod sentence_query;
mod stats;
mod user_db;

use lm_query::table_exists;
pub(crate) use query::is_symbol_only_text;
pub use stats::{ClearScope, LocalDateTime, Stats, UserStats};
pub use user_db::{
    UserBackup, UserBigramRow, UserCodeWordRow, UserHiddenRow, UserImportReport, UserPhraseRow,
    UserWordRow, clear_user_data_at, export_user_data_at, import_user_data_at, prune_user_data_at,
    restrict_private_permissions, user_stats_at,
};
use user_db::{attach_user, tune_user_db};

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;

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

/// 统计语言模型词包（`cn-lm.db`）的 DDL：只存 `bigram` 与 `meta`，使用 `WITHOUT ROWID` 压缩体积并加速点查
pub const BIGRAM_SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS bigram (
        prev  TEXT NOT NULL,
        next  TEXT NOT NULL,
        score REAL NOT NULL,
        PRIMARY KEY (prev, next)
    ) WITHOUT ROWID",
    "CREATE INDEX IF NOT EXISTS idx_bigram_prev_score ON bigram (prev, score DESC)",
    "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
];

/// 建词库的表（幂等）。导入工具用它 —— 它只建词库那几张表
pub fn create_schema(conn: &Connection) -> Result<()> {
    for statement in DICT_SCHEMA {
        conn.execute(statement, ())?;
    }
    Ok(())
}

/// 建统计语言模型词包（`bigram` + `meta`）的表（幂等）
pub fn create_bigram_schema(conn: &Connection) -> Result<()> {
    for statement in BIGRAM_SCHEMA {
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

/// 全拼简拼索引收录的最低词频权重（只收录高频多音节词，控制在 ~5.5 万条以内）
const ABBR_MIN_WEIGHT: i64 = 2_000;
/// 每个简拼键最多保留多少个候选词
const ABBR_PER_KEY: usize = 16;
/// `exact_cache` 每个 `(scheme, code)` 最多缓存的词条数与总键上限
const EXACT_CACHE_PER_CODE: i64 = 64;
const EXACT_CACHE_MAX_KEYS: usize = 8_192;

/// 为只读词库连接开启内存映射与自适应页缓存，避免频繁 `read()` 系统调用与小词包过度占内存
fn tune_read_conn(conn: &Connection, path: Option<&Path>, read_only: bool) {
    let file_bytes = path
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .unwrap_or(0);
    // 按文件大小自适应 SQLite 页缓存（负值单位 KB）：小词包（如 emoji）只给 2MB，大词库给 32MB
    let cache_kb: i64 = if file_bytes == 0 || file_bytes >= 32 * 1024 * 1024 {
        -32_000
    } else if file_bytes >= 4 * 1024 * 1024 {
        -8_000
    } else {
        -2_000
    };
    let mmap_bytes: u64 = if file_bytes == 0 {
        268_435_456
    } else {
        file_bytes.min(268_435_456)
    };
    let _ = conn.execute_batch(&format!(
        "PRAGMA mmap_size = {mmap_bytes};
         PRAGMA cache_size = {cache_kb};
         PRAGMA temp_store = MEMORY;"
    ));
    if read_only {
        let _ = conn.execute_batch("PRAGMA query_only = ON;");
    }
}

/// 英文候选的黑名单键（`user_hidden.code`）。
///
/// 中文候选的黑名单是"**这串键**上别再给我这个词"（`code` 就是用户敲的那串字母），
/// 英文候选却是"补全"：同一个词在 `con`/`conf`/`confi` 上都会冒出来，按字母串记等于没记。
/// 所以英文词用这个固定键，效果是"这个词以后别给我了"。`#` 不是拼音字符，不会撞车
pub const ENGLISH_HIDE_KEY: &str = "#english";

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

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
type UserCodeWords = std::collections::HashMap<String, std::collections::HashMap<String, UserStat>>;
type AbbrIndex = std::collections::HashMap<String, Vec<(String, i64, String)>>;
type ExactCandidateRow = (String, i64, Option<UserStat>);

/// 只读分类词包连接及运行时权重封顶
struct ExtraDb {
    conn: Connection,
    /// 非空时，该词包查出的词条基础权重会被封顶（防止无权重百科词包或旧版误放大扩展包压垮主词库常用词）
    weight_cap: Option<i64>,
    /// 该词包是否同时包含只读 `bigram` 语言模型表
    has_bigram: bool,
}

/// 词库
pub struct Dict {
    /// 主词库连接（挂着 `user` 库）；仅用分类词包时为内存空库
    conn: Connection,
    /// 主词库是否内嵌了只读 `bigram` 语言模型表
    primary_has_bigram: bool,
    /// 额外的只读分类词包连接（含 `word` 表，按需合并查词）
    extra_dbs: Vec<ExtraDb>,
    /// 纯统计语言模型词包连接（仅含 `bigram` 表，如 `cn-lm.db`，不干扰查词快路径）
    lm_dbs: Vec<Connection>,
    /// 外部静态 bigram 查分缓存：`(prev, next) -> score`
    lm_cache: std::cell::RefCell<std::collections::HashMap<(String, String), f64>>,
    /// 用户数据那个文件（`user` 库）。换词库/重建词库都不碰它
    user_path: std::path::PathBuf,
    /// 合法音节表（从库里读出来，412 个）
    syllables: Vec<String>,
    /// 出错只吼一次，别每个按键都刷屏
    complained: std::cell::Cell<bool>,
    /// 个人 bigram 缓存：prev -> (next -> count)，启动时从 user.user_bigram 读一次，
    /// 写入/删除同步更新。整句 Viterbi 内层循环查它不走 SQL（零延迟）
    bigrams: std::cell::RefCell<
        std::collections::HashMap<String, std::collections::HashMap<String, i64>>,
    >,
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
        tune_read_conn(&conn, Some(path), false);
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
        let primary_has_bigram = table_exists(&conn, "bigram");
        let mut dict = Self {
            conn,
            primary_has_bigram,
            extra_dbs: Vec::new(),
            lm_dbs: Vec::new(),
            lm_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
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
            primary_has_bigram: false,
            extra_dbs: Vec::new(),
            lm_dbs: Vec::new(),
            lm_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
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
                    return Err("找不到任何可用的拼音词库或分类词包\n\
                         运行 `pliers init` 选择下载，或 `pliers dict install cn-base`"
                        .into());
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
            tune_read_conn(&conn, Some(pack), true);
            let has_word = table_exists(&conn, "word");
            let has_bigram = table_exists(&conn, "bigram");
            if has_word {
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
                dict.extra_dbs.push(ExtraDb {
                    conn,
                    weight_cap,
                    has_bigram,
                });
            } else if has_bigram {
                dict.lm_dbs.push(conn);
            }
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
}
