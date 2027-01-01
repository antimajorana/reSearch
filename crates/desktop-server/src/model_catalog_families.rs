//! Algorithmic model family grouping and version ranking for `GET /api/models`.

use crate::model_catalog_rules::{
    clean_label, effort_entry, split_effort_suffix, wire_efforts, EFFORT_SLOTS,
};
pub use crate::model_catalog_rules::{bundled_fallback_models, short_provider_label};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

fn is_param_size(tok: &str) -> bool {
    let Some(prefix) = tok.strip_suffix('b') else {
        return false;
    };
    if prefix.is_empty() {
        return false;
    }
    let mut dots = 0usize;
    let mut digits = 0usize;
    for b in prefix.bytes() {
        if b.is_ascii_digit() {
            digits += 1;
        } else if b == b'.' && dots == 0 && digits > 0 {
            dots += 1;
        } else {
            return false;
        }
    }
    digits > 0 && !prefix.ends_with('.')
}

fn parse_small_u32(tok: &str) -> Option<u32> {
    if tok.is_empty() || tok.len() > 2 || !tok.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    tok.parse::<u32>().ok().filter(|&n| n <= 99)
}

fn parse_dotted_version(tok: &str) -> Option<(u32, u32, u32, String)> {
    if !tok.contains('.') {
        return None;
    }
    let parts: Vec<&str> = tok.split('.').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let major = parse_small_u32(parts[0])?;
    let minor = parse_small_u32(parts[1])?;
    let patch = if parts.len() == 3 {
        parse_small_u32(parts[2])?
    } else {
        0
    };
    Some((major, minor, patch, tok.to_string()))
}

fn split_alpha_dotted(tok: &str) -> Option<(String, u32, u32, u32, String)> {
    let idx = tok.bytes().position(|b| b.is_ascii_digit())?;
    if idx == 0 {
        return None;
    }
    let prefix = &tok[..idx];
    if !prefix.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let (maj, min, pat, vs) = parse_dotted_version(&tok[idx..])?;
    Some((prefix.to_string(), maj, min, pat, vs))
}

fn parse_date_8(tok: &str) -> Option<u32> {
    if tok.len() == 8 && tok.starts_with("202") && tok.bytes().all(|b| b.is_ascii_digit()) {
        tok.parse::<u32>().ok()
    } else {
        None
    }
}

fn parse_ymd_triplet(y: &str, m: &str, d: &str) -> Option<u32> {
    if y.len() != 4 || m.len() != 2 || d.len() != 2 || !y.starts_with("20") {
        return None;
    }
    if !(y.bytes().all(|b| b.is_ascii_digit())
        && m.bytes().all(|b| b.is_ascii_digit())
        && d.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let yy = y.parse::<u32>().ok()?;
    let mm = m.parse::<u32>().ok()?;
    let dd = d.parse::<u32>().ok()?;
    if (1..=12).contains(&mm) && (1..=31).contains(&dd) {
        Some(yy * 10_000 + mm * 100 + dd)
    } else {
        None
    }
}

fn parse_mmdd_pair(m: &str, d: &str) -> Option<u32> {
    if m.len() != 2 || d.len() != 2
        || !(m.bytes().all(|b| b.is_ascii_digit()) && d.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let mm = m.parse::<u32>().ok()?;
    let dd = d.parse::<u32>().ok()?;
    ((1..=12).contains(&mm) && (1..=31).contains(&dd)).then_some(mm * 100 + dd)
}

#[derive(Debug, Clone)]
struct ParsedFamily {
    family: String,
    version: Option<String>,
    has_version: bool,
    major: u32,
    minor: u32,
    patch: u32,
    snapshot_date: u32,
    is_latest_alias: bool,
    is_prerelease: bool,
}

fn strip_date_and_preview_tokens<'a>(raw_tokens: &[&'a str]) -> (Vec<&'a str>, u32, bool, bool) {
    let mut snapshot_date = 0u32;
    let mut is_latest_alias = false;
    let mut is_prerelease = false;
    let mut tokens: Vec<&'a str> = Vec::with_capacity(raw_tokens.len());
    let mut i = 0;
    while i < raw_tokens.len() {
        if i + 2 < raw_tokens.len() {
            if let Some(dt) = parse_ymd_triplet(raw_tokens[i], raw_tokens[i + 1], raw_tokens[i + 2])
            {
                snapshot_date = snapshot_date.max(dt);
                i += 3;
                continue;
            }
        }
        let tok = raw_tokens[i];
        if let Some(dt) = parse_date_8(tok) {
            snapshot_date = snapshot_date.max(dt);
        } else if tok == "latest" {
            is_latest_alias = true;
        } else if i > 0 && matches!(tok, "preview" | "exp" | "beta" | "alpha") {
            is_prerelease = true;
            if i + 2 < raw_tokens.len() {
                if let Some(mmdd) = parse_mmdd_pair(raw_tokens[i + 1], raw_tokens[i + 2]) {
                    snapshot_date = snapshot_date.max(mmdd);
                    i += 3;
                    continue;
                }
            }
            if i + 1 < raw_tokens.len() && raw_tokens[i + 1].len() == 4 {
                if let Some(mmdd) = parse_mmdd_pair(&raw_tokens[i + 1][..2], &raw_tokens[i + 1][2..]) {
                    snapshot_date = snapshot_date.max(mmdd);
                    i += 2;
                    continue;
                }
            }
            if i + 1 < raw_tokens.len() {
                tokens.push(tok);
            }
        } else if i >= 2
            && i + 1 == raw_tokens.len()
            && tok.len() == 3
            && tok.bytes().all(|b| b.is_ascii_digit())
        {
            snapshot_date = snapshot_date.max(tok.parse::<u32>().unwrap_or(0));
        } else {
            tokens.push(tok);
        }
        i += 1;
    }
    (tokens, snapshot_date, is_latest_alias, is_prerelease)
}

fn parse_family_and_version(provider_id: &str, base_id: &str, raw_label: &str) -> ParsedFamily {
    let lowered = base_id.trim().to_ascii_lowercase();
    let raw = lowered.strip_prefix("models/").unwrap_or(&lowered);
    let raw_tokens: Vec<&str> = raw
        .split(['-', '_', '/', ':'])
        .filter(|t| !t.is_empty())
        .collect();

    let (tokens, snapshot_date, tok_latest_alias, is_prerelease) =
        strip_date_and_preview_tokens(&raw_tokens);
    let is_latest_alias = tok_latest_alias || raw_label.to_ascii_lowercase().contains("(latest)");

    let mut version: Option<String> = None;
    let mut major = 0u32;
    let mut minor = 0u32;
    let mut patch = 0u32;
    let mut fam_tokens: Vec<String> = Vec::with_capacity(tokens.len());

    let mut j = 0;
    while j < tokens.len() {
        let tok = tokens[j];
        if version.is_some() || is_param_size(tok) {
            fam_tokens.push(tok.to_string());
            j += 1;
            continue;
        }
        if let Some((maj, min, pat, vs)) = parse_dotted_version(tok) {
            major = maj;
            minor = min;
            patch = pat;
            version = Some(vs);
            j += 1;
            continue;
        }
        if let Some((pfx, maj, min, pat, vs)) = split_alpha_dotted(tok) {
            fam_tokens.push(pfx);
            major = maj;
            minor = min;
            patch = pat;
            version = Some(vs);
            j += 1;
            continue;
        }
        if tok.len() >= 2
            && tok.starts_with('o')
            && tok[1..].bytes().all(|b| b.is_ascii_digit())
        {
            if let Some(maj) = parse_small_u32(&tok[1..]) {
                fam_tokens.push("o".to_string());
                major = maj;
                version = Some(maj.to_string());
                j += 1;
                continue;
            }
        }
        if let Some(maj) = parse_small_u32(tok) {
            if j + 1 < tokens.len() {
                if let Some(min) = parse_small_u32(tokens[j + 1]) {
                    if j + 2 < tokens.len() {
                        if let Some(pat) = parse_small_u32(tokens[j + 2]) {
                            major = maj;
                            minor = min;
                            patch = pat;
                            version = Some(format!("{maj}.{min}.{pat}"));
                            j += 3;
                            continue;
                        }
                    }
                    major = maj;
                    minor = min;
                    version = Some(format!("{maj}.{min}"));
                    j += 2;
                    continue;
                }
            }
            major = maj;
            version = Some(maj.to_string());
            j += 1;
            continue;
        }
        fam_tokens.push(tok.to_string());
        j += 1;
    }

    if version.is_none() {
        let label_low = raw_label.to_ascii_lowercase();
        let raw_ltoks: Vec<&str> = label_low
            .split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '(' | ')' | '/' | ':'))
            .filter(|t| !t.is_empty())
            .collect();
        let (ltoks, _, _, _) = strip_date_and_preview_tokens(&raw_ltoks);
        for &lt in &ltoks {
            if is_param_size(lt) {
                continue;
            }
            if let Some((maj, min, pat, vs)) = parse_dotted_version(lt) {
                major = maj;
                minor = min;
                patch = pat;
                version = Some(vs);
                break;
            }
        }
        if version.is_none() {
            for &lt in &ltoks {
                if is_param_size(lt) {
                    continue;
                }
                if let Some(maj) = parse_small_u32(lt) {
                    major = maj;
                    version = Some(maj.to_string());
                    break;
                }
            }
        }
    }

    let is_claude = matches!(provider_id, "anthropic" | "claude-cli")
        || fam_tokens.iter().any(|t| t == "claude");
    let mut family = if is_claude {
        if fam_tokens.iter().any(|t| t == "opus") {
            "claude-opus".to_string()
        } else if fam_tokens.iter().any(|t| t == "sonnet") {
            "claude-sonnet".to_string()
        } else if fam_tokens.iter().any(|t| t == "fable") {
            "claude-fable".to_string()
        } else if fam_tokens.iter().any(|t| t == "haiku") {
            "claude-haiku".to_string()
        } else {
            fam_tokens.join("-")
        }
    } else {
        fam_tokens.join("-")
    };

    if matches!(provider_id, "chatgpt" | "openai") || raw.starts_with("gpt-") {
        match family.as_str() {
            "gpt-astra" => family = "astra".to_string(),
            "gpt-sol" => family = "sol".to_string(),
            "gpt-terra" => family = "terra".to_string(),
            _ => {}
        }
    }

    if family.is_empty() {
        family = raw.to_string();
    }

    ParsedFamily {
        family,
        has_version: version.is_some(),
        version,
        major,
        minor,
        patch,
        snapshot_date,
        is_latest_alias,
        is_prerelease,
    }
}

struct CatalogGroup {
    base_id: String,
    raw_label: String,
    created_s: Option<i64>,
    is_default: bool,
    default_effort: Option<&'static str>,
    collapsed_effort: bool,
    effort_map: HashMap<&'static str, String>,
    orig_index: usize,
}

/// Builds the structured `catalog` array for one provider group in `GET /api/models`.
///
/// Each input tuple is `(id, label, created_s, is_default)`.
pub fn build_provider_catalog(
    provider_id: &str,
    models: &[(String, String, Option<i64>, bool)],
) -> Vec<Value> {
    let mut groups: Vec<CatalogGroup> = Vec::with_capacity(models.len());
    let mut by_base: HashMap<String, usize> = HashMap::new();

    for (idx, (id, label, created_s, is_default)) in models.iter().enumerate() {
        if let Some((base, effort)) = split_effort_suffix(id) {
            let key = base.to_ascii_lowercase();
            if let Some(&pos) = by_base.get(&key) {
                let g = &mut groups[pos];
                g.effort_map.entry(effort).or_insert_with(|| id.clone());
                g.is_default |= *is_default;
                if *is_default && g.default_effort.is_none() {
                    g.default_effort = Some(effort);
                }
                if let Some(ts) = created_s {
                    g.created_s = Some(g.created_s.map_or(*ts, |prev| prev.max(*ts)));
                }
            } else {
                let mut effort_map = HashMap::new();
                effort_map.insert(effort, id.clone());
                by_base.insert(key, groups.len());
                groups.push(CatalogGroup {
                    base_id: base.to_string(),
                    raw_label: label.clone(),
                    created_s: *created_s,
                    is_default: *is_default,
                    default_effort: (*is_default).then_some(effort),
                    collapsed_effort: true,
                    effort_map,
                    orig_index: idx,
                });
            }
        } else {
            groups.push(CatalogGroup {
                base_id: id.clone(),
                raw_label: label.clone(),
                created_s: *created_s,
                is_default: *is_default,
                default_effort: None,
                collapsed_effort: false,
                effort_map: HashMap::new(),
                orig_index: idx,
            });
        }
    }

    let parsed: Vec<ParsedFamily> = groups
        .iter()
        .map(|g| parse_family_and_version(provider_id, &g.base_id, &g.raw_label))
        .collect();

    type FamilyRank = (bool, u32, u32, u32, bool, bool, bool, u32, i64, usize);
    let mut best_by_family: HashMap<&str, (usize, FamilyRank)> = HashMap::new();
    for (idx, (g, pf)) in groups.iter().zip(parsed.iter()).enumerate() {
        let rank = (
            pf.has_version,
            pf.major,
            pf.minor,
            pf.patch,
            !pf.is_prerelease,
            pf.is_latest_alias,
            pf.snapshot_date == 0,
            pf.snapshot_date,
            g.created_s.unwrap_or(i64::MIN),
            usize::MAX - g.orig_index,
        );
        match best_by_family.get(pf.family.as_str()) {
            Some(&(_, prev_rank)) if prev_rank >= rank => {}
            _ => {
                best_by_family.insert(pf.family.as_str(), (idx, rank));
            }
        }
    }

    let is_latest_flags: Vec<bool> = parsed
        .iter()
        .enumerate()
        .map(|(idx, pf)| {
            best_by_family
                .get(pf.family.as_str())
                .is_some_and(|&(best_idx, _)| best_idx == idx)
        })
        .collect();

    groups
        .into_iter()
        .zip(parsed)
        .zip(is_latest_flags)
        .map(|((g, pf), is_latest)| {
            let display_label = clean_label(provider_id, &g.raw_label, g.collapsed_effort);

            let (wire_id, default_effort, efforts, effort_models) = if g.collapsed_effort {
                let mut em_obj = Map::new();
                let mut eff_vec = Vec::new();
                for &(slot, slot_label) in &EFFORT_SLOTS {
                    if let Some(slug) = g.effort_map.get(slot) {
                        em_obj.insert(slot.to_string(), Value::String(slug.clone()));
                        eff_vec.push(effort_entry(slot, slot_label));
                    }
                }
                let def_eff = g
                    .default_effort
                    .filter(|slot| g.effort_map.contains_key(slot))
                    .or_else(|| g.effort_map.contains_key("medium").then_some("medium"))
                    .or_else(|| g.effort_map.contains_key("high").then_some("high"))
                    .or_else(|| {
                        EFFORT_SLOTS
                            .iter()
                            .find(|(slot, _)| g.effort_map.contains_key(slot))
                            .map(|(slot, _)| *slot)
                    })
                    .unwrap_or("");
                let wire = g
                    .effort_map
                    .get(def_eff)
                    .cloned()
                    .unwrap_or_else(|| g.base_id.clone());
                (
                    wire,
                    def_eff.to_string(),
                    eff_vec,
                    Value::Object(em_obj),
                )
            } else {
                (
                    g.base_id.clone(),
                    String::new(),
                    wire_efforts(provider_id, &g.base_id),
                    Value::Null,
                )
            };

            json!({
                "id": wire_id,
                "base_id": g.base_id,
                "provider": provider_id,
                "label": display_label,
                "family": pf.family,
                "version": pf.version,
                "is_latest": is_latest,
                "default": g.is_default,
                "default_effort": default_effort,
                "efforts": efforts,
                "effort_models": effort_models,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "model_catalog_families_tests.rs"]
mod tests;
