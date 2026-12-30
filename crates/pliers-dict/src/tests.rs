use super::rime::{import_rime, rime_files};
use super::table::import_code_table;
use super::*;

/// 普通话音节最长 6 个字母（`chuang` / `shuang` / `zhuang`），更长的必然是脏数据
///
/// 这道卡是给 rime-frost 里的一条脏数据准备的：`均订` 的码写成了 `junding`
/// （本该是 `jun ding`）。这种"音节"进了音节表会把双拼的键位校验带沟里 ——
/// 它去掉声母算出 `unding` 这么个不存在的韵母，于是报
/// 「这套双拼键位缺韵母：unding」，输入法直接起不来
const MAX_SYLLABLE_LEN: usize = 6;

/// 是不是"纯拼音码"：小写字母 + 空格分隔的音节，每个音节不超过 [`MAX_SYLLABLE_LEN`]
fn is_pinyin_code(code: &str) -> bool {
    !code.is_empty()
        && !code.starts_with(' ')
        && code.split(' ').all(|syllable| {
            !syllable.is_empty()
                && syllable.len() <= MAX_SYLLABLE_LEN
                && syllable.chars().all(|c| c.is_ascii_lowercase())
        })
}

/// 一份最小的 rime 词库：YAML 头、注释、多音字、要跳过的行都在里面
const FIXTURE: &str = "\
# Rime dictionary
# encoding: utf-8
---
name: test
version: \"2026-01-01\"
sort: by_weight
...
##### 常用
长\tchang\t900
长\tzhang\t100
行\thang\t800
行\txing\t200
你好\tni hao\t500
你好吗\tni hao ma\t50
# 注释行不该进库
QQ\tQQ\t10
没有拼音\t\t99
";

fn 建一份测试词库(name: &str) -> (PathBuf, Connection) {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("test.dict.yaml"), FIXTURE).unwrap();
    let out = dir.join("pinyin.db");
    let conn = Connection::open(&out).unwrap();
    create_schema(&conn).unwrap();
    let imported = import_rime(&conn, std::slice::from_ref(&dir), Instant::now()).unwrap();
    // 6 行词条：注释、YAML 头、`QQ QQ`（码不是纯小写）、空码那行都不算
    assert_eq!(imported.words, 6, "词条数不对");
    assert_eq!(imported.singles, 4, "单字数不对");
    // 不像词条的那两行要**报出来**（带上原因），不能静默丢掉 ——
    // 不然"怎么少了一批词"永远查不出来
    let skipped: Vec<&str> = imported.skipped.iter().map(|(_, r)| *r).collect();
    assert_eq!(skipped.len(), 2, "{:?}", imported.skipped);
    assert!(skipped[0].contains("拼音码"), "{:?}", imported.skipped);
    assert!(skipped[1].contains("拼音码"), "{:?}", imported.skipped);
    (dir, conn)
}

#[test]
fn 格式不对时报错要说清楚该怎么写() {
    let dir = std::env::temp_dir().join(format!("pliers-badfmt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // 一份"看起来是词表、其实不是 rime 词库"的文件：逗号分隔、没有拼音
    std::fs::write(dir.join("bad.dict.yaml"), "hello,world\nfoo,bar\n").unwrap();
    let out = dir.join("pinyin.db");
    let conn = Connection::open(&out).unwrap();
    create_schema(&conn).unwrap();

    let message = match import_rime(&conn, std::slice::from_ref(&dir), Instant::now()) {
        Ok(_) => panic!("这份文件不该导得进去"),
        Err(e) => e.to_string(),
    };
    // 错误里要说清楚"应该长什么样"，还要把用户给的那一行贴出来
    assert!(message.contains("词<TAB>拼音<TAB>权重"), "{message}");
    assert!(message.contains("hello,world"), "{message}");
    assert!(
        message.contains("音节表"),
        "得说清为什么 --rime 不能省：{message}"
    );
}

fn 查(conn: &Connection, code: &str) -> Vec<(String, i64)> {
    let mut stmt = conn.prepare(
        "SELECT text, weight FROM word WHERE scheme = 'pinyin' AND code = ?1 ORDER BY weight DESC",
    )
    .unwrap();
    let mut rows = stmt.query(rusqlite::params![code]).unwrap();
    let mut out = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        let text: String = row.get(0).unwrap();
        let weight: i64 = row.get(1).unwrap();
        out.push((text, weight));
    }
    out
}

#[test]
fn rime_多音字一行一个读音的导进来() {
    let (dir, conn) = 建一份测试词库("pliers-rime-import");
    // 多音字不用猜：两边都收着，而且各自带自己的权重
    assert_eq!(查(&conn, "chang")[0].0, "长");
    assert_eq!(查(&conn, "zhang")[0].0, "长");
    assert_eq!(查(&conn, "hang")[0].0, "行");
    assert_eq!(查(&conn, "xing")[0].0, "行");
    // 词条原样带音节空格
    assert_eq!(查(&conn, "ni hao")[0].0, "你好");
    assert_eq!(查(&conn, "ni hao ma")[0].0, "你好吗");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rime_权重等比缩放到同一个上限() {
    let (dir, conn) = 建一份测试词库("pliers-rime-weight");
    // 最大权重（900）缩到 RIME_MAX_WEIGHT，其余按同样的比例
    let chang = 查(&conn, "chang")[0].1;
    let zhang = 查(&conn, "zhang")[0].1;
    assert_eq!(chang, RIME_MAX_WEIGHT as i64);
    // 900 : 100 = 9 : 1，缩放后还得是这个比例（四舍五入允许差 1）
    let ratio = chang as f64 / zhang as f64;
    assert!((ratio - 9.0).abs() < 0.01, "比例变了：{ratio}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 无权重百科词表不放大到八千万而是给温和默认权重() {
    let dir = std::env::temp_dir().join(format!("pliers-zhwiki-flat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("zhwiki.dict.yaml"),
        "---\nname: zhwiki\n...\n卜筮\tbu shi\n石磬\tshi qing\n象鼩\txiang qu\n",
    )
    .unwrap();
    let out = dir.join("zhwiki.db");
    let conn = Connection::open(&out).unwrap();
    create_schema(&conn).unwrap();
    import_rime(&conn, std::slice::from_ref(&dir), Instant::now()).unwrap();
    assert_eq!(查(&conn, "bu shi")[0], ("卜筮".to_string(), 500));
    assert_eq!(查(&conn, "shi qing")[0], ("石磬".to_string(), 500));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 不是拼音码的行跳过() {
    assert!(is_pinyin_code("ni hao"));
    assert!(is_pinyin_code("chang"));
    assert!(
        is_pinyin_code("zhuang"),
        "6 个字母是合法音节（chuang/shuang 那种）"
    );
    assert!(!is_pinyin_code(""));
    assert!(!is_pinyin_code("QQ"), "大写不是拼音");
    assert!(!is_pinyin_code("ni2 hao"), "带数字不是拼音");
    assert!(!is_pinyin_code(" ni hao"), "开头的空格是脏数据");
    assert!(!is_pinyin_code("ni  hao"), "两个空格中间夹了个空音节");
    assert!(!is_pinyin_code("ni\thao"), "tab 不该出现在码里");
    // rime-frost 里真的有一条：`均订` 的码是 `junding`（本该是 `jun ding`），
    // 放进去会让双拼的键位校验报出"缺韵母 unding"
    assert!(!is_pinyin_code("junding"), "7 个字母的音节不存在");
    assert!(
        !is_pinyin_code("jun junding"),
        "整行里有一个坏音节就整行不要"
    );
}

#[test]
fn 码表导成自己的一个库() {
    let dir = std::env::temp_dir().join("pliers-table-db");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let table = dir.join("五笔.txt");
    std::fs::write(&table, "# 五笔\n你\tnin\n好\tvbg\t200\n\n").unwrap();
    let out = dir.join("wubi.db");
    import_code_table(&table, "wubi", &out, Instant::now()).unwrap();

    // 跟拼音词库**同一个结构**：`Dict::open` 的体检能过（音节表齐、meta 有来源），
    // 所以两边共用一套读写代码
    let dict = pliers_engine::Dict::open(&out, &dir.join("user.db")).unwrap();
    let stats = dict.stats().unwrap();
    assert_eq!(stats.words, 2);
    assert_eq!(stats.schemes, vec![("wubi".to_string(), 2)]);
    assert!(
        dict.meta("source").unwrap().contains("五笔.txt"),
        "{:?}",
        dict.meta("source")
    );
    // 权重没写就是 1，写了就是那个数
    assert_eq!(dict.exact("wubi", "nin", 9), vec![("你".to_string(), 1)]);
    assert_eq!(dict.exact("wubi", "vbg", 9), vec![("好".to_string(), 200)]);
    // 拼音的行一条都没有（这是码表库，不是拼库）
    assert!(dict.exact("pinyin", "ni", 9).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 目录里读_yaml_但不要纠错表() {
    let dir = std::env::temp_dir().join("pliers-rime-files");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["base.dict.yaml", "corrections.dict.yaml", "readme.md"] {
        std::fs::write(dir.join(name), "").unwrap();
    }
    let files = rime_files(std::slice::from_ref(&dir)).unwrap();
    let names: Vec<String> = files
        .iter()
        .map(|f| f.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, vec!["base.dict.yaml"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn arpa_与_tsv_语言模型均可导入并被词库挂载查询() {
    let dir = std::env::temp_dir().join(format!("pliers-lm-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. 测试 ARPA \2-grams: 导入
    let arpa = dir.join("sample.arpa");
    let lm_db = dir.join("cn-lm.db");
    std::fs::write(
        &arpa,
        "\\data\\\n\
         ngram 1=3\n\
         ngram 2=5\n\
         \n\
         \\1-grams:\n\
         -1.2\t人工智能\t-0.3\n\
         \n\
         \\2-grams:\n\
         -0.8\t人工智能 模型\t-0.1\n\
         -1.5\t人工智能 算法\n\
         -6.0\t人工智能 太低会被过滤\n\
         -0.5\t<s> 人工智能\n\
         -0.6\tabc 模型\n\
         \n\
         \\3-grams:\n\
         -0.2\t人工 智能 模型\n\
         \\end\\\n",
    )
    .unwrap();
    import_arpa(&arpa, &lm_db, -4.6, 100, Instant::now()).unwrap();

    // 挂到 Dict 上验证点查分值与冷启动联想
    let main_db = dir.join("pinyin.db");
    {
        let conn = Connection::open(&main_db).unwrap();
        create_schema(&conn).unwrap();
        conn.execute("INSERT INTO syllable (syl) VALUES ('ni')", ())
            .unwrap();
    }
    let dict = pliers_engine::Dict::open_with_packs(
        Some(&main_db),
        std::slice::from_ref(&lm_db),
        &dir.join("user.db"),
    )
    .unwrap();
    assert!(dict.has_external_lm());
    assert!(dict.static_bigram_bonus("人工智能", "模型") > 3.0);
    assert!(dict.static_bigram_bonus("人工智能", "算法") > 2.5);
    assert_eq!(dict.static_bigram_bonus("人工智能", "太低会被过滤"), 0.0);
    assert_eq!(
        dict.static_lm_predictions("人工智能", 5),
        vec!["模型".to_string(), "算法".to_string()]
    );
    assert_eq!(
        pliers_engine::packs::count_entries(pliers_engine::packs::PackKind::Pinyin, &lm_db),
        2
    );

    // 2. 测试自定义 TSV 导入
    let tsv = dir.join("custom.tsv");
    let tsv_db = dir.join("custom-lm.db");
    std::fs::write(&tsv, "# 注释\n输入法\t引擎\t3.7\n输入法\t词库\t3.1\n").unwrap();
    import_bigram_tsv(&tsv, &tsv_db, 100, Instant::now()).unwrap();
    let dict2 = pliers_engine::Dict::open_with_packs(
        Some(&main_db),
        std::slice::from_ref(&tsv_db),
        &dir.join("user2.db"),
    )
    .unwrap();
    assert!((dict2.static_bigram_bonus("输入法", "引擎") - 3.7).abs() < 1e-4);
    let preds = dict2.static_lm_predictions("输入法", 5);
    assert_eq!(
        &preds[..2],
        ["引擎", "词库"],
        "外部模型应排在内置兜底之前：{preds:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
