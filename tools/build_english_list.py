#!/usr/bin/env python3
"""生成内置英文候选词表：`crates/pliers-engine/data/english.txt`。

英文候选编译进二进制作离线兜底，同时在 Release 中导出为独立的 `english.db.zst`。合成规则：

    1..1000   上游通用书面语词频表最常用的 1000 个词（日常英语先赢；若属于科技专有名词则套用规范大小写）
    1001..    内置 4 个英文分类词包（`crates/pliers-engine/data/packs/english/en-*.txt`，含 OS/AI/Dev/缩写）
    之后      上游词频表剩下的词（默认取到第 25000 名，可选 `--secondary` 补充词频尾表）

为什么默认切换到 Google 20k（而不是纯影视字幕词频 `en_50k`）：
  影视字幕里大量出现口语/拟声/舞台指示词（`gonna`/`grunts`/`sighs`），而真实书面语与技术写作中
  高频的 `software`(#152)、`security`(#299)、`network`(#310)、`Windows`(#454)、`server`(#506)、
  `database`(#768)、`Linux`(#882) 却排在很后面甚至缺失。Google Trillion Word Web Corpus 20k
  （MIT 许可，与雾凇 `en_dicts` 同源）在书面语与科技词分布上明显更均衡，也消除了 CC-BY-SA 数据传染。

用法（默认从 jsDelivr / GitHub 下，也可以喂本地文件）：

    python3 tools/build_english_list.py
    python3 tools/build_english_list.py --source /tmp/google-20k.txt

上游：first20hours/google-10000-english 的 `20k.txt`（Google Web Trillion Word Corpus，MIT 许可），
叠加本项目自维护的英文分类词包（MIT / Apache-2.0）。详见证照 crates/pliers-engine/data/README.md。
"""
import argparse
import re
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXTRA = ROOT / "tools" / "english-extra.txt"
PACKS_DIR = ROOT / "crates" / "pliers-engine" / "data" / "packs" / "english"
PACK_ORDER = ["en-os.txt", "en-ai.txt", "en-dev.txt", "en-acronyms.txt"]
OUT = ROOT / "crates" / "pliers-engine" / "data" / "english.txt"
SOURCE_URLS = [
    "https://cdn.jsdelivr.net/gh/first20hours/google-10000-english@master/20k.txt",
    "https://raw.githubusercontent.com/first20hours/google-10000-english/master/20k.txt",
]

# 通用词频表只留纯小写字母；额外补充表允许保留专有名词的规范大小写（如 iOS / Linux / macOS）
WORD = re.compile(r"^[a-z]+$")
EXTRA_WORD = re.compile(r"^[A-Za-z]+$")
# 连字符/撇号被切掉之后剩下的半截：`don't` → don、`we're` → we re、`I'll` → ll。
# 它们会排在很前面，当成正常词给候选很奇怪。真有这个词的（can、won、ill、its、id）不在名单里。
STEMS = {
    "d", "ll", "m", "re", "s", "t", "ve",
    "ain", "aren", "couldn", "didn", "doesn", "don", "dont", "hadn", "hasn",
    "haven", "hes", "im", "isn", "ive", "lets", "shouldn", "shes", "thats",
    "theyre", "wasn", "weren", "whats", "wouldn", "youre",
}
# 网页爬虫垃圾词 / 成人垃圾词 / 字幕拟声噪声（避免日常打前缀时弹出莫名其妙的词）
NOISE = {
    "aaa", "bbb", "ccc", "ddd", "eee", "fff", "xxx", "xxxx",
    "porn", "porno", "milf", "hentai", "viagra", "cialis",
    "grunts", "sighs", "groans", "mmm", "hmm", "uhh", "ahh", "ohh",
}
# 网页爬虫语料对高频日常沟通词（如 hello / sorry / awesome）天然偏低，
# 把极少数日常输入必用的沟通词提前到专业词包之前，避免被专业词（如 Helix / helm）挤出前五。
CONVERSATIONAL_BOOST = [
    "hello", "hey", "thanks", "thank", "sorry", "please", "okay", "alright",
    "maybe", "actually", "probably", "awesome", "welcome", "tomorrow", "yesterday",
    "morning", "evening", "bye", "nice", "cool", "great", "sure",
]
# 词表里最短两个字母：一个字母的词（a / i）跟拼音的"首字母联想"完全分不开，
# 输入法也不会拿一个字母去匹配英文（见 crates/pliers-engine/src/english.rs）
MIN_LEN = 2


def read_list(text: str) -> list[str]:
    """上游词频表 → 按词频排好的词。每行 `词` 或 `词 次数`，取第一列"""
    words = []
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        word = line.split()[0].lower()
        if (
            WORD.match(word)
            and len(word) >= MIN_LEN
            and word not in STEMS
            and word not in NOISE
        ):
            words.append(word)
    return words


def read_extra(path: Path) -> list[str]:
    """优先从分类词包目录读取，回退读取 tools/english-extra.txt；保留专有名词规范大小写"""
    files = [PACKS_DIR / name for name in PACK_ORDER if (PACKS_DIR / name).is_file()]
    if not files:
        files = [path]
    words = []
    for file in files:
        for line in file.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            for word in line.split():
                if (
                    EXTRA_WORD.match(word)
                    and len(word) >= MIN_LEN
                    and word.lower() not in STEMS
                ):
                    words.append(word)
    return words


def fetch(source: str | None) -> str:
    if source:
        if source.startswith(("http://", "https://")):
            print(f"下载 {source}", file=sys.stderr)
            with urllib.request.urlopen(source, timeout=60) as response:
                return response.read().decode("utf-8", "replace")
        return Path(source).expanduser().read_text(encoding="utf-8")

    last_err: Exception | None = None
    for url in SOURCE_URLS:
        try:
            print(f"下载 {url}", file=sys.stderr)
            with urllib.request.urlopen(url, timeout=60) as response:
                return response.read().decode("utf-8", "replace")
        except Exception as err:  # noqa: BLE001
            last_err = err
            print(f"下载失败，尝试下一个镜像：{err}", file=sys.stderr)
    raise RuntimeError(f"所有上游源都下载失败：{last_err}")


def merge(
    general: list[str],
    extra: list[str],
    limit: int,
    head: int,
    secondary: list[str] | None = None,
) -> list[str]:
    """日常最常用的 head 个词 + 科技/开发分类词包 + 剩下的通用词（全表套用规范大小写并按小写去重）"""
    # 科技专有名词规范大小写映射（确保排在前 1000 名的 Windows / Linux / Google 等也保留规范大小写）
    canonical: dict[str, str] = {}
    for word in extra:
        key = word.lower()
        if key not in canonical and any(ch.isupper() for ch in word):
            canonical[key] = word

    out: list[str] = []
    seen: set[str] = set()

    def push(words: list[str], apply_canonical: bool = True) -> None:
        for word in words:
            key = word.lower()
            if key not in seen:
                seen.add(key)
                out.append(canonical.get(key, word) if apply_canonical else word)

    push(general[:head], apply_canonical=True)
    push(CONVERSATIONAL_BOOST, apply_canonical=False)
    push(extra, apply_canonical=False)
    push(general[head:limit], apply_canonical=True)
    if secondary:
        # 可选第二语料补齐到 limit（例如口语词补充）
        remaining = max(0, limit - len(out))
        if remaining:
            tail = [w for w in secondary if w.lower() not in seen][:remaining]
            push(tail, apply_canonical=True)
    return out


def main() -> int:
    parser = argparse.ArgumentParser(description="生成内置英文候选词表")
    parser.add_argument(
        "--source",
        default=None,
        help="主词频表：URL 或本地文件（默认 Google Web Trillion Word Corpus 20k，MIT）",
    )
    parser.add_argument(
        "--secondary",
        default=None,
        help="可选次级补充词频表（如口语词频表，用于补齐到 --limit）",
    )
    parser.add_argument("--limit", type=int, default=25000, help="通用词表最多取到第几名")
    parser.add_argument("--head", type=int, default=1000, help="最前面多少个词算'日常英语'")
    parser.add_argument("--out", type=Path, default=OUT, help=f"输出文件（默认 {OUT}）")
    args = parser.parse_args()

    general = read_list(fetch(args.source))
    secondary = read_list(fetch(args.secondary)) if args.secondary else None
    extra = read_extra(EXTRA)
    if not general:
        print("上游词表是空的？", file=sys.stderr)
        return 1

    words = merge(general, extra, args.limit, args.head, secondary)
    head = f"""\
# pliers 内置英文候选词表。一行一个词，**按词频从高到低**：同一个前缀下先列的先出。
# 别手改这个文件 —— 它是 tools/build_english_list.py 生成的：
#   1..{args.head}     Google 书面语最高频日常词（专有名词自动套用规范大小写，如 Windows / Linux）
#   {args.head + 1}..{args.head + len(extra)}   内置英文分类词包（en-os / en-ai / en-dev / en-acronyms）
#   其余      Google 20k 剩余常用词（过滤垃圾词与缩写残渣）
# 上游：first20hours/google-10000-english 20k.txt（Google Web Trillion Word Corpus，MIT 许可）
#       + 本项目自维护科技/系统/AI 分类词包（MIT OR Apache-2.0）。
# 想加自己的词别改这里：用 `pliers dict import` 或在配置里写 `[english] extra = "~/.../words.txt"`。
# 许可与重新生成的步骤见 crates/pliers-engine/data/README.md
"""
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(head + "\n".join(words) + "\n", encoding="utf-8")
    print(
        f"写好 {args.out}：{len(words)} 个词"
        f"（主词表 {min(len(general), args.limit)} 个，科技词包 {len(extra)} 个），"
        f"{args.out.stat().st_size / 1024:.0f} KB",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
