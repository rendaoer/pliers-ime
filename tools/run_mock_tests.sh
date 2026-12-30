#!/usr/bin/env bash
# 用 mock 合成器把整条链路跑一遍：抓键盘 → 引擎 → 提交文本 / 贴候选框。
# 不需要真合成器，也不需要键盘 —— mock 假装自己有个输入框，把按键喂进来，
# 然后检查客户端回给它的每一条请求。
#
#     ./tools/run_mock_tests.sh                        # 全部场景
#     ./tools/run_mock_tests.sh --png target/popup.png # 顺便存一张候选框的图
#     ./tools/run_mock_tests.sh --dict ~/.local/share/pliers/pinyin.db
set -u
cd "$(dirname "$0")/.."

# mock 跑的是真 DBus 会话：别让每个场景都往桌面的 tray 里挂一个图标
export PLIERS_NO_TRAY=1

if ! command -v xkbcli >/dev/null 2>&1; then
    echo "缺少 xkbcli（mock 合成器需要它生成 XKB 键位表）。Ubuntu/Debian 请安装 libxkbcommon-tools 与 xkb-data。"
    exit 1
fi

# 参数写法跟 shell 无关（${VAR=x cmd} 这种前缀在 zsh/bash/nushell 里写法不一样）：
#   --dict <路径>   词库。不给就依次找 target/pinyin.db、~/.local/share/pliers/pinyin.db，
#                   也认 PLIERS_PINYIN 环境变量。
#                   注意测试里的选词会记进 user_word，不想污染自己的词频就指向一份副本：
#                       cp ~/.local/share/pliers/pinyin.db target/dict-copy.db
#   --png  <路径>   把 active 场景的候选框存成 PNG
while [ $# -gt 0 ]; do
    case "$1" in
        --dict) DICT_ARG="$2"; shift 2 ;;
        --png)  PNG_ARG="$2";  shift 2 ;;
        -h|--help) sed -n '2,8p' "$0"; exit 0 ;;
        *) echo "不认识的参数 $1"; exit 2 ;;
    esac
done

# pliers-dict 不在默认 members 里（`cargo build` 不会编它），
# 但五笔那个场景要用它现搭一个码表库
cargo build -q -p pliers-ime -p pliers-dict || exit 1

# 测试自己的配置：不吃 ~/.config/pliers/config.toml 里用户改过的东西
# （不然你把方案改成双拼，这套断言就全变了）
CFG="$(mktemp)"
cat >"$CFG" <<'TOML'
[scheme]
kind = "full-pinyin"

[engine]
toggle_keys = ["ctrl+space"]
start_mode = "chinese"
indicator = true
TOML

SOCK="/tmp/pliers-mock-$$.sock"
# 词库：默认用仓库里导入好的那份（装到 ~/.local/share/pliers/ 之后就不用设了）。
# 老名字 dict.db 也找一遍：引擎自己会把老名字的库改名成 pinyin.db，但测试脚本
# 不该去动你那份文件 —— 找到哪个就用哪个（只读它的副本）
DICT="${DICT_ARG:-${PLIERS_PINYIN:-}}"
if [ -z "$DICT" ]; then
    for candidate in "$PWD/target/pinyin.db" "$HOME/.local/share/pliers/pinyin.db" \
                     "$PWD/target/dict.db" "$HOME/.local/share/pliers/dict.db"; do
        if [ -f "$candidate" ]; then DICT="$candidate"; break; fi
    done
fi
if [ -z "$DICT" ] || [ ! -f "$DICT" ]; then
    echo "找不到词库（试过 target/ 和 ~/.local/share/pliers/ 下的 pinyin.db、dict.db）"
    echo "先装一份：pliers init -y（或 pliers dict build pinyin 自己构建）"
    exit 1
fi
# 测试用自己的一份词库副本：选词/记整句都会写进库里，别污染真库
SRC_DICT="$DICT"   # 原始词库，我们只从它拷一份来用，从不写它
TEST_DICT="$(mktemp -d)/pinyin.db"
cp "$SRC_DICT" "$TEST_DICT"
# 还没并回主库的 WAL 也得一起拷：刚导入完的库、或者输入法正开着的库，
# 最新的写入（很可能包括音节表）还在 -wal 里，只拷 .db 会拿到一个不完整的库
[ -f "$SRC_DICT-wal" ] && cp "$SRC_DICT-wal" "$TEST_DICT-wal"
DICT="$TEST_DICT"
echo "词库：$DICT（测试用的副本）"
LOGS="$(mktemp -d)"
# --dict 指定的测试库不能被用户本机已启用的独立主词包替代。
export PLIERS_PACKS_DIR="$LOGS/packs"
export PLIERS_SOCKET="$LOGS/control.sock"
# 用户数据（选过哪些词、自己拼的句子、拉黑的词）是**另一个文件**：
# 每个场景一个全新的空文件 —— 既不会动你自己那份 user.db，
# 也不会让上一个场景选过的词把候选顺序顶乱
users() { echo "$LOGS/$1-user.db"; }
# 英文词表也是独立文件：指向一个不存在的路径，引擎就退回二进制里那份兜底
#（这样测试既不看你自己那份、结果也稳定）
english() { echo "$LOGS/$1-english.txt"; }
pass=0
fail=0

# 在线改配置：mock 用 control 场景（先等 1.5 秒再打字），趁这段时间说话
run_control() {
    local log="$LOGS/control.log"
    local sock="/tmp/pliers-ctl-$$.sock"
    local ctl="/tmp/pliers-cmd-$$.sock"
    local bad=0

    python3 tools/mock_compositor.py "$sock" "nihc " 你好 control >"$log" 2>&1 &
    local mock=$!
    sleep 0.4
    env PLIERS_PINYIN="$DICT" PLIERS_USER_DB="$(users control)" \
        PLIERS_ENGLISH="$(english control)" PLIERS_CONFIG="$CFG" \
        PLIERS_SOCKET="$ctl" WAYLAND_DISPLAY="$sock" \
        timeout 30 ./target/debug/pliers >>"$log" 2>&1 &
    local ime=$!
    sleep 0.4

    say() { # say <输出里该出现的内容> <命令...>
        local want="$1"; shift
        local out
        out=$(PLIERS_SOCKET="$ctl" ./target/debug/pliers "$@" 2>&1)
        case "$out" in
            *"$want"*) echo "        \$ pliers $* → 有「$want」✓" ;;
            *) echo "        \$ pliers $* → 没有「$want」：$out"; bad=1 ;;
        esac
    }

    raw() { # raw <输出里该出现的内容> <socket 命令>：测没有 CLI 动词的内部命令
        local want="$1"; shift
        local out
        out=$(printf '%s\n' "$*" | nc -U "$ctl" 2>&1)
        case "$out" in
            *"$want"*) echo "        \$ $* → 有「$want」✓" ;;
            *) echo "        \$ $* → 没有「$want」：$out"; bad=1 ;;
        esac
    }

    # 输出的排版在命令行这边：一项一行
    say "全拼（整句候选开）" status

    # 状态栏那条路：mode 只回一行，mode toggle 切一下再切回来
    say "中" mode
    say "切到英文" mode toggle
    say "英" mode
    say "切到中文" mode toggle
    say "中" mode
    say "英" mode english
    say "中" mode chinese
    raw "changed=dict.max_candidates = 7" save dict.max_candidates 7
    say "一页 7 个" status
    # 上面的交互测试假设初始是 9（从 9 往下挪一格回到 1），先恢复
    raw "changed=dict.max_candidates = 9" save dict.max_candidates 9
    say "一页 9 个" status
    say "重新读了配置文件" reload
    say "改好了：scheme.kind = double-pinyin" config set --temp scheme.kind double-pinyin
    say "改好了：scheme.layout = flypy" config set --temp scheme.layout flypy
    say "scheme.layout 只认" config set --temp scheme.layout flpy   # 键位名写错：报错，而且不能改坏正在跑的
    say "双拼（小鹤）" status

    # 交互模式（真终端才有全屏 TUI 上下选；用 Python pty 分配标准 100x30 窗口，等首帧出现 ❯ 后再逐键发送）
    # ↓↓↓↓↓ 到第 6 项「一页候选数」→ 回车 → ↓ 选到下一个值（9 绕圈到 1）→ 回车 → q
    out=$(PLIERS_SOCKET="$ctl" python3 - <<'PY'
import fcntl, os, pty, select, struct, termios, time

pid, fd = pty.fork()
if pid == 0:
    os.execvp("./target/debug/pliers", ["./target/debug/pliers", "config", "set", "--temp"])

fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
buf = bytearray()

def drain(sec, stop_on=None):
    end = time.monotonic() + sec
    while time.monotonic() < end:
        r, _, _ = select.select([fd], [], [], max(0.0, end - time.monotonic()))
        if not r:
            break
        try:
            chunk = os.read(fd, 4096)
            if not chunk:
                break
            # crossterm 启动时会查询终端光标位置（DSR \x1b[6n），PTY 侧需回复 \x1b[1;1R
            if b"\x1b[6n" in chunk:
                try:
                    os.write(fd, b"\x1b[1;1R")
                except OSError:
                    pass
            buf.extend(chunk)
            if stop_on and stop_on in buf:
                break
        except OSError:
            break

# 等待 TUI 完成字体扫描并渲染出首帧（最多 5 秒）
drain(5.0, stop_on="❯".encode("utf-8"))
for key in [b"\x1b[B"] * 5 + [b"\r", b"\x1b[B", b"\r", b"q"]:
    try:
        os.write(fd, key)
    except OSError:
        break
    drain(0.2)
drain(0.5)
try:
    os.waitpid(pid, 0)
except ChildProcessError:
    pass
print(buf.decode("utf-8", errors="ignore"))
PY
    )
    case "$out" in
        *"❯"*) echo "        \$ pliers config set --temp（上下选）→ 列表带选中箭头 ✓" ;;
        *) echo "        \$ pliers config set --temp（上下选）→ 没看到列表"; bad=1 ;;
    esac
    say "一页 1 个" status   # 9 往下挪一格 = 回到 1（值列表是绕圈的）

    # 管道（没终端）时退回行式：输编号、再输值
    out=$(printf '3\nfalse\nq\n' | PLIERS_SOCKET="$ctl" ./target/debug/pliers config set --temp 2>&1)
    case "$out" in
        *"改好了：scheme.sentence = false"*) echo "        \$ pliers config set --temp（管道/行式）→ 改好了 scheme.sentence ✓" ;;
        *) echo "        \$ pliers config set --temp（管道/行式）→ 没改成：$out"; bad=1 ;;
    esac

    wait "$ime" 2>/dev/null
    wait "$mock" 2>/dev/null
    rm -f "$ctl"

    if [ "$bad" -eq 0 ] && grep -q "PASS" "$log"; then
        pass=$((pass + 1))
        printf '  \033[32mPASS\033[0m %-16s %s\n' control "$(grep -o 'mock: PASS.*' "$log" | head -1 | cut -c13-)"
    else
        fail=$((fail + 1))
        printf '  \033[31mFAIL\033[0m %-16s 见日志\n' control
        cp "$log" "target/mock-control.log"
        echo "       日志：target/mock-control.log"
    fi
}

# 自动重读：跑着的时候直接改配置文件（没人通知它），一秒内该生效；改坏了要继续用旧的
run_watch() {
    local log="$LOGS/watch.log"
    local sock="/tmp/pliers-watchm-$$.sock"
    local ctl="/tmp/pliers-watchc-$$.sock"
    local cfg="$LOGS/watch.toml"
    local bad=0

    cat >"$cfg" <<TOML
[scheme]
kind = "double-pinyin"   # 小鹤，跟下面喂的 nihc 对得上
layout = "flypy"

[dict]
max_candidates = 9
TOML

    python3 tools/mock_compositor.py "$sock" "nihc " 你好 watch >"$log" 2>&1 &
    local mock=$!
    sleep 0.4
    env PLIERS_PINYIN="$DICT" PLIERS_USER_DB="$(users watch)" \
        PLIERS_ENGLISH="$(english watch)" PLIERS_CONFIG="$cfg" \
        PLIERS_SOCKET="$ctl" WAYLAND_DISPLAY="$sock" \
        timeout 30 ./target/debug/pliers >>"$log" 2>&1 &
    local ime=$!
    sleep 0.5

    check() { # check <说明> <输出里该有的>
        local out
        out=$(PLIERS_SOCKET="$ctl" ./target/debug/pliers status 2>&1)
        case "$out" in
            *"$2"*) echo "        $1 → 有「$2」✓" ;;
            *) echo "        $1 → 没看到「$2」：$out"; bad=1 ;;
        esac
    }

    sed -i 's/max_candidates = 9/max_candidates = 3/' "$cfg"   # 只改文件，不通知实例
    sleep 1.2
    check "改了文件（没人通知它）" "一页 3 个"

    printf '[scheme]\nkind = "双拼"\n' >>"$cfg"                # 写坏了
    sleep 1.2
    check "文件写坏了，继续用旧的" "一页 3 个"

    wait "$ime" 2>/dev/null
    wait "$mock" 2>/dev/null
    rm -f "$ctl"

    if [ "$bad" -eq 0 ] && grep -q "PASS" "$log"; then
        pass=$((pass + 1))
        printf '  \033[32mPASS\033[0m %-16s %s\n' watch "$(grep -o 'mock: PASS.*' "$log" | head -1 | cut -c13-)"
    else
        fail=$((fail + 1))
        printf '  \033[31mFAIL\033[0m %-16s 见日志\n' watch
        cp "$log" "target/mock-watch.log"
        echo "       日志：target/mock-watch.log"
    fi
}

run() { # run <名字> <按键> <期望提交> <模式> [额外环境变量]
    local name="$1" keys="$2" expect="$3" mode="$4" extra="${5:-}"
    local log="$LOGS/$name.log"
    local png=""
    [ "$name" = "active" ] && png="${PNG_ARG:-}"

    # 词库和用户数据分成两个文件之后，这里就简单了：词库所有场景共用一份只读的副本
    #（运行期只往里读，写的全是 user.db），每个场景再发一份**全新的空 user.db** ——
    # 既不会动你自己那份，也不会有"上一个场景选过的词把候选顺序顶乱"这种事
    local dict="$DICT"

    MOCK_PNG="$png" python3 tools/mock_compositor.py "$SOCK" "$keys" "$expect" "$mode" >"$log" 2>&1 &
    local mock=$!
    sleep 0.4
    env PLIERS_PINYIN="$dict" PLIERS_USER_DB="$(users "$name")" PLIERS_ENGLISH="$(english "$name")" \
        PLIERS_CONFIG="$CFG" $extra \
        WAYLAND_DISPLAY="$SOCK" timeout 30 ./target/debug/pliers >"$log.ime" 2>&1
    wait "$mock"
    # 两个进程同时写同一文件会互相覆盖，尤其会丢失按键之前的敏感框状态日志。
    cat "$log.ime" >> "$log"

    if [[ "$mode" == password || "$mode" == sensitive ]] &&
       { ! grep -q '检测到敏感输入框' "$log.ime" || grep -Eq 'pliers: .*([Kk]eycode=|keysym=|预编辑|提交文本|分段上屏)' "$log.ime"; }; then
        printf '  FAIL %s 敏感框日志未脱敏或未开启调试\n' "$name"
        fail=$((fail + 1))
    elif grep -q "PASS" "$log"; then
        pass=$((pass + 1))
        printf '  \033[32mPASS\033[0m %-16s %s\n' "$name" "$(grep -o 'mock: PASS.*' "$log" | head -1 | cut -c13-)"
    else
        fail=$((fail + 1))
        printf '  \033[31mFAIL\033[0m %-16s %s\n' "$name" "$(grep -o 'mock: FAIL.*' "$log" | head -1 | cut -c13-)"
        cp "$log" "target/mock-$name.log"
        echo "       日志：target/mock-$name.log"
    fi
}

echo "== 正常组词 =="
run active         "nihao "  你好  active
run active_nomods  "nihao "  你好  active_nomods
run pick           "wenti2"   文体 pick          # 数字选词（第 2 个候选；避开 shijian 的动态时间次位）
run nav            "wenti"    文体 nav           # Tab 换候选再空格
run page           "ni"      ""    page          # Tab 挪 9 次自动翻到第二页
run pagekey        "ni"      ""    pagekey       # ↓ 一下整页翻到第二页
run caps           "nihao "  ""    caps          # Caps Lock 打开 = 打大写英文，不进组词
run enter          "nihao"   nihao enter         # 回车提交原文
run escape         "nihao"   ""    escape        # Esc 取消
run mixed          "aaa"     aaaA  mixed         # 组词中 Shift+A：并进预编辑，空格整串上屏
run shift          "a"       ""    shift         # 纯 Shift+A：4 个事件全转发

echo "== 英文候选（英文单词补全）=="
# 只敲了 kuber，空格上屏的是补全后的 kubernetes —— 词表编译在二进制里，跟词库无关
run englishword    "kuber "  kubernetes englishword

echo "== 五笔（码表库是**另一个文件**）=="
# 现搭一个码表库，配置里 kind = "wubi" 指向它。要是引擎还去开拼音的 pinyin.db，
# 这里一个候选都出不来，直接 FAIL —— 这一条就是"两个库真的分家"的回归测试
WUBI_DIR="$LOGS/wubi"
mkdir -p "$WUBI_DIR"
# 给三条：`nin` 精确命中「你」，`ninb` / `ninm` 是前缀命中另外两个 ——
# 多几个候选，mock 才能靠"没选中的那些是浅色字"数出笔画像素来（只有一个候选时它数不出来）
printf '你\tnin\n您\tninb\n宁\tninm\n好\tvbg\t200\n' >"$WUBI_DIR/五笔.txt"
./target/debug/pliers-dict --table "$WUBI_DIR/五笔.txt" --table-scheme wubi \
    --out "$WUBI_DIR/wubi.db" >"$WUBI_DIR/import.log" 2>&1 || {
    echo "  码表库没建出来，见 $WUBI_DIR/import.log"; fail=$((fail + 1))
}
WUBI_CFG="$WUBI_DIR/config.toml"
cat >"$WUBI_CFG" <<TOML
[scheme]
kind = "wubi"
name = "wubi"

[dict]
wubi_path = "$WUBI_DIR/wubi.db"
TOML
run wubi           "nin "     你    active  "PLIERS_CONFIG=$WUBI_CFG PLIERS_WUBI=$WUBI_DIR/wubi.db"

echo "== 长按重复 =="
# 按住退格不放：合成器只报了 repeat_info，重复得输入法自己做 ——
# 预编辑该 nihao → niha → nih → ni → n → 空，删空之后按键接着转发给应用
run repeat         "nihao"   ""    repeat

echo "== 中英文切换 =="
run english        "hello "   ""    english       # Ctrl+空格 切英文后打英文
run switch         "nihao"   nihao switch        # 组词中切英文：半截拼音先上屏
run notice         ""        ""    notice        # 切完一个键都不按：「英」提示自己到点消失

echo "== 组词中敲符号 =="
run symbol         "nihao"   你好  symbol        # 符号必须排在文字后面

echo "== 中文标点 =="
# `nihao,` → 一步上屏「你好，」（全角），`comma` 这个键不转发给应用
run punct          "n,i,h,a,o,comma" "你好，" script

echo "== 分段上屏 + 记忆 =="
run segment        "nihaoma" ""    segment       # 挑两段拼出「你好马」，再打一遍直接出
run forget         "nihaoma" ""    forget        # 再打一遍时按 Del 删掉它，退回「你好吗」
# Del 在组词当中一律吃掉：`nihaoma` 之后连按 Del，一个键都不该漏给应用
# （漏出去在终端里就是 `^[[3~` 那串东西）
run del_swallow    "n,i,h,a,o,m,a,del,del,del,space" "你好吗" script

echo "== 候选框缓冲区复用、淘汰和延迟释放 =="
run reuse          "nihao nihao nihao nihao nihao " "你好你好你好你好你好" reuse
run evict          "jintiantianqihenhao" "" evict
run slow           "jintiantianqihenhao" "" slow
run slow_hide      "nihao nihao nihao " "你好你好你好" slow_hide

echo "== 高分屏 =="
run hidpi          "nihao "  你好  hidpi  "PLIERS_SCALE=2"

echo "== 在线改配置（pliers config set --temp / status / reload）=="
# 客户端跑着的时候把方案换成小鹤双拼，之后 mock 才喂 `nihc`：
# 提交的必须还是「你好」—— 说明真的换了引擎，不只是回了一句话
run_control
# 自动重读：改配置文件不用通知它，保存后一秒内生效
run_watch

echo "== 输入框类型 / 隐私 / 手动切换 =="
run url          "nihao " ""   url
run terminal     "nihao " ""   terminal
run name         "nihao " 你好 name
run email_toggle "nihao " 你好 email_toggle
run password     "nihao " ""   password  "PLIERS_DEBUG=1"
run sensitive    "nihao " 你好 sensitive "PLIERS_DEBUG=1"

echo "== 快捷键 / 焦点 =="
run shortcut       "a"       ""    shortcut
run shortcut_nomods "a"      ""    shortcut_nomods
run inactive       "nihao "  ""    inactive
run inactive_nomods "nihao " ""    inactive_nomods
run shift_nomods   "a"       ""    shift_nomods

echo
echo "通过 $pass，失败 $fail（日志在 $LOGS）"
[ "$fail" -eq 0 ]
