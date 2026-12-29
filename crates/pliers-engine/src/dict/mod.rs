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

mod query;
mod user_db;

use query::is_single_cjk_char;
pub(crate) use query::is_symbol_only_text;
use user_db::{attach_user, tune_user_db};
pub use user_db::{
    clear_user_data_at, prune_user_data_at, restrict_private_permissions, user_stats_at,
};

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;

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

    fn load_syllables(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT syl FROM syllable ORDER BY syl")?;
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
