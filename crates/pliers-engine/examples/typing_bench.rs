//! 在临时副本上比较旧词包与预建简拼表，统计引擎逐键耗时（不含渲染）。
use pliers_engine::{
    Action, Dict, DoublePinyin, Engine, FullPinyin, Key, KeyInput, Layout, Scheme, Settings,
};
use std::path::{Path, PathBuf};
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn engine(pack: &Path, user: &Path, flypy: bool) -> Result<Engine> {
    let dict = Dict::open_with_packs(None, &[pack.to_owned()], user)?;
    let scheme: Box<dyn Scheme> = if flypy {
        Box::new(DoublePinyin::new(
            Layout::preset("flypy").expect("内置小鹤双拼"),
            dict.syllables(),
            true,
        ))
    } else {
        Box::new(FullPinyin::new(dict.syllables(), true))
    };
    Ok(Engine::new(
        dict,
        scheme,
        Settings {
            learn: false,
            ..Settings::default()
        },
    ))
}

fn measure(engine: &mut Engine, input: &str) -> Vec<u128> {
    engine.reset();
    input
        .chars()
        .map(|ch| {
            let now = Instant::now();
            std::hint::black_box(engine.on_key(KeyInput::press(Key::Char(ch))));
            now.elapsed().as_micros()
        })
        .collect()
}

/// 独立测量已有上文时的排序。每轮都重置后实际上屏「我」，只记录下一词各键耗时。
fn measure_context(ime: &mut Engine) -> Vec<u128> {
    measure(ime, "wo");
    assert!(matches!(ime.on_key(KeyInput::press(Key::SPACE)), Action::Commit(w) if w == "我"));
    let times = "shi"
        .chars()
        .map(|ch| {
            let now = Instant::now();
            std::hint::black_box(ime.on_key(KeyInput::press(Key::Char(ch))));
            now.elapsed().as_micros()
        })
        .collect();
    assert_eq!(ime.preedit().candidates[0], "是");
    times
}

fn context_bench(pack: &Path, dir: &Path) -> Result<()> {
    println!("上屏「我」后输入 shi（合成学习数据，单位 µs）");
    for count in [0, 500, 2500, 5000] {
        let user = dir.join(format!("context-{count}.db"));
        drop(Dict::open_user_only(&user)?);
        let db = rusqlite::Connection::open(&user)?;
        db.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 WHERE ?1>0 UNION ALL SELECT i+1 FROM n WHERE i<?1)
             INSERT INTO user_code_word(code,text,count,last_used)
             SELECT 'test-'||i,'模拟词'||i,3,0 FROM n",
            [count],
        )?;
        drop(db);
        let mut cold = Vec::new();
        for _ in 0..7 {
            cold.push(measure_context(&mut engine(pack, &user, false)?));
        }
        let mut ime = engine(pack, &user, false)?;
        measure_context(&mut ime);
        let warm: Vec<_> = (0..50).map(|_| measure_context(&mut ime)).collect();
        let percentile = |samples: &[Vec<u128>], p: usize| {
            [0, 1, 2].map(|i| {
                let mut values: Vec<_> = samples.iter().map(|v| v[i]).collect();
                values.sort_unstable();
                values[(values.len() * p).div_ceil(100) - 1]
            })
        };
        println!(
            "  {count:4} 个编码  新引擎 P50 {:?}  预热 P50 {:?}  P95 {:?}",
            percentile(&cold, 50),
            percentile(&warm, 50),
            percentile(&warm, 95)
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let source = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("请指定万象词库 .db 文件")?,
    );
    let dir = tempfile::tempdir()?;
    let pack = dir.path().join("cn-wanxiang.db");
    let user = dir.path().join("user.db");
    std::fs::copy(source, &pack)?;
    let mut reference = None;
    for indexed in [false, true] {
        {
            let db = rusqlite::Connection::open(&pack)?;
            if indexed {
                let n = pliers_engine::dict::build_abbreviation_table(&db)?;
                println!("预建简拼表，共 {n} 条");
            } else {
                db.execute("DROP TABLE IF EXISTS abbreviation", ())?;
                println!("旧词包");
            }
        }
        let mut cold = Vec::new();
        for _ in 0..7 {
            let mut ime = engine(&pack, &user, false)?;
            cold.push(measure(&mut ime, "wsm")[1]);
            let choices = ime.preedit().candidates;
            assert!(!choices.is_empty());
            assert_eq!(&choices, reference.get_or_insert_with(|| choices.clone()));
        }
        cold.sort_unstable();
        println!("  新引擎 ws 第二键中位数 {} µs", cold[3]);
        for (label, flypy, input) in [
            ("简拼", false, "wsm"),
            ("全拼", false, "jintiantianqihenhao"),
            ("长句", false, "womenshixianzhidingyigefangan"),
            ("小鹤", true, "jbtmtmqihfhc"),
        ] {
            let mut ime = engine(&pack, &user, flypy)?;
            measure(&mut ime, input);
            let mut values: Vec<_> = (0..20).flat_map(|_| measure(&mut ime, input)).collect();
            values.sort_unstable();
            let percentile = |p: usize| values[(values.len() * p).div_ceil(100) - 1];
            println!(
                "  {label}  P50 {} µs  P95 {} µs  P99 {} µs",
                percentile(50),
                percentile(95),
                percentile(99)
            );
        }
    }
    context_bench(&pack, dir.path())
}
