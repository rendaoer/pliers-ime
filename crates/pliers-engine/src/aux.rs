//! 轻量级辅助码（形码）过滤表：用于小鹤双拼/全拼遇到单字重码时按反引号 `` ` `` + 1~2 位形码快速筛字。
//!
//! 例如：输入 `ni` 后按 `` `r ``（单人旁），直接把「你」置顶；按 `` `d ``（三点水），直接把「泥」置顶。
//! 支持加载外部纯文本形码表（`~/.config/pliers/aux.txt` 或 `[engine] aux_table`），兼容
//! `字<TAB>码`、`字<TAB>码1 码2`、`字=码`（小鹤音形 / 万象辅助码格式），并内置常用高频重码单字的小鹤形码兜底。

use std::collections::HashMap;
use std::path::Path;

/// 内置高频重码单字小鹤形码表（首码=部首/大字根，次码=余部/末笔，开箱即用；外部表可任意扩充覆盖）
const BUILTIN_FLYPY_AUX: &str = r#"
你 rx
尼 ub
泥 dv
妮 nv
拟 fy
逆 vz
呢 kb
的 bu
得 ri
地 ty
底 gd
低 rd
弟 bd
第 zv
递 vz
是 ro
事 oh
时 rc
市 wj
式 gd
室 bt
世 oe
试 yg
视 ue
势 fl
在 tu
再 hk
载 iu
灾 bh
他 ry
她 ny
它 bb
塔 tk
踏 zg
和 kh
河 dk
合 rk
何 rk
核 mh
盒 rm
荷 ck
以 ru
已 jj
意 lx
义 dv
议 yy
易 rw
亿 ry
医 ku
依 ry
移 hd
为 dv
位 rl
未 hm
味 kw
围 kw
维 sv
委 hn
卫 jh
危 dv
中 ko
重 qh
种 hz
众 rr
终 sd
钟 jz
忠 kx
期 qy
其 gb
起 zj
气 pv
企 ru
器 kk
奇 dk
齐 wv
弃 wc
汽 dq
系 pv
细 st
戏 yg
西 he
希 xj
息 zx
吸 kj
喜 uk
习 vd
洗 dx
清 dq
青 fy
轻 iq
情 xq
请 yq
晴 rq
倾 rq
庆 gd
源 dy
原 iy
元 eo
员 kb
园 ky
圆 ky
远 vz
愿 ix
院 ey
援 fy
不 hd
部 lk
步 vu
布 uj
补 ub
捕 ff
簿 zv
我 pq
握 fw
卧 ib
沃 dy
窝 br
好 nz
号 kk
浩 dg
耗 lm
毫 wm
豪 wu
吗 km
马 vg
妈 nm
码 um
骂 kk
麻 gm
看 um
刊 gk
勘 qf
砍 uq
堪 tf
到 vd
道 vz
倒 rd
岛 up
导 sc
盗 dm
刀 vp
就 wj
旧 io
救 qk
究 bj
酒 dy
久 pv
纠 sv
有 uy
友 uy
又 vp
右 uk
由 uo
油 dy
游 df
邮 yk
优 ry
犹 qy
经 sj
京 wx
精 mj
景 rx
警 cy
静 fq
净 db
镜 jx
境 tx
竞 lx
做 rg
作 rv
坐 rt
座 gt
左 ug
昨 rv
佐 rg
工 hh
公 bs
功 gl
共 cb
供 rg
宫 bk
攻 gk
红 sg
宏 bg
洪 dg
弘 sg
鸿 dn
生 ph
声 uu
升 pu
省 um
胜 yq
圣 yt
盛 im
剩 hv
可 dk
科 hd
克 uk
客 bk
刻 wd
课 yg
渴 dr
壳 uj
能 sb
农 bg
浓 dn
弄 wc
进 vj
近 vj
金 rv
今 rv
仅 ry
紧 iu
尽 ub
禁 mm
劲 yl
津 dy
行 rr
形 kp
型 ku
星 ru
兴 bb
性 xu
姓 nu
幸 tu
杏 mk
醒 yx
分 bd
份 rf
粉 mf
纷 sf
奋 dt
愤 xf
粪 mb
氛 qf
面 hk
免 dv
棉 mb
眠 mm
绵 sb
勉 dl
缅 sm
"#;

/// 已加载到内存的单字辅助码映射表（`char -> Vec<String>`）
#[derive(Debug, Clone, Default)]
pub struct AuxTable {
    map: HashMap<char, Vec<String>>,
}

impl AuxTable {
    /// 加载内置常用小鹤形码表，并叠加可选外部辅助码文件（外部表条目优先覆盖同字内置码）
    pub fn load(external_path: Option<&Path>) -> Self {
        let mut table = Self::default();
        let mut overridden = std::collections::HashSet::new();
        if let Some(path) = external_path
            && path.exists()
        {
            match std::fs::read_to_string(path) {
                Ok(text) => {
                    table.insert_from_text(&text, None);
                    overridden.extend(table.map.keys().copied());
                }
                Err(e) => eprintln!("pliers: 读取辅助码表 {} 失败：{e}", path.display()),
            }
        }
        table.insert_from_text(BUILTIN_FLYPY_AUX, Some(&overridden));
        table
    }

    /// 仅从给定文本构建（单元测试用）
    #[cfg(test)]
    pub fn from_text(text: &str) -> Self {
        let mut table = Self::default();
        table.insert_from_text(text, None);
        table
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    fn insert_from_text(&mut self, text: &str, skip: Option<&std::collections::HashSet<char>>) {
        let mut in_yaml_header = false;
        for raw in text.lines() {
            let line = raw.trim();
            if line == "---" {
                in_yaml_header = true;
                continue;
            }
            if line == "..." {
                in_yaml_header = false;
                continue;
            }
            if in_yaml_header || line.is_empty() || line.starts_with('#') {
                continue;
            }
            // 支持 `字<TAB>码1 码2`、`字 码1 码2`、`字=码1,码2`
            let (head, rest) = if let Some((a, b)) = line.split_once('\t') {
                (a.trim(), b.trim())
            } else if let Some((a, b)) = line.split_once('=') {
                (a.trim(), b.trim())
            } else if let Some((a, b)) = line.split_once(' ') {
                (a.trim(), b.trim())
            } else {
                continue;
            };
            let mut chars = head.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                continue;
            };
            if skip.is_some_and(|set| set.contains(&ch)) {
                continue;
            }
            for token in rest.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
                let code = token.trim().to_ascii_lowercase();
                if !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase()) {
                    let entry = self.map.entry(ch).or_default();
                    if !entry.contains(&code) {
                        entry.push(code);
                    }
                }
            }
        }
    }

    /// 单个汉字是否匹配形码前缀 `filter`（小写 ASCII，如 `"r"` 匹配 `"rx"`）
    pub fn matches_char(&self, ch: char, filter: &str) -> bool {
        if filter.is_empty() {
            return true;
        }
        let Some(codes) = self.map.get(&ch) else {
            return false;
        };
        codes.iter().any(|code| code.starts_with(filter))
    }

    /// 候选词是否匹配辅助码 `filter`：
    /// - 单字：要求该字匹配 `filter`；
    /// - 多字词：匹配首字或尾字，或者两码分别匹配首字首码+尾字首码（小鹤词组辅助习惯）。
    pub fn matches_word(&self, word: &str, filter: &str) -> bool {
        if filter.is_empty() {
            return true;
        }
        let mut chars = word.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        let Some(last) = chars.next_back() else {
            return self.matches_char(first, filter);
        };
        if self.matches_char(first, filter) || self.matches_char(last, filter) {
            return true;
        }
        if filter.len() == 2 {
            let mut bytes = filter.chars();
            if let (Some(a), Some(b)) = (bytes.next(), bytes.next()) {
                let mut s1 = [0u8; 4];
                let mut s2 = [0u8; 4];
                return self.matches_char(first, a.encode_utf8(&mut s1))
                    && self.matches_char(last, b.encode_utf8(&mut s2));
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 内置小鹤形码能区分高频同音单字() {
        let aux = AuxTable::load(None);
        assert!(aux.matches_char('你', "r"));
        assert!(aux.matches_char('你', "rx"));
        assert!(!aux.matches_char('泥', "r"));
        assert!(aux.matches_char('泥', "d"));
        assert!(aux.matches_char('妮', "n"));
        assert!(aux.matches_char('拟', "f"));
    }

    #[test]
    fn 支持多种纯文本格式与词组首尾码匹配() {
        let aux = AuxTable::from_text(
            r#"
---
name: demo
...
# 注释
你	rx
好=nz,nv
泥 dv
"#,
        );
        assert!(aux.matches_word("你", "rx"));
        assert!(aux.matches_word("好", "nv"));
        assert!(aux.matches_word("你好", "rn")); // 首字 r + 尾字 n
        assert!(aux.matches_word("你好", "nz")); // 尾字匹配
        assert!(!aux.matches_word("你好", "dd"));
    }

    #[test]
    fn 外部辅助码表覆盖同字内置码而不残留旧码() {
        let dir = std::env::temp_dir().join(format!("pliers-aux-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("aux.txt");
        std::fs::write(&file, "你\tzz\n").unwrap();

        let aux = AuxTable::load(Some(&file));
        let _ = std::fs::remove_dir_all(&dir);

        assert!(aux.matches_char('你', "zz"));
        assert!(
            !aux.matches_char('你', "rx"),
            "外部重定义后不应混入旧内置码"
        );
        // 未覆盖的其他内置高频字保持可用
        assert!(aux.matches_char('泥', "dv"));
    }
}
