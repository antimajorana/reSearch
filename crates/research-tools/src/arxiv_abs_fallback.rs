//! Paper-by-ID metadata fallback when arXiv's Atom search API (`/api/query`) returns HTTP 403 (`M9`).
//!
//! Tries `{arxiv_eprint_base}/abs/{id}` first (parsing standard Google Scholar `<meta name="citation_*">`
//! tags), then falls back to INSPIRE-HEP (`q=arxiv:{base_id}`) if the abstract page is unavailable.

use crate::arxiv::{build_arxiv_bibtex, normalize_arxiv_id, ArxivPaper};
use crate::http_client::{fetch_response_with_gate, MAX_METADATA_BYTES};
use crate::literature::parse_hits;
use crate::net_rate::{NetRateGate, Service};
use crate::tex_scan::base_arxiv_id;
use crate::LiteratureEndpoints;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

/// Attempt to recover single-paper arXiv metadata via `/abs/{target}` (and then INSPIRE)
/// when `/api/query?id_list=...` refuses with HTTP 403.
///
/// Returns `Ok(Some((paper, licence)))`, `Ok(None)` on authoritative 404, or `Err(msg)`.
pub(crate) fn fetch_arxiv_paper_by_id_fallback(
    base_id: &str,
    version: Option<&str>,
    endpoints: &LiteratureEndpoints,
    gate: &NetRateGate,
) -> Result<Option<(ArxivPaper, Option<String>)>, String> {
    let target = match version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => format!("{base_id}{v}"),
        None => base_id.to_string(),
    };
    let abs_url = format!("{}/abs/{target}", endpoints.arxiv_eprint_base.trim_end_matches('/'));
    let abs_err = match fetch_response_with_gate(
        &abs_url,
        endpoints,
        MAX_METADATA_BYTES,
        Some(Service::Arxiv),
        gate,
    ) {
        Ok(resp) if resp.status == 200 => {
            if let Some(parsed) = parse_arxiv_abs_html(&resp.body, base_id, version) {
                return Ok(Some(parsed));
            }
            "arXiv abstract page missing citation metadata".to_string()
        }
        Ok(resp) if resp.status == 404 => return Ok(None),
        Ok(resp) => format!("arXiv abs page HTTP {}", resp.status),
        Err(e) => e,
    };

    // Secondary fallback: INSPIRE-HEP exact arXiv lookup.
    let enc = utf8_percent_encode(&format!("arxiv:{base_id}"), NON_ALPHANUMERIC).to_string();
    let inspire_url = format!(
        "{}/api/literature?q={enc}&size=1",
        endpoints.inspire_api_base.trim_end_matches('/')
    );
    match fetch_response_with_gate(
        &inspire_url,
        endpoints,
        MAX_METADATA_BYTES,
        Some(Service::Inspire),
        gate,
    ) {
        Ok(resp) if resp.status == 200 => {
            if let Ok(mut hits) = parse_hits("inspire", &resp.body) {
                if let Some(hit) = hits.drain(..).next() {
                    let id = target;
                    let norm_base = base_arxiv_id(&id).unwrap_or_else(|| base_id.to_ascii_lowercase());
                    let published = hit.year.map(|y| format!("{y}-01-01")).unwrap_or_default();
                    let bibtex = build_arxiv_bibtex(
                        &id,
                        &hit.title,
                        &hit.authors,
                        &published,
                        hit.doi.as_deref(),
                        None,
                    );
                    let paper = ArxivPaper {
                        id: id.clone(),
                        base_id: norm_base,
                        title: hit.title,
                        authors: hit.authors,
                        abstract_text: String::new(),
                        published: published.clone(),
                        updated: published,
                        doi: hit.doi,
                        primary_category: None,
                        comment: None,
                        journal_ref: None,
                        withdrawn: false,
                        url: format!("https://arxiv.org/abs/{id}"),
                        bibtex,
                        source: None,
                    };
                    return Ok(Some((paper, None)));
                }
            }
            Err(abs_err)
        }
        _ => Err(abs_err),
    }
}

/// Parse arXiv `/abs/<id>` HTML `<meta name="citation_*" content="...">` tags into an [`ArxivPaper`].
pub(crate) fn parse_arxiv_abs_html(
    bytes: &[u8],
    requested_base_id: &str,
    requested_version: Option<&str>,
) -> Option<(ArxivPaper, Option<String>)> {
    let html = std::str::from_utf8(bytes).ok()?;
    let mut title = String::new();
    let mut authors: Vec<String> = Vec::new();
    let mut abstract_text = String::new();
    let mut published = String::new();
    let mut updated = String::new();
    let mut doi: Option<String> = None;
    let mut cited_id: Option<String> = None;

    for tag in iter_meta_tags(html) {
        let Some(name) = extract_attr(tag, "name") else {
            continue;
        };
        let Some(raw_val) = extract_attr(tag, "content") else {
            continue;
        };
        let val = collapse_ws(&decode_html_entities(&raw_val));
        if val.is_empty() {
            continue;
        }
        match name.to_ascii_lowercase().as_str() {
            "citation_title" if title.is_empty() => title = val,
            "citation_author" => authors.push(val),
            "citation_abstract" if abstract_text.is_empty() => abstract_text = val,
            "citation_date" if published.is_empty() => published = val.replace('/', "-"),
            "citation_online_date" if updated.is_empty() => updated = val.replace('/', "-"),
            "citation_doi" if doi.is_none() => doi = Some(val),
            "citation_arxiv_id" if cited_id.is_none() => cited_id = Some(val),
            _ => {}
        }
    }

    if title.is_empty() {
        return None;
    }
    if updated.is_empty() {
        updated = published.clone();
    }
    let raw_id = cited_id.as_deref().unwrap_or(requested_base_id);
    let mut id = normalize_arxiv_id(raw_id).unwrap_or_else(|| requested_base_id.to_string());
    let base_id = base_arxiv_id(&id).unwrap_or_else(|| requested_base_id.to_ascii_lowercase());
    let latest_v = requested_version
        .map(str::to_string)
        .or_else(|| detect_latest_version_tag(html));
    if let Some(ref v) = latest_v {
        if !id.ends_with(v.as_str()) {
            id = format!("{base_id}{v}");
        }
    }
    let licence = extract_license_href(html);
    let low_abs = abstract_text.to_ascii_lowercase();
    let withdrawn = low_abs.contains("withdrawn") || low_abs.contains("retracted");
    let url = format!("https://arxiv.org/abs/{id}");
    let bibtex = build_arxiv_bibtex(&id, &title, &authors, &published, doi.as_deref(), None);

    Some((
        ArxivPaper {
            id,
            base_id,
            title,
            authors,
            abstract_text,
            published,
            updated,
            doi,
            primary_category: None,
            comment: None,
            journal_ref: None,
            withdrawn,
            url,
            bibtex,
            source: None,
        },
        licence,
    ))
}

fn iter_meta_tags(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = html.as_bytes();
    let mut i = 0;
    while i + 5 < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1..i + 5].eq_ignore_ascii_case(b"meta")
            && matches!(bytes[i + 5], b' ' | b'\t' | b'\n' | b'\r')
        {
            if let Some(end) = find_tag_end(html, i + 5) {
                out.push(&html[i..=end]);
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn find_tag_end(html: &str, mut i: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn extract_attr(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let needle = attr_name.as_bytes();
    let mut i = 0;
    while i + needle.len() + 2 <= bytes.len() {
        let boundary = i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b'\n' | b'\r');
        if boundary && &bytes[i..i + needle.len()] == needle {
            let mut j = i + needle.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                    let q = bytes[j];
                    let start = j + 1;
                    if let Some(rel_end) = tag.as_bytes()[start..].iter().position(|&b| b == q) {
                        return Some(tag[start..start + rel_end].to_string());
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn decode_html_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos + 1..];
        if let Some(semi) = rest.find(';') {
            let ent = &rest[..semi];
            let decoded = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                }
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &rest[semi + 1..];
                continue;
            }
        }
        out.push('&');
    }
    out.push_str(rest);
    out
}

fn detect_latest_version_tag(html: &str) -> Option<String> {
    let mut max_v: u32 = 0;
    let bytes = html.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'v' {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 2 && j < bytes.len() && bytes[j] == b']' {
                if let Ok(n) = html[i + 2..j].parse::<u32>() {
                    if n <= 200 {
                        max_v = max_v.max(n);
                    }
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    (max_v >= 1).then(|| format!("v{max_v}"))
}

fn extract_license_href(html: &str) -> Option<String> {
    for prefix in ["https://arxiv.org/licenses/", "http://arxiv.org/licenses/", "https://creativecommons.org/licenses/", "http://creativecommons.org/licenses/"] {
        if let Some(pos) = html.find(prefix) {
            let tail = &html[pos..];
            let end = tail
                .find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | ' ' | '\t' | '\n' | '\r'))
                .unwrap_or(tail.len());
            let href = tail[..end].trim();
            if !href.is_empty() {
                return Some(href.to_string());
            }
        }
    }
    None
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_arxiv_citation_meta_tags_and_entities() {
        let html = r#"<!doctype html><html><head>
<meta name="citation_title" content="Fault-tolerant quantum computation &amp; anyons" />
<meta name="citation_author" content="Kitaev, A. Yu." />
<meta name="citation_doi" content="10.1016/S0003-4916(02)00018-0" />
<meta name="citation_date" content="1997/07/09" />
<meta name="citation_online_date" content="2002/05/14" />
<meta name="citation_arxiv_id" content="quant-ph/9707021" />
<meta name="citation_abstract" content=" A two-dimensional &quot;toric&quot; quantum system." />
</head><body>[v1] Wed, 9 Jul 1997 [v2] Tue, 14 May 2002 <a href="http://arxiv.org/licenses/nonexclusive-distrib/1.0/">license</a></body></html>"#;
        let (paper, licence) = parse_arxiv_abs_html(html.as_bytes(), "quant-ph/9707021", None).unwrap();
        assert_eq!(paper.id, "quant-ph/9707021v2");
        assert_eq!(paper.base_id, "quant-ph/9707021");
        assert_eq!(paper.title, "Fault-tolerant quantum computation & anyons");
        assert_eq!(paper.authors, vec!["Kitaev, A. Yu."]);
        assert_eq!(paper.abstract_text, "A two-dimensional \"toric\" quantum system.");
        assert_eq!(paper.published, "1997-07-09");
        assert_eq!(paper.updated, "2002-05-14");
        assert_eq!(paper.doi.as_deref(), Some("10.1016/S0003-4916(02)00018-0"));
        assert_eq!(licence.as_deref(), Some("http://arxiv.org/licenses/nonexclusive-distrib/1.0/"));
    }
}
