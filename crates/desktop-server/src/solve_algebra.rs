//! Exact polynomial identities in a deliberately small, non-executable grammar.
//! Each monomial is a sorted list of variable names. Coefficients share a
//! denominator. Refuse on overflow or complexity, including during expansion.
use std::collections::{BTreeMap, BTreeSet};

type Terms = BTreeMap<Vec<u8>, i128>;
type Checked<T> = Result<T, &'static str>;
const LARGE: &str = "This expansion is too large for the exact checker.";
const SYNTAX: &str = "Use integers, single letters, + - * / ^ and parentheses. Write multiplication explicitly.";

#[derive(Clone, Debug)]
struct Poly {
    terms: Terms,
    den: i128,
}

fn product(a: i128, b: i128) -> Checked<i128> {
    a.checked_mul(b).ok_or(LARGE)
}

impl Poly {
    fn atom(key: Vec<u8>, value: i128) -> Self {
        let mut terms = Terms::new();
        if value != 0 { terms.insert(key, value); }
        Self { terms, den: 1 }
    }

    fn put(&mut self, k: Vec<u8>, value: i128) -> Checked<()> {
        let v = self.terms.get(&k).copied().unwrap_or(0).checked_add(value).ok_or(LARGE)?;
        if v == 0 { self.terms.remove(&k); } else { self.terms.insert(k, v); }
        if self.terms.len() > 256 { return Err(LARGE); }
        Ok(())
    }

    fn plus(mut self, other: Self, sign: i128) -> Checked<Self> {
        for v in self.terms.values_mut() { *v = product(*v, other.den)?; }
        let factor = product(self.den, sign)?;
        for (k, v) in other.terms { self.put(k, product(v, factor)?)?; }
        self.den = product(self.den, other.den)?;
        Ok(self)
    }

    fn divide(mut self, by: Self) -> Checked<Self> {
        if by.terms.is_empty() { return Err("Division by zero is undefined."); }
        if by.terms.keys().any(|k| !k.is_empty()) {
            return Err("Only division by nonzero constants is supported. Preserve domain restrictions separately.");
        }
        let divisor = by.terms[&Vec::new()];
        self.den = product(self.den, divisor)?;
        for v in self.terms.values_mut() { *v = product(*v, by.den)?; }
        Ok(self)
    }

    fn times(&self, b: &Self, budget: &mut usize) -> Checked<Self> {
        *budget = budget.checked_sub(self.terms.len() * b.terms.len()).ok_or(LARGE)?;
        let mut out = Self { terms: Terms::new(), den: product(self.den, b.den)? };
        for (x, v) in &self.terms {
            for (y, w) in &b.terms {
                if x.len() + y.len() > 48 { return Err(LARGE); }
                let mut k = x.clone();
                k.extend_from_slice(y);
                k.sort_unstable();
                out.put(k, product(*v, *w)?)?;
            }
        }
        Ok(out)
    }

    fn witness(&self, variables: &BTreeSet<u8>) -> Option<String> {
        let samples = [0i128, 1, -1, 2, -2, 3, 5];
        for i in 0..28usize {
            let at = |v: u8| {
                let j = usize::from(v);
                samples[if i < 7 { i } else { (i + (1 + i / 7) * j + j / 7) % 7 }]
            };
            let delta = self.terms.iter().try_fold(0i128, |sum, (key, v)| {
                let t = key.iter().try_fold(*v, |t, &x| t.checked_mul(at(x)))?;
                sum.checked_add(t)
            });
            if delta.is_some_and(|d| d != 0) {
                let values = variables.iter().map(|&v| format!("{}={}", v as char, at(v)))
                    .collect::<Vec<_>>().join(", ");
                return Some(values);
            }
        }
        None
    }
}

struct Parser<'a> {
    rest: &'a [u8],
    work: usize,
    variables: BTreeSet<u8>,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        while self.rest.first().is_some_and(u8::is_ascii_whitespace) { self.rest = &self.rest[1..]; }
        self.rest.first().copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() != Some(c) { return false; }
        self.rest = &self.rest[1..];
        true
    }

    fn number(&mut self) -> Checked<i128> {
        self.peek();
        let size = self.rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if size == 0 { return Err(SYNTAX); }
        if size > 18 { return Err(LARGE); }
        let n = self.rest[..size].iter().fold(0i128, |n, &c| n * 10 + i128::from(c - b'0'));
        self.rest = &self.rest[size..];
        Ok(n)
    }

    fn expr(&mut self, depth: u8) -> Checked<Poly> {
        let mut p = self.term(depth)?;
        loop {
            if self.eat(b'+') { p = p.plus(self.term(depth)?, 1)?; }
            else if self.eat(b'-') { p = p.plus(self.term(depth)?, -1)?; }
            else { return Ok(p); }
        }
    }

    fn term(&mut self, depth: u8) -> Checked<Poly> {
        let mut p = self.factor(depth)?;
        loop {
            if self.eat(b'*') {
                let other = self.factor(depth)?;
                p = p.times(&other, &mut self.work)?;
            } else if self.eat(b'/') { p = p.divide(self.factor(depth)?)?; }
            else { return Ok(p); }
        }
    }

    fn factor(&mut self, depth: u8) -> Checked<Poly> {
        if depth > 16 { return Err(LARGE); }
        let neg = self.eat(b'-');
        if !neg { self.eat(b'+'); }
        let mut p = match self.peek().ok_or(SYNTAX)? {
            b'(' => {
                self.rest = &self.rest[1..];
                let p = self.expr(depth + 1)?;
                if !self.eat(b')') { return Err("Missing closing parenthesis."); }
                p
            }
            c if c.is_ascii_alphabetic() => {
                self.rest = &self.rest[1..];
                self.variables.insert(c);
                Poly::atom(vec![c], 1)
            }
            b'0'..=b'9' => Poly::atom(vec![], self.number()?),
            _ => return Err(SYNTAX),
        };
        if self.eat(b'^') {
            let k = self.number()?;
            if !(1..=16).contains(&k) { return Err("Use powers from 1 through 16."); }
            let base = p.clone();
            for _ in 1..k { p = p.times(&base, &mut self.work)?; }
        }
        if neg { for v in p.terms.values_mut() { *v = v.checked_neg().ok_or(LARGE)?; } }
        Ok(p)
    }
}

/// A nonzero residual disproves a polynomial identity, even when the small
/// integer samples happen to agree. No implication about the entire proof.
pub(super) fn check(input: &str) -> Checked<String> {
    if !input.is_ascii() || input.len() > 512 { return Err(SYNTAX); }
    let mut parser = Parser { rest: input.as_bytes(), work: 24000, variables: BTreeSet::new() };
    let left = parser.expr(0)?;
    if !parser.eat(b'=') { return Err("Enter a single equality with = and explicit multiplication (*)."); }
    let delta = left.plus(parser.expr(0)?, -1)?;
    if parser.peek().is_some() { return Err(SYNTAX); }
    if delta.terms.is_empty() {
        return Ok("Identity holds. Every coefficient of the difference is zero.".into());
    }
    let mut note = "Not an identity. The expanded polynomials differ.".to_string();
    if let Some(point) = delta.witness(&parser.variables).filter(|s| !s.is_empty()) {
        note.push_str(&format!(" They disagree at {point}."));
    }
    Ok(note)
}

pub(super) const SYMPY_IDENTITY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

const FORBIDDEN_WORDS: &[&str] = &[
    "import", "exec", "eval", "open", "compile", "getattr", "setattr", "delattr", "hasattr",
    "globals", "locals", "vars", "dir", "input", "breakpoint", "system", "popen", "subprocess",
    "os", "sys", "builtins", "lambda", "def", "class", "for", "while", "with", "try", "except",
    "raise", "yield", "return", "from", "pass", "del", "print", "type", "object", "dict", "list",
    "tuple", "set", "str", "repr", "format", "bytes", "memoryview", "range", "map", "filter",
    "execfile", "reload", "help", "exit", "quit",
];

/// Validate an identity candidate strictly before passing it to `sympy_parser.parse_expr`
/// inside an isolated Python worker. Rejects attributes, underscores, quotes, semicolons,
/// brackets, Python keywords/builtins, and anything other than a single `=` equality.
pub(super) fn validate_sympy_identity_input(input: &str) -> Result<(&str, &str), &'static str> {
    let trimmed = input.trim();
    if trimmed.is_empty() || !trimmed.is_ascii() || trimmed.len() > 512 {
        return Err(SYNTAX);
    }
    let bytes = trimmed.as_bytes();
    let mut eq_idx: Option<usize> = None;
    for (i, &b) in bytes.iter().enumerate() {
        let allowed = b.is_ascii_alphanumeric()
            || matches!(b, b'+' | b'-' | b'*' | b'/' | b'^' | b'(' | b')' | b',' | b' ' | b'=');
        let decimal_dot = b == b'.'
            && i > 0
            && i + 1 < bytes.len()
            && bytes[i - 1].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit();
        if !allowed && !decimal_dot {
            return Err("Unsafe or unsupported character in symbolic identity.");
        }
        if b == b'=' {
            if eq_idx.is_some() {
                return Err("Enter a single equality with =.");
            }
            eq_idx = Some(i);
        }
    }
    let Some(pos) = eq_idx else {
        return Err("Enter a single equality with =.");
    };
    let lhs = trimmed[..pos].trim();
    let rhs = trimmed[pos + 1..].trim();
    if lhs.is_empty() || rhs.is_empty() {
        return Err("Enter expressions on both sides of =.");
    }
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let word = &trimmed[start..i];
            if FORBIDDEN_WORDS.iter().any(|bad| bad.eq_ignore_ascii_case(word)) {
                return Err("Unsafe keyword or identifier in symbolic identity.");
            }
        } else {
            i += 1;
        }
    }
    Ok((lhs, rhs))
}

fn build_sympy_identity_script(lhs: &str, rhs: &str) -> Result<String, String> {
    let lhs_json = serde_json::to_string(lhs).map_err(|e| e.to_string())?;
    let rhs_json = serde_json::to_string(rhs).map_err(|e| e.to_string())?;
    Ok(format!(
        r#"import json, re, sympy
from sympy.parsing.sympy_parser import parse_expr, standard_transformations, implicit_multiplication_application, convert_xor
_LOCAL = {{
    "sin": sympy.sin, "cos": sympy.cos, "tan": sympy.tan, "cot": sympy.cot,
    "sec": sympy.sec, "csc": sympy.csc, "asin": sympy.asin, "acos": sympy.acos,
    "atan": sympy.atan, "atan2": sympy.atan2, "sinh": sympy.sinh, "cosh": sympy.cosh,
    "tanh": sympy.tanh, "asinh": sympy.asinh, "acosh": sympy.acosh, "atanh": sympy.atanh,
    "exp": sympy.exp, "log": sympy.log, "ln": sympy.log, "sqrt": sympy.sqrt,
    "cbrt": sympy.cbrt, "Abs": sympy.Abs, "abs": sympy.Abs,
    "factorial": sympy.factorial, "gamma": sympy.gamma, "beta": sympy.beta,
    "binomial": sympy.binomial, "erf": sympy.erf, "erfc": sympy.erfc,
    "pi": sympy.pi, "E": sympy.E, "e": sympy.E, "I": sympy.I, "oo": sympy.oo,
    "diff": sympy.diff, "integrate": sympy.integrate, "limit": sympy.limit,
    "series": sympy.series, "simplify": sympy.simplify, "expand": sympy.expand,
    "factor": sympy.factor, "trigsimp": sympy.trigsimp,
    "Sum": sympy.Sum, "Product": sympy.Product,
    "Integral": sympy.Integral, "Derivative": sympy.Derivative,
    "Rational": sympy.Rational, "Pow": sympy.Pow, "Mul": sympy.Mul, "Add": sympy.Add,
}}
_GLOBAL = {{"__builtins__": {{}}, "Integer": sympy.Integer, "Float": sympy.Float, "Rational": sympy.Rational, "Symbol": sympy.Symbol}}
_TRANS = standard_transformations + (implicit_multiplication_application, convert_xor)
def _safe_parse(src):
    local = dict(_LOCAL)
    for tok in re.findall(r"[A-Za-z][A-Za-z0-9]*", src):
        if tok not in local:
            local[tok] = sympy.Symbol(tok)
    return parse_expr(src, local_dict=local, global_dict=_GLOBAL, transformations=_TRANS)
def _run():
    lhs = _safe_parse({lhs_json})
    rhs = _safe_parse({rhs_json})
    if not isinstance(lhs, sympy.Expr) or not isinstance(rhs, sympy.Expr):
        return {{"ok": False, "error": "Both sides must parse to scalar symbolic expressions."}}
    raw_diff = lhs - rhs
    diff = sympy.simplify(raw_diff)
    if diff == 0:
        return {{"ok": True, "holds": True}}
    for fn in (
        lambda d: sympy.simplify(sympy.expand(d)),
        lambda d: sympy.simplify(sympy.expand_trig(sympy.expand(d))),
        lambda d: sympy.cancel(sympy.trigsimp(d)),
        lambda d: sympy.simplify(raw_diff.doit()),
    ):
        try:
            if fn(diff) == 0:
                return {{"ok": True, "holds": True}}
        except Exception:
            pass
    syms = sorted(diff.free_symbols, key=lambda s: s.name)
    witness = None
    if syms:
        samples = [0, 1, -1, 2, -2, 3, sympy.Rational(1, 2), sympy.Rational(3, 2)]
        for i in range(24):
            pt = {{s: samples[(i + j * (1 + i // 8)) % len(samples)] for j, s in enumerate(syms)}}
            try:
                val = complex(diff.subs(pt).evalf())
                if abs(val) > 1e-7 and val == val and abs(val) < 1e30:
                    witness = ", ".join(f"{{s}}={{pt[s]}}" for s in syms)
                    break
            except Exception:
                continue
    res_s = str(diff)
    if len(res_s) > 160:
        res_s = res_s[:157] + "..."
    return {{"ok": True, "holds": False, "residual": res_s, "witness": witness}}
try:
    print(json.dumps(_run()))
except Exception as exc:
    print(json.dumps({{"ok": False, "error": str(exc)[:200]}}))
"#
    ))
}

pub(super) type SympyEvalFn<'a> =
    &'a mut dyn FnMut(&str, std::time::Duration) -> Result<serde_json::Value, worker::WorkerError>;

/// Exact polynomial identity check first; if outside the pure polynomial grammar and a
/// SymPy evaluation closure is provided, validates strictly in Rust before delegating to the
/// sandboxed `WorkerRole::Solver` worker (15 s cap).
pub(super) fn check_identity_extended(
    input: &str,
    eval_sympy: Option<SympyEvalFn<'_>>,
) -> Result<String, String> {
    if let Ok(msg) = check(input) {
        return Ok(msg);
    }
    let poly_err = check(input).expect_err("failed above");
    let Some(run_fn) = eval_sympy else {
        return Err(poly_err.to_string());
    };
    let (lhs, rhs) = validate_sympy_identity_input(input).map_err(|e| e.to_string())?;
    let script = build_sympy_identity_script(lhs, rhs)?;
    let val = match run_fn(&script, SYMPY_IDENTITY_TIMEOUT) {
        Ok(res) => res,
        Err(worker::WorkerError::Timeout(_)) => {
            return Err("Symbolic check timed out after 15 s.".into());
        }
        Err(_) => return Err(poly_err.to_string()),
    };
    let stdout = val.get("stdout").and_then(serde_json::Value::as_str).unwrap_or("").trim();
    let Some(last_line) = stdout.lines().rev().find(|l| !l.trim().is_empty()) else {
        return Err(poly_err.to_string());
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(last_line) else {
        return Err(poly_err.to_string());
    };
    if parsed.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        let msg = parsed.get("error").and_then(serde_json::Value::as_str).unwrap_or(poly_err);
        return Err(format!("SymPy could not check that identity: {msg}"));
    }
    if parsed.get("holds").and_then(serde_json::Value::as_bool) == Some(true) {
        let caveat = if lhs.contains('/') || rhs.contains('/') {
            "Identity holds (verified symbolically via SymPy; preserve domain restrictions for denominators)."
        } else {
            "Identity holds (verified symbolically via SymPy)."
        };
        return Ok(caveat.into());
    }
    let residual = parsed.get("residual").and_then(serde_json::Value::as_str).unwrap_or("nonzero");
    let mut note = format!("Not an identity (SymPy residual: {residual}).");
    if let Some(witness) = parsed
        .get("witness")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
    {
        note.push_str(&format!(" They disagree at {witness}."));
    }
    Ok(note)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_rational_coefficients_and_precedence() {
        for s in ["(x+y)^2=x^2+2*x*y+y^2", "a/2+b/3=(3*a+2*b)/6",
                  "-x^2+(-x)^2=0", "y/(-2)=-y/2", "x/(1/3)=3*x", "2^16=65536"] {
            assert!(check(s).unwrap().starts_with("Identity holds"), "{s}");
        }
        assert!(check("(x+y)^2=x^2+y^2").unwrap().contains("disagree at"));
        assert!(check("x*(x-1)*(x+1)*(x-2)*(x+2)*(x-3)*(x-5)=0").unwrap().starts_with("Not an identity"));
    }

    #[test]
    fn rejects_incomplete_unsafe_or_unbounded_input() {
        for s in ["", "f(x)=x", "x^0=1", "x=y=z", "x/x=1", "1/0=9", "2x=x", "x^2^3=x", "1=1;",
                  "x=1.0", "x==x", "x^-1=2", "999999999999999999^16=1", "(a+b+c+d+e+f)^16=0"] {
            assert!(check(s).is_err(), "{s}");
        }
    }

    #[test]
    fn sympy_identity_validator_blocks_injection_and_accepts_math() {
        for good in [
            "sin(x)^2 + cos(x)^2 = 1",
            "exp(I*pi) + 1 = 0",
            "0.5*x + 0.5*x = x",
            "log(x*y) = log(x) + log(y)",
            "diff(x^3, x) = 3*x^2",
        ] {
            assert!(validate_sympy_identity_input(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "1=1; import os",
            "x.__class__=1",
            "__import__('os')=1",
            "open('/etc/passwd')=1",
            "exec('1')=1",
            "x=y=z",
            "x==x",
            "x = [1, 2]",
            "x.y = 1",
            "x\n=1",
            "x = 'abc'",
            "eval(1)=1",
        ] {
            assert!(validate_sympy_identity_input(bad).is_err(), "{bad}");
        }
        assert!(check_identity_extended("x/x=1", None).is_err());
        assert!(check_identity_extended("(x+1)^2=x^2+2*x+1", None).unwrap().starts_with("Identity holds"));
    }
}
