use std::path::Path;

use super::testing::sample_dict;
use super::user_db::{ensure_standalone_user_tables, now_unix_secs};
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
        dict.conn
            .execute(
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
        (
            after_all.words,
            after_all.bigrams,
            after_all.phrases,
            after_all.hidden
        ),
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
fn 用户数据支持导出与合并或覆盖导入() {
    let dir = temp_dir("export-import");
    let dict_path = dir.join("pinyin.db");
    let src_user = dir.join("src-user.db");
    let dst_user = dir.join("dst-user.db");
    make_dict(&dict_path, false);

    {
        let dict = Dict::open(&dict_path, &src_user).unwrap();
        dict.note_used("Rust").unwrap();
        dict.note_used("Rust").unwrap();
        dict.note_used_for("ni hao", "你好").unwrap();
        dict.note_phrase("nihaoma", "你好吗").unwrap();
        dict.note_bigram("你", "好").unwrap();
        dict.hide("nihaoma", "你号码").unwrap();
    }
    let backup = export_user_data_at(&src_user).unwrap();
    assert_eq!(backup.version, 1);
    assert_eq!(backup.words.len(), 1);
    assert_eq!(backup.words[0].count, 2);
    assert_eq!(backup.code_words.len(), 1);
    assert_eq!(backup.phrases.len(), 1);
    assert_eq!(backup.bigrams.len(), 1);
    assert_eq!(backup.hidden.len(), 1);

    // 先往目标库写一条同名词频，验证合并累加
    {
        let dict = Dict::open(&dict_path, &dst_user).unwrap();
        dict.note_used("Rust").unwrap();
    }
    let report = import_user_data_at(&dst_user, &backup, false).unwrap();
    assert_eq!(report.total(), 5);
    let merged = export_user_data_at(&dst_user).unwrap();
    assert_eq!(
        merged
            .words
            .iter()
            .find(|w| w.text == "Rust")
            .unwrap()
            .count,
        3,
        "合并导入应累加词频"
    );

    // 覆盖导入应重置为备份里的原始次数（2）
    import_user_data_at(&dst_user, &backup, true).unwrap();
    let replaced = export_user_data_at(&dst_user).unwrap();
    assert_eq!(
        replaced
            .words
            .iter()
            .find(|w| w.text == "Rust")
            .unwrap()
            .count,
        2,
        "覆盖导入应以备份数据为准"
    );
}

#[test]
fn 多个分类中文词包可独立挂载并合并查词与调频() {
    let dir = temp_dir("multipack");
    let packs_dir = dir.join("packs");
    let user_path = dir.join("user.db");

    let p1 = dir.join("base.txt");
    std::fs::write(
        &p1,
        "你\tni\t2000000\n好\thao\t1000000\n你好\tni hao\t3000000\n",
    )
    .unwrap();
    let p2 = dir.join("ext.txt");
    std::fs::write(&p2, "钳子\tqian zi\t50000\n你好\tni hao\t500\n").unwrap();

    let (db1, _) = crate::packs::import_pinyin_pack(&packs_dir, "cn-base", &[p1]).unwrap();
    let (db2, _) = crate::packs::import_pinyin_pack(&packs_dir, "cn-ext", &[p2]).unwrap();

    // 无需整库 pinyin.db，直接挂载两个分类词包即可查词、算整句和记用户调频
    let dict = Dict::open_with_packs(None, &[db1, db2], &user_path).unwrap();
    assert_eq!(
        dict.exact("pinyin", "ni hao", 5)[0],
        ("你好".into(), 3_000_000)
    );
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

#[test]
fn 独立语言模型词包提供统计搭配加分与冷启动联想() {
    let dir = temp_dir("cn-lm");
    let main_db = dir.join("pinyin.db");
    let lm_db = dir.join("cn-lm.db");
    let user_db = dir.join("user.db");

    // 建一份普通主词库
    {
        let conn = rusqlite::Connection::open(&main_db).unwrap();
        create_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO syllable (syl) VALUES ('ni'), ('hao'), ('ce'), ('shi')",
            (),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO word (scheme, code, text, weight) VALUES ('pinyin', 'ni hao', '你好', 10000)",
            (),
        )
        .unwrap();
    }

    // 建一份纯 bigram 统计语言模型词包（不含 word 表）
    {
        let conn = rusqlite::Connection::open(&lm_db).unwrap();
        create_bigram_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO bigram (prev, next, score) VALUES ('测试', '用例', 3.9), ('测试', '报告', 3.2)",
            (),
        )
        .unwrap();
    }

    let dict = Dict::open_with_packs(Some(&main_db), &[lm_db], &user_db).unwrap();
    assert!(dict.has_external_lm());
    // 纯 LM 词包走独立 lm_dbs，不污染 word 查询路径
    assert_eq!(words(dict.exact("pinyin", "ni hao", 3)), vec!["你好"]);
    // 命中外部统计模型
    assert!((dict.static_bigram_bonus("测试", "用例") - 3.9).abs() < 1e-6);
    assert!((dict.static_bigram_bonus("测试", "报告") - 3.2).abs() < 1e-6);
    // 同时仍保留内置 bigram.toml 的精选规则
    assert!(dict.static_bigram_bonus("再", "来") > 3.0);
    // 冷启动上屏联想按分值降序返回外部模型后续词
    let preds = dict.static_lm_predictions("测试", 5);
    assert_eq!(preds.first().map(String::as_str), Some("用例"), "{preds:?}");
    assert_eq!(preds.get(1).map(String::as_str), Some("报告"), "{preds:?}");
}

#[test]
fn 新旧简拼查询与多包合并一致且缓存不锁死调频() {
    let dir = temp_dir("abbr");
    let pack = dir.join("cn-wanxiang.db");
    let old = dir.join("old.db");
    let user = dir.join("user.db");
    let conn = Connection::open(&pack).unwrap();
    create_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO syllable VALUES ('wei'),('shen'),('me'),('wo'),('shi');
        INSERT INTO word VALUES
        ('pinyin','wei shen me','为什么',3000),
        ('pinyin','wo shi','我是',4000),
        ('pinyin','wei shen','委身',2000),
        ('pinyin','wo shi','卧室',1999),
        ('pinyin','wo shi','🎵',9000),
        ('wubi','wo shi','无关',9000);",
    )
    .unwrap();
    std::fs::copy(&pack, &old).unwrap();
    assert_eq!(build_abbreviation_table(&conn).unwrap(), 3);
    assert_eq!(build_abbreviation_table(&conn).unwrap(), 3);
    drop(conn);
    for packs in [vec![old.clone()], vec![pack.clone()], vec![old, pack]] {
        let dict = Dict::open_with_packs(None, &packs, &user).unwrap();
        assert_eq!(words(dict.abbreviations("ws", 5)), ["我是", "委身"]);
        assert_eq!(words(dict.abbreviations("wsm", 5)), ["为什么"]);
        dict.note_used_for("wei shen", "委身").unwrap();
        assert_eq!(words(dict.abbreviations("ws", 1)), ["委身"]);
        dict.forget_boost_for("wei shen", "委身").unwrap();
        assert_eq!(words(dict.abbreviations("ws", 1)), ["我是"]);
    }
}

#[test]
fn 多包相同权重按文字稳定排序() {
    let dir = temp_dir("stable");
    let pack = dir.join("cn-wanxiang.db");
    let conn = Connection::open(&pack).unwrap();
    create_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO word VALUES
        ('pinyin','shi','是',3000), ('pinyin','shi','事',3000), ('pinyin','shi','时',3000);",
    )
    .unwrap();
    let dict = Dict::open_with_packs(None, &[pack], &dir.join("user.db")).unwrap();
    assert_eq!(words(dict.exact("pinyin", "shi", 3)), ["事", "时", "是"]);
}

#[test]
fn 反向编码索引随学习遗忘和重新加载同步() {
    let d = sample_dict();
    for code in ["ne", "ne", "ni"] {
        d.note_used_for(code, "呢").unwrap();
    }
    d.load_user_words().unwrap();
    assert_eq!(d.boost_count_for("ne", "呢"), 2);
    assert!(!d.has_only_other_code_usage("ni", "呢"));
    assert!(d.has_only_other_code_usage("na", "呢"));
    d.forget_boost_for("ni", "呢").unwrap();
    assert!(d.has_only_other_code_usage("ni", "呢"));
    assert_eq!(d.boost_count_for("ne", "呢"), 2);
    d.forget_boost_for("ne", "呢").unwrap();
    assert!(!d.has_only_other_code_usage("ni", "呢"));
    d.note_used_for("ne", "呢").unwrap();
    d.forget_boost("呢").unwrap();
    assert!(!d.has_only_other_code_usage("ni", "呢"));
}

#[test]
fn 深浅缓存分开且复用时重新应用个人调频() {
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("cn-wanxiang.db");
    let conn = Connection::open(&pack).unwrap();
    create_schema(&conn).unwrap();
    conn.execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<260)
         INSERT INTO word SELECT 'pinyin','shi','字'||i,1000-i FROM n;",
    )
    .unwrap();
    let d = Dict::open_with_packs(None, &[pack], &dir.path().join("user.db")).unwrap();
    let shallow = d.collect_exact_weights("pinyin", "shi", 32);
    assert_eq!(shallow.len(), 64);
    assert_eq!(d.exact("pinyin", "shi", 90).len(), 90);
    let deep = d.collect_exact_weights("pinyin", "shi", 192);
    assert_eq!(deep.len(), 192);
    d.note_used_for("shi", "字150").unwrap();
    assert_eq!(d.exact("pinyin", "shi", 90)[0].0, "字150");
    assert_eq!(d.exact("pinyin", "shi", 7)[0].0, "字1");
    assert!(std::sync::Arc::ptr_eq(
        &deep,
        &d.collect_exact_weights("pinyin", "shi", 192)
    ));
    assert!(std::sync::Arc::ptr_eq(
        &shallow,
        &d.collect_exact_weights("pinyin", "shi", 16)
    ));
    assert_eq!(d.collect_exact_weights("pinyin", "shi", 252).len(), 252);
    d.forget_boost_for("shi", "字150").unwrap();
    assert_eq!(d.exact("pinyin", "shi", 90)[0].0, "字1");
}

#[test]
fn 相邻词写入失败回滚本轮学习并保留旧记录() {
    let d = sample_dict();
    d.note_used_for("ne", "呢").unwrap();
    d.note_bigram("我", "是").unwrap();
    d.conn
        .execute_batch(
            "CREATE TRIGGER user.fail_pair BEFORE INSERT ON user_bigram
         WHEN NEW.next = '失败' BEGIN SELECT RAISE(ABORT, '测试写入失败'); END;",
        )
        .unwrap();
    let result = d.try_user_tx(|| {
        d.note_used("test")?;
        d.note_used_for("ni", "呢")?;
        d.note_bigram("我", "是")?;
        d.note_bigram("我", "失败")
    });
    assert!(result.is_err());
    assert!(d.conn.is_autocommit());
    assert_eq!(d.boost_count_for("", "test"), 0);
    assert!(d.has_only_other_code_usage("ni", "呢"));
    assert_eq!(d.boost_count_for("ne", "呢"), 1);
    assert_eq!(d.bigram_count("我", "是"), 1);
    assert_eq!(d.count("user.user_code_word").unwrap(), 1);
    assert_eq!(d.count("user.user_word").unwrap(), 0);
}

#[test]
fn 提交时才报错也能回滚缓存并继续学习() {
    let d = sample_dict();
    d.conn
        .execute_batch(
            "PRAGMA foreign_keys=ON;
         CREATE TABLE user.parent(id INTEGER PRIMARY KEY);
         CREATE TABLE user.child(pid INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);",
        )
        .unwrap();
    let result = d.try_user_tx(|| {
        d.note_used_for("ni", "你")?;
        d.note_bigram("我", "你")?;
        d.conn
            .execute("INSERT INTO user.child VALUES (1)", ())
            .unwrap();
        Ok(())
    });
    assert!(result.is_err());
    assert!(d.conn.is_autocommit());
    assert_eq!(d.boost_count_for("ni", "你"), 0);
    assert_eq!(d.bigram_count("我", "你"), 0);
    assert_eq!(d.count("user.user_code_word").unwrap(), 0);
    assert_eq!(d.count("user.user_bigram").unwrap(), 0);
    d.try_user_tx(|| d.note_used_for("ni", "你")).unwrap();
    assert_eq!(d.boost_count_for("ni", "你"), 1);
}
