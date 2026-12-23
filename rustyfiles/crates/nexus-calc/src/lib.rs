//! Shared, offline Fend preview for explicit calculations and unmistakable
//! advanced calculator queries. No network handler, variables persisted across
//! requests, background thread, or shell execution.
use std::time::{Duration, Instant};

const MAX_INPUT_BYTES: usize = 160;
const MAX_OUTPUT_BYTES: usize = 256;
const BUDGET: Duration = Duration::from_millis(12);

struct Deadline(Instant);
impl fend_core::Interrupt for Deadline {
    fn should_interrupt(&self) -> bool {
        Instant::now() >= self.0
    }
}

fn safe_input(s: &str) -> bool {
    if s.is_empty() || s.len() > MAX_INPUT_BYTES || s.chars().any(|c| c.is_control() || matches!(c, ';' | '=' | '\\' | '{' | '}')) {
        return false;
    }
    // Limit nesting and expression complexity even before entering Fend.
    let mut depth = 0u8;
    let mut operators = 0u8;
    for c in s.chars() {
        match c {
            '(' => { depth += 1; if depth > 16 { return false; } }
            ')' => { if depth == 0 { return false; } depth -= 1; }
            '^' | '!' => { operators += 1; if operators > 3 { return false; } }
            _ => {}
        }
    }
    depth == 0
}

fn advanced(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    let has_digit = s.bytes().any(|b| b.is_ascii_digit());
    let conversion = has_digit && lower.split_once(" to ").is_some_and(|(a,b)| !a.trim().is_empty() && !b.trim().is_empty());
    let function = ["sqrt", "cbrt", "sin", "cos", "tan", "asin", "acos", "atan", "ln", "log", "exp", "abs", "floor", "ceil"]
        .iter().any(|name| lower.strip_prefix(*name).is_some_and(|tail| tail.trim_start().starts_with('(')));
    let power = has_digit && s.contains('^') && s.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || ".+-*/^()%".contains(c));
    conversion || function || power
}

fn normalize(s: &str) -> String {
    let s = s.replace('−', "-").replace('×', "*").replace('÷', "/");
    if let Some((a,b)) = s.split_once("% of ") {
        if a.trim().parse::<f64>().is_ok() && b.trim().parse::<f64>().is_ok() {
            return format!("({a}/100)*({b})");
        }
    }
    s
}

fn compute(s: &str) -> Option<String> {
    if !safe_input(s) { return None; }
    let expr = normalize(s);
    if !safe_input(&expr) { return None; }
    let deadline = Deadline(Instant::now() + BUDGET);
    let mut context = fend_core::Context::new();
    context.disable_rng();
    let result = fend_core::evaluate_preview_with_interrupt(&expr, &context, &deadline);
    let out = result.get_main_result().trim();
    if result.output_is_empty() || out.is_empty() || out.len() > MAX_OUTPUT_BYTES || out.chars().any(char::is_control) || fend_core::Interrupt::should_interrupt(&deadline) {
        return None;
    }
    Some(out.to_owned())
}

/// Search must remain search: plain words, dates, filenames and bare numbers
/// are not silently interpreted as Fend expressions. "=" explicitly opts in.
pub fn preview(query: &str) -> Option<String> {
    let q = query.trim();
    if let Some(expr) = q.strip_prefix('=') {
        return compute(expr.trim());
    }
    if advanced(q) { compute(q) } else { None }
}

/// Preserve unit case (MB is not mb). Ordinary "what is" questions continue
/// through the existing Assistant router; only explicit advanced math is caught.
pub fn assistant_preview(text: &str) -> Option<String> {
    let s = text.trim().trim_end_matches(['?', '!']).trim();
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("calculate ") {
        return compute(s.get("calculate ".len()..)?.trim());
    }
    for prefix in ["what is ", "what's "] {
        if lower.starts_with(prefix) {
            let expr = s.get(prefix.len()..)?.trim();
            return preview(expr);
        }
    }
    preview(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_keeps_non_math_queries() {
        for q in ["notes", "42", "2026-12-23", "12/12/2024", "7-zip", "report.pdf", "Open Cloudtap", "2026 photos", "a.txt"] {
            assert_eq!(preview(q), None, "{q}");
        }
    }
    #[test]
    fn explicit_calculations_and_conversions() {
        assert_eq!(preview("=2+3").as_deref(), Some("5"));
        assert_eq!(preview("sqrt(144)").as_deref(), Some("12"));
        assert_eq!(preview("1 ft to cm").as_deref(), Some("30.48 cm"));
        assert_eq!(assistant_preview("Calculate 2+3").as_deref(), Some("5"));
        assert_eq!(assistant_preview("What's 1 ft to cm?").as_deref(), Some("30.48 cm"));
    }
    #[test]
    fn refuses_empty_invalid_or_expensive_inputs() {
        for q in ["=", "=1/0", "=x=4", "=1;2", "=1\n2", "=(((((((((((((((((1)))))))))))))))))"] {
            assert_eq!(preview(q), None, "{q}");
        }
        assert_eq!(preview(&format!("={}", "9".repeat(200))), None);
        assert_eq!(assistant_preview("What is Nexus?"), None);
    }
}
