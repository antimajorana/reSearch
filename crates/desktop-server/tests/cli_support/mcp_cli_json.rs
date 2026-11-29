// Minimal standalone JSON AST, serializer, and parser for `mcp_cli_bin.rs`
// (zero external crate dependencies so `rustc --edition 2021` compiles fast).
#![allow(dead_code)]

#[derive(Clone, Debug)]
pub enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(src: &str) -> Result<Json, String> {
        let b = src.as_bytes();
        let (val, idx) = parse_val(b, skip_ws(b, 0))?;
        let end = skip_ws(b, idx);
        if end != b.len() {
            return Err(format!("trailing json at byte {end}"));
        }
        Ok(val)
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    pub fn as_obj(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Obj(o) => Some(o.as_slice()),
            _ => None,
        }
    }

    pub fn to_json_string(&self) -> String {
        match self {
            Json::Null => "null".into(),
            Json::Bool(b) => if *b { "true" } else { "false" }.into(),
            Json::Num(n) => n.clone(),
            Json::Str(s) => quote_json(s),
            Json::Arr(a) => {
                let parts: Vec<String> = a.iter().map(Json::to_json_string).collect();
                format!("[{}]", parts.join(","))
            }
            Json::Obj(o) => {
                let parts: Vec<String> = o
                    .iter()
                    .map(|(k, v)| format!("{}:{}", quote_json(k), v.to_json_string()))
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
        }
    }
}

pub fn quote_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\n' | b'\r' | b'\t') {
        i += 1;
    }
    i
}

fn parse_val(b: &[u8], i: usize) -> Result<(Json, usize), String> {
    if i >= b.len() {
        return Err("unexpected eof".into());
    }
    match b[i] {
        b'{' => parse_obj(b, i + 1),
        b'[' => parse_arr(b, i + 1),
        b'"' => {
            let (s, next) = parse_str(b, i + 1)?;
            Ok((Json::Str(s), next))
        }
        b't' if b.get(i..i + 4) == Some(b"true") => Ok((Json::Bool(true), i + 4)),
        b'f' if b.get(i..i + 5) == Some(b"false") => Ok((Json::Bool(false), i + 5)),
        b'n' if b.get(i..i + 4) == Some(b"null") => Ok((Json::Null, i + 4)),
        c if c == b'-' || c.is_ascii_digit() => {
            let mut j = i + 1;
            while j < b.len()
                && (b[j].is_ascii_digit() || matches!(b[j], b'.' | b'e' | b'E' | b'+' | b'-'))
            {
                j += 1;
            }
            let num = std::str::from_utf8(&b[i..j]).map_err(|e| e.to_string())?.to_string();
            Ok((Json::Num(num), j))
        }
        other => Err(format!("unexpected byte `{}` at {i}", other as char)),
    }
}

fn parse_str(b: &[u8], mut i: usize) -> Result<(String, usize), String> {
    let mut out = String::new();
    while i < b.len() {
        if b[i] == b'"' {
            return Ok((out, i + 1));
        }
        if b[i] == b'\\' {
            i += 1;
            if i >= b.len() {
                return Err("dangling escape".into());
            }
            match b[i] {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000c}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let hex = b.get(i + 1..i + 5).ok_or("short \\u escape")?;
                    let code = u16::from_str_radix(
                        std::str::from_utf8(hex).map_err(|e| e.to_string())?,
                        16,
                    )
                    .map_err(|e| e.to_string())?;
                    i += 4;
                    if (0xD800..=0xDBFF).contains(&code) && b.get(i + 1..i + 3) == Some(b"\\u") {
                        let lo_hex = b.get(i + 3..i + 7).ok_or("short surrogate")?;
                        let lo = u16::from_str_radix(
                            std::str::from_utf8(lo_hex).map_err(|e| e.to_string())?,
                            16,
                        )
                        .map_err(|e| e.to_string())?;
                        let cp = 0x10000 + (((code as u32 - 0xD800) << 10) | (lo as u32 - 0xDC00));
                        out.push(char::from_u32(cp).ok_or("bad surrogate pair")?);
                        i += 6;
                    } else {
                        out.push(char::from_u32(code as u32).ok_or("bad unicode escape")?);
                    }
                }
                c => return Err(format!("unknown escape \\{}", c as char)),
            }
            i += 1;
        } else {
            let s = std::str::from_utf8(&b[i..]).map_err(|e| e.to_string())?;
            let ch = s.chars().next().ok_or("empty utf8")?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Err("unterminated json string".into())
}

fn parse_arr(b: &[u8], mut i: usize) -> Result<(Json, usize), String> {
    let mut items = Vec::new();
    i = skip_ws(b, i);
    if b.get(i) == Some(&b']') {
        return Ok((Json::Arr(items), i + 1));
    }
    loop {
        let (v, next) = parse_val(b, skip_ws(b, i))?;
        items.push(v);
        i = skip_ws(b, next);
        match b.get(i) {
            Some(b',') => i += 1,
            Some(b']') => return Ok((Json::Arr(items), i + 1)),
            _ => return Err(format!("expected `,` or `]` at {i}")),
        }
    }
}

fn parse_obj(b: &[u8], mut i: usize) -> Result<(Json, usize), String> {
    let mut pairs = Vec::new();
    i = skip_ws(b, i);
    if b.get(i) == Some(&b'}') {
        return Ok((Json::Obj(pairs), i + 1));
    }
    loop {
        i = skip_ws(b, i);
        if b.get(i) != Some(&b'"') {
            return Err(format!("expected string key at {i}"));
        }
        let (k, after_k) = parse_str(b, i + 1)?;
        i = skip_ws(b, after_k);
        if b.get(i) != Some(&b':') {
            return Err(format!("expected `:` at {i}"));
        }
        let (v, after_v) = parse_val(b, skip_ws(b, i + 1))?;
        pairs.push((k, v));
        i = skip_ws(b, after_v);
        match b.get(i) {
            Some(b',') => i += 1,
            Some(b'}') => return Ok((Json::Obj(pairs), i + 1)),
            _ => return Err(format!("expected `,` or `}}` at {i}")),
        }
    }
}
