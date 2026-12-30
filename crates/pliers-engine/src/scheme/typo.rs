//! 全拼拼写纠错：处理常见习惯误拼（`gn→ng`、`mg→ng`、`iou→iu`、`uei→ui`、`uen→un`、
//! `nue/lue↔nve/lve`）以及单次相邻按键颠倒（如 `nihoa→nihao`、`woemn→women`、`shenem→shenme`）。
//!
//! 仅在原始输入无法完整切分为合法拼音音节时按需触发，既不增加正常打字开销，也不干扰合法拼音与英文单词。

use crate::pinyin::Segmenter;

/// 常见韵母/尾音误拼归一化规则（左侧错拼 → 右侧规范拼写）
const PATTERN_RULES: &[(&str, &str)] = &[
    ("gn", "ng"),
    ("mg", "ng"),
    ("iou", "iu"),
    ("uei", "ui"),
    ("uen", "un"),
    ("nue", "nve"),
    ("lue", "lve"),
    ("nve", "nue"),
    ("lve", "lue"),
];

/// 单字母感叹词音节：纠错结果里不允许强行把乱敲字母切出这些碎片
const INTERJECTION_SYLLABLES: &[&str] = &["m", "n", "ng", "hm", "hng"];

/// 针对切不动的全拼输入，生成最多 `max_out` 组纠错后的合法音节切分（按音节数从少到多排序）。
pub(super) fn correct_segmentations(
    input: &str,
    segmenter: &Segmenter,
    max_out: usize,
) -> Vec<Vec<String>> {
    if max_out == 0
        || !(3..=24).contains(&input.len())
        || !input.bytes().all(|b| b.is_ascii_lowercase() || b == b'\'')
    {
        return Vec::new();
    }

    let mut candidates: Vec<Vec<String>> = Vec::new();

    // 1. 优先尝试常见拼写习惯规范化（同时支持一串里多处同类误拼，如 `zhognwen` / `qignweng`）
    let mut normalized = input.to_string();
    for &(from, to) in &[
        ("gn", "ng"),
        ("mg", "ng"),
        ("iou", "iu"),
        ("uei", "ui"),
        ("uen", "un"),
    ] {
        if normalized.contains(from) {
            normalized = normalized.replace(from, to);
        }
    }
    if normalized != input {
        collect_clean(&normalized, segmenter, &mut candidates);
    }

    // 逐条单规则替换（应对只需改其中一条或 nue/lue ↔ nve/lve 互转的情况）
    for &(from, to) in PATTERN_RULES {
        if !input.contains(from) {
            continue;
        }
        let replaced = input.replace(from, to);
        if replaced != input && replaced != normalized {
            collect_clean(&replaced, segmenter, &mut candidates);
        }
        // 单处替换（避免某处合法的跨音节边界如 `...g + n...` 被全局替换误伤，如 `changnan` 中 `gn` 实际是 `chang + nan`）
        let mut search_from = 0;
        while let Some(rel) = input[search_from..].find(from) {
            let pos = search_from + rel;
            let mut single = String::with_capacity(input.len() + to.len());
            single.push_str(&input[..pos]);
            single.push_str(to);
            single.push_str(&input[pos + from.len()..]);
            if single != replaced {
                collect_clean(&single, segmenter, &mut candidates);
            }
            search_from = pos + 1;
        }
    }

    // 2. 单次相邻字符换位（`nihoa→nihao`、`woemn→women`、`shenem→shenme`、`zhidoa→zhidao`）
    let bytes = input.as_bytes();
    for i in 0..bytes.len() - 1 {
        if bytes[i] == bytes[i + 1] || bytes[i] == b'\'' || bytes[i + 1] == b'\'' {
            continue;
        }
        let mut swapped = bytes.to_vec();
        swapped.swap(i, i + 1);
        if let Ok(s) = std::str::from_utf8(&swapped) {
            collect_clean(s, segmenter, &mut candidates);
        }
    }

    // 按音节数升序（切分更紧凑的优先）
    candidates.sort_by_key(Vec::len);
    candidates.truncate(max_out);
    candidates
}

fn collect_clean(text: &str, segmenter: &Segmenter, out: &mut Vec<Vec<String>>) {
    for seq in segmenter.complete_segmentations(text) {
        if seq.is_empty()
            || seq
                .iter()
                .any(|syl| INTERJECTION_SYLLABLES.contains(&syl.as_str()))
        {
            continue;
        }
        if !out.contains(&seq) {
            out.push(seq);
        }
    }
}
