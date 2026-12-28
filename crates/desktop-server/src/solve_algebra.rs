//! Exact polynomial identities in a deliberately small, non-executable grammar.
//! Each monomial is a sorted list of variable names. Coefficients share a
//! denominator. Refuse on overflow or complexity, including during expansion.
use std::collections::{BTreeMap, BTreeSet};

type Terms = BTreeMap<Vec<u8>, i128>;
type Checked<T> = Result<T, &'static str>;
const LARGE: &str = "This expansion is too large for the exact checker.";
const SYNTAX: &str =
    "Use integers, single letters, + - * / ^ and parentheses. Write multiplication explicitly.";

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
        if value != 0 {
            terms.insert(key, value);
        }
        Self { terms, den: 1 }
    }

    fn put(&mut self, k: Vec<u8>, value: i128) -> Checked<()> {
        let v = self
            .terms
            .get(&k)
            .copied()
            .unwrap_or(0)
            .checked_add(value)
            .ok_or(LARGE)?;
        if v == 0 {
            self.terms.remove(&k);
        } else {
            self.terms.insert(k, v);
        }
        if self.terms.len() > 256 {
            return Err(LARGE);
        }
        Ok(())
    }

    fn plus(mut self, other: Self, sign: i128) -> Checked<Self> {
        for v in self.terms.values_mut() {
            *v = product(*v, other.den)?;
        }
        let factor = product(self.den, sign)?;
        for (k, v) in other.terms {
            self.put(k, product(v, factor)?)?;
        }
        self.den = product(self.den, other.den)?;
        Ok(self)
    }

    fn divide(mut self, by: Self) -> Checked<Self> {
        if by.terms.is_empty() {
            return Err(ZERO);
        }
        if by.terms.keys().any(|k| !k.is_empty()) {
            return Err("Only division by nonzero constants is supported. Preserve domain restrictions separately.");
        }
        let divisor = by.terms[&Vec::new()];
        self.den = product(self.den, divisor)?;
        for v in self.terms.values_mut() {
            *v = product(*v, by.den)?;
        }
        Ok(self)
    }

    fn times(&self, b: &Self, budget: &mut usize) -> Checked<Self> {
        *budget = budget
            .checked_sub(self.terms.len() * b.terms.len())
            .ok_or(LARGE)?;
        let mut out = Self {
            terms: Terms::new(),
            den: product(self.den, b.den)?,
        };
        for (x, v) in &self.terms {
            for (y, w) in &b.terms {
                if x.len() + y.len() > 48 {
                    return Err(LARGE);
                }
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
                samples[if i < 7 {
                    i
                } else {
                    (i + (1 + i / 7) * j + j / 7) % 7
                }]
            };
            let delta = self.terms.iter().try_fold(0i128, |sum, (key, v)| {
                let t = key.iter().try_fold(*v, |t, &x| t.checked_mul(at(x)))?;
                sum.checked_add(t)
            });
            if delta.is_some_and(|d| d != 0) {
                let values = variables
                    .iter()
                    .map(|&v| format!("{}={}", v as char, at(v)))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Some(values);
            }
        }
        None
    }
}

// Compare the parsed expressions before polynomial expansion or point
// substitution. A postfix trace keeps grouping, ignores redundant parentheses
// and unary plus, and distinguishes different variables at equal test values.
#[derive(PartialEq)]
enum Token {
    Number(i128),
    Variable(u8),
    Operation(u8),
    Negate,
}

struct Parser<'a> {
    rest: &'a [u8],
    work: usize,
    variables: BTreeSet<u8>,
    point: Option<BTreeMap<u8, i128>>,
    trace: Vec<Token>,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        while self.rest.first().is_some_and(u8::is_ascii_whitespace) {
            self.rest = &self.rest[1..];
        }
        self.rest.first().copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() != Some(c) {
            return false;
        }
        self.rest = &self.rest[1..];
        true
    }

    fn number(&mut self) -> Checked<i128> {
        self.peek();
        let size = self.rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if size == 0 {
            return Err(SYNTAX);
        }
        if size > 18 {
            return Err(LARGE);
        }
        let n = self.rest[..size]
            .iter()
            .fold(0i128, |n, &c| n * 10 + i128::from(c - b'0'));
        self.rest = &self.rest[size..];
        Ok(n)
    }

    fn expr(&mut self, depth: u8) -> Checked<Poly> {
        let mut p = self.term(depth)?;
        loop {
            if self.eat(b'+') {
                p = p.plus(self.term(depth)?, 1)?;
                self.trace.push(Token::Operation(b'+'));
            } else if self.eat(b'-') {
                p = p.plus(self.term(depth)?, -1)?;
                self.trace.push(Token::Operation(b'-'));
            } else {
                return Ok(p);
            }
        }
    }

    fn term(&mut self, depth: u8) -> Checked<Poly> {
        let mut p = self.factor(depth)?;
        loop {
            if self.eat(b'*') {
                let other = self.factor(depth)?;
                p = p.times(&other, &mut self.work)?;
                self.trace.push(Token::Operation(b'*'));
            } else if self.eat(b'/') {
                p = p.divide(self.factor(depth)?)?;
                self.trace.push(Token::Operation(b'/'));
            } else {
                return Ok(p);
            }
        }
    }

    fn factor(&mut self, depth: u8) -> Checked<Poly> {
        if depth > 16 {
            return Err(LARGE);
        }
        let neg = self.eat(b'-');
        if !neg {
            self.eat(b'+');
        }
        let mut p = match self.peek().ok_or(SYNTAX)? {
            b'(' => {
                self.rest = &self.rest[1..];
                let p = self.expr(depth + 1)?;
                if !self.eat(b')') {
                    return Err("Missing closing parenthesis.");
                }
                p
            }
            c if c.is_ascii_alphabetic() => {
                self.rest = &self.rest[1..];
                self.variables.insert(c);
                self.trace.push(Token::Variable(c));
                match &self.point {
                    Some(values) => Poly::atom(
                        vec![],
                        *values.get(&c).ok_or("Give a value for every variable.")?,
                    ),
                    None => Poly::atom(vec![c], 1),
                }
            }
            b'0'..=b'9' => {
                let n = self.number()?;
                self.trace.push(Token::Number(n));
                Poly::atom(vec![], n)
            }
            _ => return Err(SYNTAX),
        };
        if self.eat(b'^') {
            let k = self.number()?;
            if !(1..=16).contains(&k) {
                return Err("Use powers from 1 through 16.");
            }
            if k != 1 {
                self.trace.push(Token::Number(k));
                self.trace.push(Token::Operation(b'^'));
            }
            let base = p.clone();
            for _ in 1..k {
                p = p.times(&base, &mut self.work)?;
            }
        }
        if neg {
            self.trace.push(Token::Negate);
            for v in p.terms.values_mut() {
                *v = v.checked_neg().ok_or(LARGE)?;
            }
        }
        Ok(p)
    }
}

const ZERO: &str = "Division by zero is undefined.";

fn assignments(values: &str) -> Checked<BTreeMap<u8, i128>> {
    let mut out = BTreeMap::new();
    const HELP: &str = "Use one integer per letter, for example x=0, y=-1.";
    if values.len() > 256 {
        return Err(HELP);
    }
    for pair in values.split(',') {
        let (key, value) = pair.split_once('=').ok_or(HELP)?;
        let [key] = key.trim().as_bytes() else {
            return Err(HELP);
        };
        let number = value.trim().parse::<i64>().map_err(|_| HELP)?;
        if !key.is_ascii_alphabetic() || out.insert(*key, i128::from(number)).is_some() {
            return Err(HELP);
        }
    }
    Ok(out)
}

pub(super) fn evaluate(input: &str, values: &str) -> Checked<(&'static str, String)> {
    let input = input.replace('≤', "<=").replace('≥', ">=");
    if !input.is_ascii() || input.len() > 512 {
        return Err(SYNTAX);
    }
    let point = if values.is_empty() {
        None
    } else {
        Some(assignments(values)?)
    };
    let mut parser = Parser {
        rest: input.as_bytes(),
        work: 24000,
        variables: BTreeSet::new(),
        point,
        trace: Vec::new(),
    };
    let mut read = || -> Checked<(Poly, &'static str)> {
        let left = parser.expr(0)?;
        parser.peek();
        let left_trace = std::mem::take(&mut parser.trace);
        let op = ["<=", ">=", "<", ">", "="]
            .into_iter()
            .find(|op| parser.rest.starts_with(op.as_bytes()))
            .ok_or("Enter a single comparison with =, <, <=, > or >=.")?;
        if parser.point.is_none() && op != "=" {
            return Err("Supply test values to check an inequality at one point.");
        }
        parser.rest = &parser.rest[op.len()..];
        let right = parser.expr(0)?;
        if parser.peek().is_some() {
            return Err(SYNTAX);
        }
        if left_trace == parser.trace {
            return Err("Both sides are the same. Compare independently derived expressions.");
        }
        let delta = left.plus(right, -1)?;
        Ok((delta, op))
    };
    let (delta, op) = match read() {
        Err(ZERO) if !values.is_empty() => {
            return Ok((
                "undefined",
                format!("Undefined at {values}. Check the denominator and domain."),
            ))
        }
        result => result?,
    };
    if let Some(point) = parser.point {
        if point.len() != parser.variables.len() {
            return Err("Remove values for unused variables.");
        }
        let n = delta.terms.get(&Vec::new()).copied().unwrap_or_default();
        let sign = n.signum() * delta.den.signum();
        let holds = match op {
            "<" => sign < 0,
            "<=" => sign <= 0,
            ">" => sign > 0,
            ">=" => sign >= 0,
            _ => sign == 0,
        };
        let diff = format!("Left minus right = {n}/({}).", delta.den);
        return Ok(if holds {
            (
                "sample",
                format!("Holds at {values} only as a point check. {diff} No general proof."),
            )
        } else {
            ("counterexample", format!("Fails at {values}. {diff} Counterexample if this point satisfies the assumptions."))
        });
    }
    if delta.terms.is_empty() {
        return Ok((
            "identity",
            "Identity holds. Every coefficient of the difference is zero.".into(),
        ));
    }
    let mut note = "Not an identity. The expanded polynomials differ.".to_string();
    if let Some(point) = delta.witness(&parser.variables).filter(|s| !s.is_empty()) {
        note.push_str(&format!(" They disagree at {point}."));
    }
    Ok(("different", note))
}

#[cfg(test)]
fn check(input: &str) -> Checked<String> {
    evaluate(input, "").map(|(_, note)| note)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_rational_coefficients_and_precedence() {
        for s in [
            "(x+y)^2=x^2+2*x*y+y^2",
            "a/2+b/3=(3*a+2*b)/6",
            "-x^2+(-x)^2=0",
            "y/(-2)=-y/2",
            "x/(1/3)=3*x",
            "2^16=65536",
        ] {
            assert!(check(s).unwrap().starts_with("Identity holds"), "{s}");
        }
        assert!(check("(x+y)^2=x^2+y^2").unwrap().contains("disagree at"));
        assert!(check("x*(x-1)*(x+1)*(x-2)*(x+2)*(x-3)*(x-5)=0")
            .unwrap()
            .starts_with("Not an identity"));
    }

    #[test]
    fn rejects_incomplete_unsafe_or_unbounded_input() {
        for s in [
            "",
            "f(x)=x",
            "x^0=1",
            "x=y=z",
            "x/x=1",
            "1/0=9",
            "2x=x",
            "x^2^3=x",
            "1=1;",
            "x=1.0",
            "x==x",
            "x^-1=2",
            "999999999999999999^16=1",
            "(a+b+c+d+e+f)^16=0",
        ] {
            assert!(check(s).is_err(), "{s}");
        }
    }

    #[test]
    fn distinguishes_saturation_counterexamples_and_samples() {
        let statement = "2*n^2/((n+1)*(n+2))*w+(3*n+2)/((n+1)*(n+2))*d < 2*w+3/(n+2)*d";
        let point = "n=3, w=0, d=0";
        assert_eq!(evaluate(statement, point).unwrap().0, "counterexample");
        assert_eq!(
            evaluate(&statement.replace('<', "≤"), point).unwrap().0,
            "sample"
        );
        assert_eq!(evaluate("1/x<0", "x=-2").unwrap().0, "sample");
        assert_eq!(evaluate("1/x<0", "x=0").unwrap().0, "undefined");
        assert_eq!(evaluate("-x^2>=0", "x=-1").unwrap().0, "counterexample");
        assert_eq!(evaluate("x<=y", "x=2,y=2").unwrap().0, "sample");
        assert_eq!(evaluate("x-(y-z)=x-y-z", "").unwrap().0, "different");
        for (expr, point) in [
            ("((x))=x", ""),
            ("x+(y)=+x+y", ""),
            ("(x+2)^1=x+02", "x=0"),
            ("x=y", "x=3"),
            ("x>0", ""),
            ("x<1", "x=0,x=1"),
            ("x<1", "x=0,z=3"),
        ] {
            assert!(evaluate(expr, point).is_err());
        }
    }
}
