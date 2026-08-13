//! 数学计算工具模块
//!
//! 提供四则混合运算能力，支持加减乘除和括号。
//! 使用 evalexpr 库进行表达式求值。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use evalexpr::eval_number;
use serde_json::Value;

use crate::tools::ToolBuildContext;

const EXECUTOR_ID: &str = "calculator";

// ─── calculate 工具 ──────────────────────────────────────────

/// 数学计算器工具
///
/// 接收数学表达式字符串，支持加减乘除和括号混合运算，
/// 返回精确计算结果。
pub struct CalculateTool;

impl CalculateTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl FunctionTool for CalculateTool {
    fn name(&self) -> &str {
        "calculate"
    }

    fn description(&self) -> &str {
        "计算数学表达式，支持加减乘除和括号混合运算（如 \"(1+2)*3/4\"、\"100/3\"、\"3.14*2^2\"）。需要精确数值计算时使用，避免大数或复杂运算的心算误差"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "expression",
            "string",
            Some(true),
            "要计算的数学表达式，支持 +、-、*、/、^（幂）、%（取模）和括号，如 \"(100+200)*3/4\"",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let expression = arguments
            .get("expression")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if expression.is_empty() {
            return FunctionToolResult::failure("error: 表达式不能为空", EXECUTOR_ID);
        }

        match evaluate(&expression) {
            Ok(result) => FunctionToolResult::success(
                format!("{} = {}", expression, format_float_result(result)),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(&format!("error: {}", e), EXECUTOR_ID),
        }
    }
}

/// 求值数学表达式
///
/// 先将整数字面量改写为浮点字面量，规避 evalexpr 对 Int/Int 执行整数除法导致的截断
/// （如 (123+456)*7/8 会被算成 506 而非 506.625）；结果必须为有限值（拦截除零产生的 inf）。
fn evaluate(expression: &str) -> Result<f64, String> {
    match eval_number(&to_float_literals(expression)) {
        Ok(result) if result.is_finite() => Ok(result),
        Ok(_) => Err("division by zero or non-finite result".to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// 将表达式中的整数字面量改写为浮点字面量（如 4053 → 4053.0）
///
/// 已有小数点的字面量（3.14）与科学计数法字面量（1e3）原样保留。
fn to_float_literals(expr: &str) -> String {
    let chars: Vec<char> = expr.chars().collect();
    let mut out = String::with_capacity(expr.len() + 8);
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let mut is_float = false;
        if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
            is_float = true;
            i += 1;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
        }
        if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
            let mut j = i + 1;
            if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                j += 1;
            }
            if j < chars.len() && chars[j].is_ascii_digit() {
                is_float = true;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                i = j;
            }
        }
        out.extend(chars[start..i].iter());
        if !is_float {
            out.push_str(".0");
        }
    }
    out
}

/// 格式化浮点计算结果：整数值按整数输出，小数保留精度并去掉尾部多余的零
fn format_float_result(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < i64::MAX as f64 {
        format!("{}", f as i64)
    } else {
        let s = format!("{:.10}", f);
        let s = s.trim_end_matches('0');
        let s = s.trim_end_matches('.');
        s.to_string()
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建数学计算分类的全部工具
pub fn build_tools(_ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    vec![Arc::new(CalculateTool::new())]
}

// ─── 单元测试 ────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn calc(expr: &str) -> String {
        format_float_result(evaluate(expr).unwrap())
    }

    fn calc_err(expr: &str) -> String {
        evaluate(expr).unwrap_err()
    }

    #[test]
    fn test_to_float_literals() {
        assert_eq!(to_float_literals("(123+456)*7/8"), "(123.0+456.0)*7.0/8.0");
        assert_eq!(to_float_literals("3.14*2"), "3.14*2.0");
        assert_eq!(to_float_literals("1e3 + 2"), "1e3 + 2.0");
    }

    #[test]
    fn test_basic_addition() {
        assert_eq!(calc("1 + 2"), "3");
        assert_eq!(calc("100 + 200"), "300");
        assert_eq!(calc("0.1 + 0.2"), "0.3");
    }

    #[test]
    fn test_basic_subtraction() {
        assert_eq!(calc("10 - 3"), "7");
        assert_eq!(calc("0 - 5"), "-5");
        assert_eq!(calc("3.14 - 1.14"), "2");
    }

    #[test]
    fn test_basic_multiplication() {
        assert_eq!(calc("3 * 4"), "12");
        assert_eq!(calc("2.5 * 4"), "10");
        assert_eq!(calc("100 * 0.01"), "1");
    }

    #[test]
    fn test_basic_division() {
        assert_eq!(calc("10 / 2"), "5");
        assert_eq!(calc("100 / 4"), "25");
    }

    #[test]
    fn test_float_division() {
        assert_eq!(calc("(123+456)*7/8"), "506.625");
        assert_eq!(calc("100/3"), "33.3333333333");
        assert_eq!(calc("10 / 2"), "5");
    }

    #[test]
    fn test_division_by_zero() {
        let err = calc_err("1 / 0");
        // evalexpr 除零返回 DivisionByZero 错误
        assert!(err.to_lowercase().contains("divi") || err.to_lowercase().contains("zero"));
    }

    #[test]
    fn test_operator_precedence() {
        assert_eq!(calc("2 + 3 * 4"), "14");
        assert_eq!(calc("2 * 3 + 4"), "10");
        assert_eq!(calc("10 - 2 * 3"), "4");
        assert_eq!(calc("10 / 2 + 3"), "8");
    }

    #[test]
    fn test_parentheses() {
        assert_eq!(calc("(1 + 2) * 3"), "9");
        assert_eq!(calc("(10 - 2) * (3 + 1)"), "32");
        assert_eq!(calc("((2 + 3) * 4) / 2"), "10");
    }

    #[test]
    fn test_power() {
        assert_eq!(calc("2^3"), "8");
        assert_eq!(calc("2^10"), "1024");
        assert_eq!(calc("3^2"), "9");
    }

    #[test]
    fn test_modulo() {
        assert_eq!(calc("10 % 3"), "1");
        assert_eq!(calc("100 % 7"), "2");
    }

    #[test]
    fn test_complex_expression() {
        assert_eq!(calc("(100 + 200) * 3 / 4"), "225");
        assert_eq!(calc("3.14 * 2 * 2"), "12.56");
        assert_eq!(calc("(1 + 2) ^ 3"), "27");
    }

    #[test]
    fn test_whitespace_handling() {
        assert_eq!(calc("  1  +  2  "), "3");
        assert_eq!(calc("1+2"), "3");
        assert_eq!(calc("(1+2)*(3+4)"), "21");
    }

    #[test]
    fn test_error_cases() {
        // evalexpr 空表达式返回 Empty 值，不是错误
        assert!(!calc_err("1 + + 2").is_empty());
        assert!(!calc_err("abc").is_empty());
    }
}
