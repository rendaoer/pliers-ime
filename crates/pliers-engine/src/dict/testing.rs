//! 测试用的内存/临时 SQLite 小词库构造器。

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
        let mut stmt = conn
            .prepare("INSERT INTO syllable (syl) VALUES (?1)")
            .unwrap();
        for syllable in SYLLABLES.split_whitespace() {
            stmt.execute(rusqlite::params![syllable]).unwrap();
        }
    }

    // 用户数据是**另一个文件**：测试里也分开建，跟真机一致
    Dict::open(&path, &dir.join("user.db")).unwrap()
}
