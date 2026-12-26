//! 内联快捷计算器与中文数字/金额大写转换（`=` 前缀触发）。
//!
//! 在中文模式下输入 `=128*36` 或 `=(199+299)*0.8`，候选框直接给出：
//! 1. 计算结果（如 `4608` / `398.4`）
//! 2. 完整等式（如 `128*36=4608`）
//! 3. 中文金额大写（如 `肆仟陆佰零捌元整` / `叁佰玖拾捌元肆角`）
//! 4. 中文小写数字（如 `四千六百零八` / `三百九十八点四`）
//! 5. 原始输入兜底

/// 判断字符是否允许进入计算器表达式
pub fn is_expr_char(ch: char) -> bool {
    ch.is_ascii_digit()
        || matches!(ch, '.' | '+' | '-' | '*' | '/' | '%' | '^' | '(' | ')')
}

/// 为以 `=` 开头的缓冲生成计算器候选列表
pub fn candidates(buffer: &str) -> Vec<String> {
    let Some(raw_expr) = buffer.strip_prefix('=') else {
        return Vec::new();
    };
    let expr = raw_expr.trim();
    if expr.is_empty() {
        return vec!["=".to_string()];
    }
    let Some(value) = eval(expr) else {
        return vec![buffer.to_string()];
    };
    let result = format_number(value);
    let mut out = vec![result.clone()];

    let has_operator = expr
        .chars()
        .enumerate()
        .any(|(i, c)| matches!(c, '*' | '/' | '%' | '^' | '(' | ')') || (i > 0 && matches!(c, '+' | '-')));
    if has_operator {
        let eq = format!("{expr}={result}");
        if !out.contains(&eq) {
            out.push(eq);
        }
    }

    if (0.0..1e12).contains(&value) {
        if let Some(rmb) = to_rmb_upper(value)
            && !out.contains(&rmb)
        {
            out.push(rmb);
        }
        if let Some(zh) = to_zh_number(&result)
            && !out.contains(&zh)
        {
            out.push(zh);
        }
    }

    if !out.contains(&buffer.to_string()) {
        out.push(buffer.to_string());
    }
    out
}

/// 递归下降安全四则运算求值（支持 `+ - * / % ^ (...)` 及一元正负号）
pub fn eval(input: &str) -> Option<f64> {
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if bytes.is_empty() {
        return None;
    }
    let mut parser = Parser { bytes: &bytes, pos: 0 };
    let val = parser.parse_expr()?;
    if parser.pos != parser.bytes.len() || !val.is_finite() {
        return None;
    }
    // 消除 -0.0
    Some(if val == 0.0 { 0.0 } else { val })
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_expr(&mut self) -> Option<f64> {
        let mut left = self.parse_term()?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.pos += 1;
            let right = self.parse_term()?;
            left = if op == b'+' {
                left + right
            } else {
                left - right
            };
            if !left.is_finite() {
                return None;
            }
        }
        Some(left)
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut left = self.parse_power()?;
        while let Some(op @ (b'*' | b'/' | b'%')) = self.peek() {
            self.pos += 1;
            let right = self.parse_power()?;
            left = match op {
                b'*' => left * right,
                b'/' => {
                    if right == 0.0 {
                        return None;
                    }
                    left / right
                }
                b'%' => {
                    if right == 0.0 {
                        return None;
                    }
                    left % right
                }
                _ => unreachable!(),
            };
            if !left.is_finite() {
                return None;
            }
        }
        Some(left)
    }

    fn parse_power(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        if self.peek() == Some(b'^') {
            self.pos += 1;
            let exp = self.parse_power()?;
            if exp.abs() > 1000.0 {
                return None;
            }
            let res = base.powf(exp);
            if !res.is_finite() {
                return None;
            }
            return Some(res);
        }
        Some(base)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(b'-') => {
                self.pos += 1;
                Some(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        if self.peek() == Some(b'(') {
            self.pos += 1;
            let val = self.parse_expr()?;
            if self.peek() != Some(b')') {
                return None;
            }
            self.pos += 1;
            return Some(val);
        }
        let start = self.pos;
        let mut has_digit = false;
        let mut has_dot = false;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                has_digit = true;
                self.pos += 1;
            } else if b == b'.' && !has_dot {
                has_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if !has_digit {
            return None;
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f64>()
            .ok()
    }
}

/// 格式化计算结果：消除 IEEE-754 尾数噪点（如 `0.1+0.2` → `0.3`），去掉多余尾零
pub fn format_number(val: f64) -> String {
    if val == 0.0 {
        return "0".to_string();
    }
    if val.abs() < 1e15 {
        let rounded = val.round();
        if (val - rounded).abs() < 1e-9 {
            return format!("{}", rounded as i64);
        }
    }
    // 保留最多 10 位有效小数，并按十进制精度整理（清理 0.30000000004 这类浮点尾巴）
    let s = format!("{val:.10}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

const UPPER_DIGITS: [char; 10] = ['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖'];
const UPPER_UNITS: [&str; 4] = ["", "拾", "佰", "仟"];
const LOWER_DIGITS: [char; 10] = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
const LOWER_UNITS: [&str; 4] = ["", "十", "百", "千"];
const SECTIONS: [&str; 3] = ["", "万", "亿"];

/// 转换四位以内非负整数（0..=9999）为中文读法
fn section_to_zh(n: u64, digits: &[char; 10], units: &[&str; 4], is_highest: bool) -> String {
    let mut out = String::new();
    let d = [
        (n / 1000) as usize,
        ((n / 100) % 10) as usize,
        ((n / 10) % 10) as usize,
        (n % 10) as usize,
    ];
    let mut need_zero = false;
    for (idx, &digit) in d.iter().enumerate() {
        let unit = units[3 - idx];
        if digit == 0 {
            if !out.is_empty() {
                need_zero = true;
            }
        } else {
            if need_zero {
                out.push(digits[0]);
                need_zero = false;
            }
            // 小写数字最高位「10..19」省略首「一」（十、十五）；金额大写保留「壹拾」
            let omit_one = is_highest
                && digits[1] == '一'
                && idx == 2
                && out.is_empty()
                && digit == 1;
            if !omit_one {
                out.push(digits[digit]);
            }
            out.push_str(unit);
        }
    }
    out
}

/// 转换非负整数（< 10^12）为中文数字
fn int_to_zh(n: u64, digits: &[char; 10], units: &[&str; 4]) -> String {
    if n == 0 {
        return digits[0].to_string();
    }
    let parts = [n % 10_000, (n / 10_000) % 10_000, (n / 100_000_000) % 10_000];
    let mut out = String::new();
    let mut need_zero = false;
    for sec in (0..3).rev() {
        let val = parts[sec];
        if val == 0 {
            if !out.is_empty() {
                need_zero = true;
            }
            continue;
        }
        let is_highest = out.is_empty();
        if !is_highest && (need_zero || val < 1000) {
            out.push(digits[0]);
        }
        need_zero = false;
        out.push_str(&section_to_zh(val, digits, units, is_highest));
        out.push_str(SECTIONS[sec]);
    }
    out
}

/// 将非负金额（< 10^12）转换为中文金融大写金额（如 `肆仟陆佰零捌元整`、`壹仟贰佰叁拾肆元伍角`）
pub fn to_rmb_upper(val: f64) -> Option<String> {
    if !(0.0..1e12).contains(&val) || !val.is_finite() {
        return None;
    }
    let cents = (val * 100.0).round() as u64;
    let yuan = cents / 100;
    let jiao = ((cents / 10) % 10) as usize;
    let fen = (cents % 10) as usize;

    let mut out = String::new();
    if yuan > 0 || (jiao == 0 && fen == 0) {
        out.push_str(&int_to_zh(yuan, &UPPER_DIGITS, &UPPER_UNITS));
        out.push('元');
    }
    match (jiao, fen) {
        (0, 0) => out.push('整'),
        (j, 0) => {
            out.push(UPPER_DIGITS[j]);
            out.push('角');
            out.push('整');
        }
        (0, f) => {
            if yuan > 0 {
                out.push('零');
            }
            out.push(UPPER_DIGITS[f]);
            out.push('分');
        }
        (j, f) => {
            out.push(UPPER_DIGITS[j]);
            out.push('角');
            out.push(UPPER_DIGITS[f]);
            out.push('分');
        }
    }
    Some(out)
}

/// 将已格式化的非负十进制数字字符串转为中文小写读法（如 `4608` → `四千六百零八`，`3.14` → `三点一四`）
pub fn to_zh_number(formatted: &str) -> Option<String> {
    let (int_str, frac_str) = match formatted.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (formatted, None),
    };
    let int_val: u64 = int_str.parse().ok()?;
    if int_val >= 1_000_000_000_000 {
        return None;
    }
    let mut out = int_to_zh(int_val, &LOWER_DIGITS, &LOWER_UNITS);
    if let Some(frac) = frac_str
        && !frac.is_empty()
    {
        out.push('点');
        for b in frac.bytes() {
            if b.is_ascii_digit() {
                out.push(LOWER_DIGITS[(b - b'0') as usize]);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 四则运算与括号幂运算准确() {
        assert_eq!(format_number(eval("128*36").unwrap()), "4608");
        assert_eq!(format_number(eval("(199+299)*0.8").unwrap()), "398.4");
        assert_eq!(format_number(eval("0.1+0.2").unwrap()), "0.3");
        assert_eq!(format_number(eval("2^10").unwrap()), "1024");
        assert_eq!(format_number(eval("-5+12%5").unwrap()), "-3");
        assert!(eval("1/0").is_none());
        assert!(eval("12+").is_none());
    }

    #[test]
    fn 中文金额大写与中文数字准确() {
        assert_eq!(to_rmb_upper(4608.0).as_deref(), Some("肆仟陆佰零捌元整"));
        assert_eq!(to_rmb_upper(1234.5).as_deref(), Some("壹仟贰佰叁拾肆元伍角整"));
        assert_eq!(to_rmb_upper(100.05).as_deref(), Some("壹佰元零伍分"));
        assert_eq!(to_rmb_upper(0.0).as_deref(), Some("零元整"));

        assert_eq!(to_zh_number("4608").as_deref(), Some("四千六百零八"));
        assert_eq!(to_zh_number("15").as_deref(), Some("十五"));
        assert_eq!(to_zh_number("3.14").as_deref(), Some("三点一四"));
    }

    #[test]
    fn 生成完整计算器候选() {
        let cands = candidates("=128*36");
        assert_eq!(cands[0], "4608");
        assert_eq!(cands[1], "128*36=4608");
        assert_eq!(cands[2], "肆仟陆佰零捌元整");
        assert_eq!(cands[3], "四千六百零八");
        assert_eq!(cands[4], "=128*36");

        assert_eq!(candidates("="), vec!["="]);
        assert_eq!(candidates("=12+"), vec!["=12+"]);
    }
}
