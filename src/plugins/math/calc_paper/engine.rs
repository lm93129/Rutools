//! 计算稿纸高精度求值引擎（P2-1：192-bit 内部精度 / 32 位有效数字十进制输出 + P2-2：`:=` 动态变量）。
//!
//! 绝不经由 `f64` 中转解析、计算或格式化；`calc.rs`（f64）保持不变以服务 `calculator` 与主搜索。

use std::collections::HashMap;

use astro_float::{BigFloat, Consts, Radix, RoundingMode, Sign};

use super::model::CalcPaper;

/// 中间计算精度（192 bit ≈ 57.8 位十进制，为 32 位有效数字输出留出充足保护位）。
const WORK_PREC: usize = 192;
/// 最终结果四舍五入保留的有效数字位数。
const DISPLAY_SIG_DIGITS: usize = 32;
/// 科学计数法上阈值（指数 >= 32 才切换科学计数法，确保 30 位大整数完整十进制展示）。
const SCI_HIGH_EXP: i64 = 32;
/// 科学计数法下阈值（指数 < -9 时切换科学计数法）。
const SCI_LOW_EXP: i64 = -9;
/// 整数快速幂的最大指数绝对值。
const MAX_FAST_POW_EXP: i64 = 1_000_000;
/// 阶乘最大输入。
const MAX_FACTORIAL: u64 = 1_000;

/// 单行求值成功结果：无逗号纯文本与千分位显示文本分离。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evaluated {
    /// 复制、Enter 带入、搜索用的无逗号纯文本。
    pub plain: String,
    /// 界面右对齐显示的千分位文本。
    pub display: String,
}

/// 单行求值状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineEval {
    Empty,
    Value(Evaluated),
    Error(String),
}

impl LineEval {
    pub fn plain(&self) -> Option<&str> {
        match self {
            LineEval::Value(v) => Some(&v.plain),
            _ => None,
        }
    }
}

/// 对表达式做求值前规范化（绝不改写输入框原文）：
/// - 去首尾空白；全角括号转半角；`×÷−` 转 `*/-`；
/// - 仅删除夹在两个 ASCII 数字之间的千分位 `,`。
pub fn normalize_expression(input: &str) -> String {
    let trimmed = input.trim();
    let replaced: Vec<char> = trimmed
        .chars()
        .map(|c| match c {
            '（' => '(',
            '）' => ')',
            '×' => '*',
            '÷' => '/',
            '−' => '-',
            _ => c,
        })
        .collect();
    let mut out = String::with_capacity(replaced.len());
    for (i, &c) in replaced.iter().enumerate() {
        if c == ','
            && i > 0
            && i + 1 < replaced.len()
            && replaced[i - 1].is_ascii_digit()
            && replaced[i + 1].is_ascii_digit()
        {
            continue;
        }
        out.push(c);
    }
    out
}

/// 只在科学计数法 `e/E` 之前的整数部分从右往左每 3 位插入千分位逗号。
pub fn group_thousands(plain: &str) -> String {
    let (coeff, exp_part) = match plain.find(['e', 'E']) {
        Some(idx) => (&plain[..idx], &plain[idx..]),
        None => (plain, ""),
    };
    let (sign, rest) = if let Some(s) = coeff.strip_prefix('-') {
        ("-", s)
    } else if let Some(s) = coeff.strip_prefix('+') {
        ("+", s)
    } else {
        ("", coeff)
    };
    let (int_part, frac_part) = match rest.find('.') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if int_part.len() <= 3 || !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return plain.to_string();
    }
    let mut grouped = String::with_capacity(int_part.len() + int_part.len() / 3);
    let len = int_part.len();
    for (i, ch) in int_part.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{sign}{grouped}{frac_part}{exp_part}")
}

/// 判断是否为保留的内置函数或常量名（不区分大小写）。
fn is_reserved_name(name: &str) -> bool {
    matches!(
        name.to_lowercase().as_str(),
        "pi" | "π"
            | "e"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "sqrt"
            | "ln"
            | "log"
            | "abs"
            | "exp"
            | "floor"
            | "ceil"
            | "round"
    )
}

/// 校验变量名：Unicode 字母或 `_` 开头，后续字母/数字/`_`，不允许保留名。
fn validate_var_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err("变量名不能为空".to_string());
    };
    if !(first.is_alphabetic() || first == '_') {
        return Err(format!("非法变量名：{name}"));
    }
    if !chars.all(|c| c.is_alphanumeric() || c == '_') {
        return Err(format!("非法变量名：{name}"));
    }
    if is_reserved_name(name) {
        return Err(format!("不能使用保留名称作为变量：{name}"));
    }
    Ok(())
}

/// 计算单行表达式（无变量环境）。
#[cfg(test)]
pub fn evaluate_line(expr: &str, degrees: bool) -> Result<Evaluated, String> {
    let mut cc = Consts::new().map_err(|_| "初始化数学常量失败".to_string())?;
    let mut env = HashMap::new();
    evaluate_line_with_env(expr, degrees, &mut env, &mut cc)
}

/// 顺序计算整张稿纸的所有行（清空环境从第 1 行重算，确保编辑上游行立即联动下游）。
pub fn evaluate_paper(paper: &CalcPaper, degrees: bool) -> Vec<LineEval> {
    let Ok(mut cc) = Consts::new() else {
        return paper
            .lines
            .iter()
            .map(|l| {
                if l.expression.trim().is_empty() {
                    LineEval::Empty
                } else {
                    LineEval::Error("初始化数学常量失败".to_string())
                }
            })
            .collect();
    };
    let mut env: HashMap<String, BigFloat> = HashMap::new();
    paper
        .lines
        .iter()
        .map(|line| {
            if line.expression.trim().is_empty() {
                LineEval::Empty
            } else {
                match evaluate_line_with_env(&line.expression, degrees, &mut env, &mut cc) {
                    Ok(v) => LineEval::Value(v),
                    Err(msg) => LineEval::Error(msg),
                }
            }
        })
        .collect()
}

fn evaluate_line_with_env(
    raw: &str,
    degrees: bool,
    env: &mut HashMap<String, BigFloat>,
    cc: &mut Consts,
) -> Result<Evaluated, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入算式".to_string());
    }
    let assignment = if let Some(pos) = trimmed.find(":=") {
        let lhs = trimmed[..pos].trim();
        let rhs = trimmed[pos + 2..].trim();
        if rhs.contains(":=") {
            return Err("赋值运算符 := 只能出现一次".to_string());
        }
        validate_var_name(lhs)?;
        if rhs.is_empty() {
            env.remove(lhs);
            return Err("赋值右侧不能为空".to_string());
        }
        Some((lhs.to_string(), rhs))
    } else {
        None
    };

    let expr_str = assignment.as_ref().map_or(trimmed, |(_, rhs)| *rhs);
    let normalized = normalize_expression(expr_str);
    let result = eval_expr(&normalized, degrees, env, cc);
    match (&assignment, result) {
        (Some((var_name, _)), Ok(val)) => {
            let formatted = format_bigfloat(&val, cc)?;
            env.insert(var_name.clone(), val);
            let display = group_thousands(&formatted);
            Ok(Evaluated {
                plain: formatted,
                display,
            })
        }
        (Some((var_name, _)), Err(err)) => {
            // 赋值出错后移除旧绑定，避免后续行继续引用过期值。
            env.remove(var_name);
            Err(err)
        }
        (None, Ok(val)) => {
            let formatted = format_bigfloat(&val, cc)?;
            let display = group_thousands(&formatted);
            Ok(Evaluated {
                plain: formatted,
                display,
            })
        }
        (None, Err(err)) => Err(err),
    }
}

fn eval_expr(
    input: &str,
    degrees: bool,
    env: &HashMap<String, BigFloat>,
    cc: &mut Consts,
) -> Result<BigFloat, String> {
    let mut parser = Parser {
        chars: input.chars().collect(),
        pos: 0,
        degrees,
        env,
        cc,
    };
    parser.skip_ws();
    if parser.pos >= parser.chars.len() {
        return Err("请输入算式".to_string());
    }
    let value = parser.expr()?;
    parser.skip_ws();
    if parser.pos != parser.chars.len() {
        return Err(format!("无法解析：{}", parser.rest()));
    }
    check_finite(&value)?;
    Ok(value)
}

fn check_finite(value: &BigFloat) -> Result<(), String> {
    if value.is_nan() || value.is_inf() {
        return Err("结果超出范围".to_string());
    }
    Ok(())
}

fn bf_zero() -> BigFloat {
    BigFloat::from_word(0, WORK_PREC)
}

fn bf_one() -> BigFloat {
    BigFloat::from_word(1, WORK_PREC)
}

fn bf_from_i64(n: i64) -> BigFloat {
    let abs = BigFloat::from_u64(n.unsigned_abs(), WORK_PREC);
    if n < 0 { abs.neg() } else { abs }
}

/// 尝试将精确的整数 `BigFloat` 转为 `i64`（仅当 `|x| <= MAX_FAST_POW_EXP`）。
fn to_small_exact_int(x: &BigFloat) -> Option<i64> {
    if x.is_nan() || x.is_inf() || !x.is_int() {
        return None;
    }
    if x.is_zero() {
        return Some(0);
    }
    let limit = BigFloat::from_u64(MAX_FAST_POW_EXP as u64, WORK_PREC);
    if x.abs_cmp(&limit)? > 0 {
        return None;
    }
    let mut cc = Consts::new().ok()?;
    let (sign, digits, exp) = x
        .convert_to_radix(Radix::Dec, RoundingMode::ToEven, &mut cc)
        .ok()?;
    // 整数的十进制表示：0.digits * 10^exp，整数位数即 exp。
    let mut acc = 0i64;
    let total_digits = exp as i64;
    if !(0..=18).contains(&total_digits) {
        return None;
    }
    for i in 0..(total_digits as usize) {
        let d = digits.get(i).copied().unwrap_or(0) as i64;
        acc = acc.checked_mul(10)?.checked_add(d)?;
    }
    Some(if sign == Sign::Neg { -acc } else { acc })
}

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    degrees: bool,
    env: &'a HashMap<String, BigFloat>,
    cc: &'a mut Consts,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while self.chars.get(self.pos).is_some_and(|c| c.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_ws();
        self.chars.get(self.pos).copied()
    }

    fn rest(&self) -> String {
        self.chars[self.pos..].iter().collect()
    }

    fn expr(&mut self) -> Result<BigFloat, String> {
        let mut value = self.term()?;
        loop {
            match self.peek() {
                Some('+') => {
                    self.pos += 1;
                    let rhs = self.term()?;
                    value = value.add(&rhs, WORK_PREC, RoundingMode::ToEven);
                    check_finite(&value)?;
                }
                Some('-') => {
                    self.pos += 1;
                    let rhs = self.term()?;
                    value = value.sub(&rhs, WORK_PREC, RoundingMode::ToEven);
                    check_finite(&value)?;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn term(&mut self) -> Result<BigFloat, String> {
        let mut value = self.unary()?;
        loop {
            match self.peek() {
                Some('*') => {
                    self.pos += 1;
                    let rhs = self.unary()?;
                    value = value.mul(&rhs, WORK_PREC, RoundingMode::ToEven);
                    check_finite(&value)?;
                }
                Some('/') => {
                    self.pos += 1;
                    let rhs = self.unary()?;
                    if rhs.is_zero() {
                        return Err("不能除以 0".to_string());
                    }
                    value = value.div(&rhs, WORK_PREC, RoundingMode::ToEven);
                    check_finite(&value)?;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<BigFloat, String> {
        match self.peek() {
            Some('-') => {
                self.pos += 1;
                Ok(self.unary()?.neg())
            }
            Some('+') => {
                self.pos += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Result<BigFloat, String> {
        let base = self.postfix()?;
        if self.peek() == Some('^') {
            self.pos += 1;
            let exponent = self.unary()?;
            self.pow_val(&base, &exponent)
        } else {
            Ok(base)
        }
    }

    fn pow_val(&mut self, base: &BigFloat, exp: &BigFloat) -> Result<BigFloat, String> {
        if let Some(n) = to_small_exact_int(exp) {
            if n == 0 {
                return Ok(bf_one());
            }
            if n < 0 && base.is_zero() {
                return Err("不能除以 0".to_string());
            }
            let mag = n.unsigned_abs() as usize;
            let mut val = base.powi(mag, WORK_PREC, RoundingMode::ToEven);
            if n < 0 {
                val = bf_one().div(&val, WORK_PREC, RoundingMode::ToEven);
            }
            check_finite(&val)?;
            return Ok(val);
        }
        if base.is_negative() && !base.is_zero() {
            return Err("负数不能做非整数次幂".to_string());
        }
        if base.is_zero() {
            if exp.is_negative() {
                return Err("不能除以 0".to_string());
            }
            return Ok(bf_zero());
        }
        let val = base.pow(exp, WORK_PREC, RoundingMode::ToEven, self.cc);
        check_finite(&val)?;
        Ok(val)
    }

    fn postfix(&mut self) -> Result<BigFloat, String> {
        let mut value = self.primary()?;
        while self.peek() == Some('!') {
            self.pos += 1;
            value = factorial(&value)?;
        }
        Ok(value)
    }

    fn primary(&mut self) -> Result<BigFloat, String> {
        match self.peek() {
            Some('(') => {
                self.pos += 1;
                let value = self.expr()?;
                if self.peek() != Some(')') {
                    return Err("缺少右括号".to_string());
                }
                self.pos += 1;
                Ok(value)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => self.number(),
            Some(c) if c.is_alphabetic() || c == '_' => self.name(),
            Some(c) => Err(format!("无法识别：{c}")),
            None => Err("算式不完整".to_string()),
        }
    }

    fn number(&mut self) -> Result<BigFloat, String> {
        let start = self.pos;
        let mut seen_dot = false;
        let mut has_digits = false;
        while let Some(c) = self.chars.get(self.pos).copied() {
            if c.is_ascii_digit() {
                has_digits = true;
                self.pos += 1;
            } else if c == '.' && !seen_dot {
                seen_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if !has_digits {
            return Err("数字不合法：.".to_string());
        }
        // 仅在紧跟数字的 e/E 后确实是可选符号+数字时按科学计数法字面量解析。
        if matches!(self.chars.get(self.pos), Some('e' | 'E')) {
            let mut look = self.pos + 1;
            if matches!(self.chars.get(look), Some('+' | '-')) {
                look += 1;
            }
            let exp_digits_start = look;
            while self.chars.get(look).is_some_and(char::is_ascii_digit) {
                look += 1;
            }
            if look > exp_digits_start {
                self.pos = look;
            }
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        let val = BigFloat::parse(&text, Radix::Dec, WORK_PREC, RoundingMode::ToEven, self.cc);
        if val.is_nan() {
            return Err(format!("数字不合法：{text}"));
        }
        check_finite(&val)?;
        Ok(val)
    }

    fn name(&mut self) -> Result<BigFloat, String> {
        let start = self.pos;
        while let Some(c) = self.chars.get(self.pos).copied() {
            if c.is_alphanumeric() || c == '_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let raw_name: String = self.chars[start..self.pos].iter().collect();
        let lower = raw_name.to_lowercase();

        if self.peek() == Some('(') {
            self.pos += 1;
            let arg = self.expr()?;
            if self.peek() != Some(')') {
                return Err("缺少右括号".to_string());
            }
            self.pos += 1;
            return apply_func(&lower, &arg, self.degrees, self.cc);
        }

        match lower.as_str() {
            "pi" | "π" => return Ok(self.cc.pi(WORK_PREC, RoundingMode::ToEven)),
            "e" => return Ok(self.cc.e(WORK_PREC, RoundingMode::ToEven)),
            _ => {}
        }

        if let Some(val) = self.env.get(&raw_name) {
            return Ok(val.clone());
        }
        Err(format!("未知变量：{raw_name}"))
    }
}

fn deg_to_rad(x: &BigFloat, cc: &mut Consts) -> BigFloat {
    let pi = cc.pi(WORK_PREC, RoundingMode::ToEven);
    let c180 = BigFloat::from_word(180, WORK_PREC);
    x.mul(&pi, WORK_PREC, RoundingMode::ToEven)
        .div(&c180, WORK_PREC, RoundingMode::ToEven)
}

fn rad_to_deg(x: &BigFloat, cc: &mut Consts) -> BigFloat {
    let pi = cc.pi(WORK_PREC, RoundingMode::ToEven);
    let c180 = BigFloat::from_word(180, WORK_PREC);
    x.mul(&c180, WORK_PREC, RoundingMode::ToEven)
        .div(&pi, WORK_PREC, RoundingMode::ToEven)
}

/// 若 `degrees` 模式下输入是 90° 的精确整数倍，返回 `rem_euclid(4)`（0/1/2/3）。
fn exact_quadrant_deg(x: &BigFloat) -> Option<i64> {
    let c90 = BigFloat::from_word(90, WORK_PREC);
    let q = x.div(&c90, WORK_PREC, RoundingMode::ToEven);
    let n = to_small_exact_int(&q)?;
    // 用 n * 90 与原值比对，防止接近 90 的小数误判。
    let check = bf_from_i64(n).mul(&c90, WORK_PREC, RoundingMode::ToEven);
    if check.cmp(x) == Some(0) {
        Some(n.rem_euclid(4))
    } else {
        None
    }
}

/// 按 half-away-from-zero 对 `BigFloat` 做整数舍入（与 f64 `round` 一致）。
fn round_half_away(x: &BigFloat) -> BigFloat {
    let half = BigFloat::from_word(1, WORK_PREC).div(
        &BigFloat::from_word(2, WORK_PREC),
        WORK_PREC,
        RoundingMode::ToEven,
    );
    if x.is_negative() {
        x.sub(&half, WORK_PREC, RoundingMode::ToEven).ceil()
    } else {
        x.add(&half, WORK_PREC, RoundingMode::ToEven).floor()
    }
}

fn apply_func(
    name: &str,
    x: &BigFloat,
    degrees: bool,
    cc: &mut Consts,
) -> Result<BigFloat, String> {
    let one = bf_one();
    let value = match name {
        "sin" => {
            if degrees && let Some(q) = exact_quadrant_deg(x) {
                return Ok(match q {
                    0 | 2 => bf_zero(),
                    1 => one,
                    _ => one.neg(),
                });
            }
            let r = if degrees {
                deg_to_rad(x, cc)
            } else {
                x.clone()
            };
            r.sin(WORK_PREC, RoundingMode::ToEven, cc)
        }
        "cos" => {
            if degrees && let Some(q) = exact_quadrant_deg(x) {
                return Ok(match q {
                    0 => one,
                    2 => one.neg(),
                    _ => bf_zero(),
                });
            }
            let r = if degrees {
                deg_to_rad(x, cc)
            } else {
                x.clone()
            };
            r.cos(WORK_PREC, RoundingMode::ToEven, cc)
        }
        "tan" => {
            if degrees && let Some(q) = exact_quadrant_deg(x) {
                return match q {
                    0 | 2 => Ok(bf_zero()),
                    _ => Err("tan 在该角度无定义".to_string()),
                };
            }
            let r = if degrees {
                deg_to_rad(x, cc)
            } else {
                x.clone()
            };
            r.tan(WORK_PREC, RoundingMode::ToEven, cc)
        }
        "asin" => {
            if x.abs_cmp(&one).is_some_and(|c| c > 0) {
                return Err("输入需在 [-1, 1] 范围内".to_string());
            }
            let r = x.asin(WORK_PREC, RoundingMode::ToEven, cc);
            if degrees { rad_to_deg(&r, cc) } else { r }
        }
        "acos" => {
            if x.abs_cmp(&one).is_some_and(|c| c > 0) {
                return Err("输入需在 [-1, 1] 范围内".to_string());
            }
            let r = x.acos(WORK_PREC, RoundingMode::ToEven, cc);
            if degrees { rad_to_deg(&r, cc) } else { r }
        }
        "atan" => {
            let r = x.atan(WORK_PREC, RoundingMode::ToEven, cc);
            if degrees { rad_to_deg(&r, cc) } else { r }
        }
        "sqrt" => {
            if x.is_negative() && !x.is_zero() {
                return Err("负数不能开平方".to_string());
            }
            x.sqrt(WORK_PREC, RoundingMode::ToEven)
        }
        "ln" => {
            if x.is_zero() || x.is_negative() {
                return Err("ln 需要正数".to_string());
            }
            x.ln(WORK_PREC, RoundingMode::ToEven, cc)
        }
        "log" => {
            if x.is_zero() || x.is_negative() {
                return Err("log 需要正数".to_string());
            }
            x.log10(WORK_PREC, RoundingMode::ToEven, cc)
        }
        "abs" => x.abs(),
        "exp" => x.exp(WORK_PREC, RoundingMode::ToEven, cc),
        "floor" => x.floor(),
        "ceil" => x.ceil(),
        "round" => round_half_away(x),
        _ => return Err(format!("未知函数：{name}")),
    };
    check_finite(&value)?;
    Ok(value)
}

fn factorial(value: &BigFloat) -> Result<BigFloat, String> {
    if value.is_zero() {
        return Ok(bf_one());
    }
    if value.is_negative() || !value.is_int() {
        return Err("阶乘需要非负整数".to_string());
    }
    let Some(n) = to_small_exact_int(value) else {
        return Err("阶乘过大".to_string());
    };
    if n < 0 {
        return Err("阶乘需要非负整数".to_string());
    }
    let n = n as u64;
    if n > MAX_FACTORIAL {
        return Err("阶乘过大".to_string());
    }
    let mut acc = bf_one();
    for i in 2..=n {
        let factor = BigFloat::from_u64(i, WORK_PREC);
        acc = acc.mul(&factor, WORK_PREC, RoundingMode::ToEven);
    }
    check_finite(&acc)?;
    Ok(acc)
}

/// 把 `BigFloat` 格式化为最多 32 位有效数字的标准十进制文本（去尾零与孤立小数点，`-0 → 0`）。
pub fn format_bigfloat(value: &BigFloat, cc: &mut Consts) -> Result<String, String> {
    check_finite(value)?;
    if value.is_zero() {
        return Ok("0".to_string());
    }
    let (sign, mut digits, exp) = value
        .convert_to_radix(Radix::Dec, RoundingMode::ToEven, cc)
        .map_err(|_| "结果超出范围".to_string())?;
    // 去掉前导 0 并同步指数调整（正常情况不会出现，防御性处理）。
    while digits.first() == Some(&0) {
        digits.remove(0);
    }
    if digits.is_empty() {
        return Ok("0".to_string());
    }
    // astro-float: 数值 = 0.digits * 10^exp (doc 示例: 0.00012345678 => digits=[1,2,3,...], exp=-3)，
    // 所以科学计数法 d0.d1... * 10^sci_exp 的指数 = exp - 1。
    let mut sci_exp = exp as i64 - 1;

    // 32 位有效数字 half-up（>=5 进位）舍入。
    if digits.len() > DISPLAY_SIG_DIGITS {
        let round_up = digits[DISPLAY_SIG_DIGITS] >= 5;
        digits.truncate(DISPLAY_SIG_DIGITS);
        if round_up {
            let mut carry = 1u8;
            for d in digits.iter_mut().rev() {
                let sum = *d + carry;
                if sum >= 10 {
                    *d = 0;
                    carry = 1;
                } else {
                    *d = sum;
                    carry = 0;
                    break;
                }
            }
            if carry > 0 {
                digits.insert(0, 1);
                digits.truncate(DISPLAY_SIG_DIGITS);
                sci_exp += 1;
            }
        }
    }

    // 去除有效数字尾部 0。
    while digits.len() > 1 && digits.last() == Some(&0) {
        digits.pop();
    }

    // 极小正/负舍入后若全为 0，归一化为 "0"。
    if digits.iter().all(|&d| d == 0) {
        return Ok("0".to_string());
    }

    let neg_prefix = if sign == Sign::Neg { "-" } else { "" };
    if !(SCI_LOW_EXP..SCI_HIGH_EXP).contains(&sci_exp) {
        let mut s = String::with_capacity(digits.len() + 12);
        s.push_str(neg_prefix);
        s.push((b'0' + digits[0]) as char);
        if digits.len() > 1 {
            s.push('.');
            for &d in &digits[1..] {
                s.push((b'0' + d) as char);
            }
        }
        s.push('e');
        s.push_str(&sci_exp.to_string());
        return Ok(s);
    }

    // 纯十进制输出。
    let mut s = String::with_capacity(digits.len().max((sci_exp.unsigned_abs() as usize) + 4));
    s.push_str(neg_prefix);
    if sci_exp < 0 {
        s.push_str("0.");
        let zeros = (-sci_exp - 1) as usize;
        for _ in 0..zeros {
            s.push('0');
        }
        for &d in &digits {
            s.push((b'0' + d) as char);
        }
    } else {
        let int_len = sci_exp as usize + 1;
        if int_len >= digits.len() {
            for &d in &digits {
                s.push((b'0' + d) as char);
            }
            for _ in 0..(int_len - digits.len()) {
                s.push('0');
            }
        } else {
            for &d in &digits[..int_len] {
                s.push((b'0' + d) as char);
            }
            s.push('.');
            for &d in &digits[int_len..] {
                s.push((b'0' + d) as char);
            }
        }
    }

    // 去小数尾随 0 与孤立小数点。
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        Ok("0".to_string())
    } else {
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::math::calc_paper::model::CalcLine;

    fn make_paper(exprs: &[&str]) -> CalcPaper {
        CalcPaper {
            id: "paper-1".to_string(),
            label: "test".to_string(),
            created_at: 0,
            updated_at: 0,
            locked: false,
            lines: exprs
                .iter()
                .enumerate()
                .map(|(i, e)| CalcLine {
                    key: i as u64 + 1,
                    expression: e.to_string(),
                    remark: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn normalizes_expression_without_touching_function_commas() {
        assert_eq!(
            normalize_expression(" （1,234.5×2）÷2−1 "),
            "(1234.5*2)/2-1"
        );
        assert_eq!(normalize_expression("1,234,567+2"), "1234567+2");
        assert_eq!(normalize_expression("foo(1, 2)"), "foo(1, 2)");
    }

    #[test]
    fn group_thousands_handles_sign_decimal_and_exponent() {
        assert_eq!(group_thousands("1942"), "1,942");
        assert_eq!(group_thousands("1234567.89"), "1,234,567.89");
        assert_eq!(group_thousands("-1234.5"), "-1,234.5");
        assert_eq!(group_thousands("0.123456"), "0.123456");
        assert_eq!(group_thousands("1.000000e13"), "1.000000e13");
        assert_eq!(
            group_thousands("123456789012345678901234567891"),
            "123,456,789,012,345,678,901,234,567,891"
        );
    }

    #[test]
    fn precedence_functions_and_errors_match_contract() {
        assert_eq!(evaluate_line("sqrt(16)+2", true).unwrap().plain, "6");
        assert_eq!(evaluate_line("sin(30)", true).unwrap().plain, "0.5");
        assert_eq!(evaluate_line("cos(60)", true).unwrap().plain, "0.5");
        assert_eq!(evaluate_line("cos(90)", true).unwrap().plain, "0");
        assert_eq!(evaluate_line("sin(pi/2)", false).unwrap().plain, "1");
        assert_eq!(evaluate_line("2^3^2", true).unwrap().plain, "512");
        assert_eq!(evaluate_line("-2^2", true).unwrap().plain, "-4");
        assert_eq!(evaluate_line("(-2)^3", true).unwrap().plain, "-8");
        assert_eq!(evaluate_line("2*-3", true).unwrap().plain, "-6");
        assert_eq!(evaluate_line("5!", true).unwrap().plain, "120");
        assert_eq!(evaluate_line("log(100)", true).unwrap().plain, "2");
        assert_eq!(evaluate_line("1,234.5+2", true).unwrap().plain, "1236.5");
        assert_eq!(evaluate_line("1,234.5+2", true).unwrap().display, "1,236.5");
        assert_eq!(evaluate_line("-0", true).unwrap().plain, "0");

        assert!(evaluate_line("1/0", true).is_err());
        assert!(evaluate_line("sqrt(-1)", true).is_err());
        assert!(evaluate_line("ln(0)", true).is_err());
        assert!(evaluate_line("log(-5)", true).is_err());
        assert!(evaluate_line("tan(90)", true).is_err());
        assert!(evaluate_line("asin(2)", true).is_err());
        assert!(evaluate_line("-1.5!", true).is_err());
        assert!(evaluate_line("(1+2", true).is_err());
    }

    #[test]
    fn high_precision_32_significant_digits_regression_suite() {
        assert_eq!(
            evaluate_line("1/3", true).unwrap().plain,
            format!("0.{}", "3".repeat(32))
        );
        assert_eq!(evaluate_line("0.1+0.2", true).unwrap().plain, "0.3");
        let sqrt2 = evaluate_line("sqrt(2)", true).unwrap().plain;
        assert!(
            sqrt2.starts_with("1.4142135623730950488016887242097"),
            "sqrt(2)={sqrt2}"
        );
        let pi_prod = evaluate_line("2651*pi", true).unwrap().plain;
        assert!(
            pi_prod.starts_with("8328.362124666541875164467609074"),
            "2651*pi={pi_prod}"
        );
        assert_eq!(evaluate_line("sin(30)", true).unwrap().plain, "0.5");
        assert_eq!(evaluate_line("sin(pi/2)", false).unwrap().plain, "1");
        assert_eq!(
            evaluate_line("123456789012345678901234567890+1", true)
                .unwrap()
                .plain,
            "123456789012345678901234567891"
        );
    }

    #[test]
    fn variables_support_chinese_redefinition_order_and_errors() {
        // 正常引用与中文名
        let paper = make_paper(&["单价 := 55", "数量 := 888", "单价 * 数量"]);
        let evals = evaluate_paper(&paper, true);
        assert_eq!(evals[0].plain(), Some("55"));
        assert_eq!(evals[1].plain(), Some("888"));
        assert_eq!(evals[2].plain(), Some("48840"));

        // 重定义覆盖旧值；大小写区分
        let redef = make_paper(&["x := 10", "X := 3", "x := 20", "x + X"]);
        let r = evaluate_paper(&redef, true);
        assert_eq!(r[3].plain(), Some("23"));

        // 不支持前向引用
        let fwd = make_paper(&["a + 1", "a := 5"]);
        let f = evaluate_paper(&fwd, true);
        assert!(matches!(&f[0], LineEval::Error(m) if m.contains("未知变量")));
        assert_eq!(f[1].plain(), Some("5"));

        // 赋值右侧出错后，下游报未知变量
        let broken = make_paper(&["k := 1/0", "k + 1"]);
        let b = evaluate_paper(&broken, true);
        assert!(matches!(&b[0], LineEval::Error(_)));
        assert!(matches!(&b[1], LineEval::Error(m) if m.contains("未知变量")));

        // 非法变量名、保留名、多个 :=、不做隐式乘法
        assert!(evaluate_line("1abc := 2", true).is_err());
        assert!(evaluate_line("pi := 3", true).is_err());
        assert!(evaluate_line("sin := 1", true).is_err());
        assert!(evaluate_line("a := b := 1", true).is_err());
        let no_implicit = make_paper(&["x := 3", "2x"]);
        assert!(matches!(
            evaluate_paper(&no_implicit, true)[1],
            LineEval::Error(_)
        ));
    }
}
