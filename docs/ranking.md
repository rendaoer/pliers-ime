# 选词排序原理

[← README](../README.md) · 相关：[词库](dictionary.md) · [实现](internals.md)

候选的顺序由三层决定。想调参先看这篇，**改完一定跑[回归测试](#改排序之前先跑回归)**。

## 1. 单词 / 单字：词频 + 你的选择

一条 SQL 排出来（见 `dict.rs`）：

```text
score = 词库权重 + MIN(你选过的次数, USER_BOOST_CAP) × USER_BOOST
```

| 常量 | 值 | 意思 |
| --- | --- | --- |
| `USER_BOOST` | 1 000 000 | 选一次加多少分。词库权重上限 8000 万，所以「用过十来次」能压过大多数常用词，但压不过「的」「你」这种顶级高频词 |
| `USER_BOOST_CAP` | 50 | 次数封顶，防止一个词被刷到天上去 |

## 2. 整句：Viterbi 最短路

连着打好几个音节、词库里没有整词时，把音节切成词再拼起来（`sentence.rs`）。
每条边的分数：

```text
gain = ln(词权重) + CHAR_BONUS × (字数 − 1)
```

整句的分数是各条边之和，取最高的几条。

| 常量 | 值 | 为什么是这个数 |
| --- | --- | --- |
| `CHAR_BONUS` | 22 | 单字词频天生比词高，没有奖励就会切成「一个字一个字」。实测「天气」(30125) 对「天」+「其」只差约 2.3 分，18 压不住，所以提到 22 |
| `SENTENCE_MARGIN` | 4 | 比第一名低 4 分（约 55 倍）以上的整句不列，多半是词被拆成高频单字凑出来的 |
| `BEAM` | 3 | 每个位置留几条路，也就是最多几个不同的整句候选 |
| `TAIL_MARGIN` | 5 | 句尾只打了半截时，补全出来的整句比最好的低这么多就不列 |
| `SENTENCE_BOOST_AFTER` | 2 | 整句里你的选择要**选过 3 次**才参与：一次误选不该带偏以后的切法 |

已知局限：这是一元词频模型，没有上下文，分不清「你好|吗」和「你|号码」这种同档次的切法。
想改善需要词与词的转移概率（bigram），目前没做。

## 改排序之前先跑回归

```bash
cp ~/.local/share/pliers/pinyin.db /tmp/pinyin.db   # 用副本：输入法开着会独占原文件
PLIERS_RANKING_DICT=/tmp/pinyin.db cargo test -p pliers-engine --test ranking --release
```

用例在 `crates/pliers-engine/tests/ranking.rs`：`FIRST_CHOICE` 是「第一名必须是它」，
`NEVER_LISTED` 是「这句噪音不许出现」。发现新的排序问题，先把它加进去再改代码。
没设环境变量时这个测试自动跳过，所以不影响 `cargo test --workspace`。

看单个输入的候选和耗时：`cargo run -p pliers-engine --release --example lookup -- shijian`。
