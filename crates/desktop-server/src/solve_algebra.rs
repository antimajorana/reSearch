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
}
