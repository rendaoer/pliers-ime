# 内置英文候选词表

`english.txt` 是英文候选词表。一行一个词，**按词频从高到低**：同一个前缀下先列出来的先出候选。

它有两份去处：

* **运行时用的那份**是个独立的 SQLite 库 `~/.local/share/pliers/english.db`
  （一张 `english(word, weight)` 表，`pliers-dict --english` 导出来）—— `pliers --init` 装它，
  `pliers fetch english` 从 Release 上更新它（同一个 Release 里的 `english.db.zst`，
  见 `.github/workflows/dict.yml`）。这样换词表不用重装输入法；
* 仓库里这份会被 `include_str!` **编进二进制当兜底**：库没装/读不了的时候用它，
  保证"装完就能用、离线也能用"。
* 运行时是**启动时一次性把库读进内存**的（两万五千行、几十毫秒），每次按键还是在内存里扫 ——
  SQLite 只当存储和发布格式。

它是 [`tools/build_english_list.py`](../../../tools/build_english_list.py) 生成的：

| 位置 | 内容 | 来源 |
| --- | --- | --- |
| 1 .. 1000 | 日常书面语最高频的 1000 个词（自动套用科技专有名词规范大小写，如 `Windows`、`Linux`、`Google`） | Google 20k 词频表 |
| 1001 .. ~1770 | 系统 / AI / 开发 / 常用缩写分类词包（`iOS`/`macOS`/`NixOS`/`Wayland`/`Rust`/`Claude`/`Kubernetes`…） | [`packs/english/en-*.txt`](packs/english/) |
| 其余 | Google 20k 剩余常用词（共约 20,200 词，已过滤缩写残渣与垃圾词） | Google 20k 词频表 |

为什么改用 Google 20k 而不是影视字幕词频：影视字幕里口语/拟声词（`gonna`/`grunts`/`sighs`）排得很前，而书面与技术场景最常打的 `software`、`security`、`network`、`Linux`、`database` 反而排在很后面甚至缺失。Google Trillion Word Web Corpus 20k（与雾凇拼音 `en_dicts` 同源）更贴合中英混输与日常办公/开发打字习惯。

生成时做了这几件事（都是为了让候选干净）：

* 只留纯 ASCII 字母词（支持专有名词规范大小写如 `iOS` / `macOS` / `GitHub`），匹配时不区分大小写；
* 去掉一个字母的词：一个字母跟拼音的"首字母联想"完全分不开，运行时也不会拿它匹配英文；
* 去掉缩写被切掉撇号之后的残渣（`don't` → `don`、`we're` → `re`、`I'll` → `ll`）以及网页爬虫/成人垃圾词（`xxx`/`porn`/`aaa` 等）。

## 许可

* **通用书面语词频部分**：来自
  [first20hours/google-10000-english](https://github.com/first20hours/google-10000-english) 的 `20k.txt`
  （基于 Google Web Trillion Word Corpus），按 **MIT** 许可分发。
* **英文分类词包部分**（`packs/english/en-{os,ai,dev,acronyms}.txt`）：本项目自维护，按 **MIT OR Apache-2.0** 分发。

因此整份内置英文词表及导出的 `english.db.zst` 均保持纯净的 MIT / Apache-2.0 兼容许可。

## 重新生成 / 换成别的词表

```nushell
# 默认自动从 jsDelivr / GitHub 下载 Google 20k
python3 tools/build_english_list.py

# 已经有一份本地词频表（每行 `词` 或 `词 次数`）
python3 tools/build_english_list.py --source ~/20k.txt

# 如需叠加第二份口语词频尾表补足到 25000 词
python3 tools/build_english_list.py --source ~/20k.txt --secondary ~/en_50k.txt --limit 25000
```

改完 `tools/english-extra.txt` 也要跑一次（CI 里那步就是这么干的，它还会比对仓库里这份，
不一样就给个 warning）。生成脚本只认第一列，所以上游换成正体字、BNC、自己统计的词频表都行。

生成完想让装好的用户拿到新词表：推上去 → 跑一次 `词库` 工作流（它会同时更新
`pinyin.db.zst` 和 `english.db.zst`）→ 用户 `pliers fetch english`。

**想加自己的词不用改这里**：配置里写

```toml
[english]
extra = "~/.config/pliers/my-words.txt"   # 一行一个词，会排在主词表前面
```

详细行为（什么时候出英文候选、为什么 `song` 不会出英文）见 [docs/usage.md](../../../docs/usage.md)。
