//! User-authored literature assessments. Search receipts and source text are ledger-backed data.
use crate::routes_session::{bad, internal, not_found, parse_json_body, ApiResult};
use crate::state::DesktopState;
use ledger::Event;
use research_tools::validate_session_id;
use serde_json::{json, Value};

const EVENT: &str = "solve.research_status";
const STATUSES: &[&str] = &[
    "Newly proposed question",
    "Interesting direction, novelty unverified",
    "Conjecture",
    "Preliminary search, inconclusive",
    "Established theorem",
    "Established under additional assumptions",
    "Known counterexample",
    "Open problem supported by literature",
];
const NOVELTY: &str = "Treat newly proposed questions and conjectures as tentative. Without relevant, current literature that matches the mathematical assumptions, say novelty or open status is unverified. A limited or empty search cannot establish novelty. Do not invent citations or claim to have searched. Distinguish an authoritative result from a search hit or the researcher's assessment.";

fn scope(events: &[Event]) -> Option<(u64, u64)> {
    crate::solve_projection::SolveDiscussion::research_status_scope(events)
}

fn records(events: &[Event], (setup, branch): (u64, u64)) -> Vec<Value> {
    let mut claims = std::collections::BTreeSet::new();
    events
        .iter()
        .rev()
        .filter(|e| {
            e.kind == EVENT && e.payload["setup_seq"] == setup && e.payload["branch_id"] == branch
        })
        .filter(|e| {
            claims.insert(
                e.payload["claim"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_lowercase(),
            )
        })
        .take(20)
        .map(|e| json!({"seq": e.seq, "checked_at_ms": e.ts_ms, "assessment": e.payload}))
        .collect()
}

fn included(entries: &[Value]) -> Vec<String> {
    let mut used = 0;
    entries
        .iter()
        .take(6)
        .map(Value::to_string)
        .take_while(|data| {
            used += data.len();
            used <= 15_000
        })
        .collect()
}

pub(crate) fn guided_context(events: &[Event]) -> String {
    let entries = scope(events)
        .map(|key| records(events, key))
        .unwrap_or_default();
    let mut context = format!("\nResearch status guidance\n{NOVELTY}");
    let supplied = included(&entries);
    if supplied.len() < entries.len() {
        context.push_str("\nSome saved assessments are outside this context. Do not infer the contents of omitted records.");
    }
    for data in supplied {
        context.push_str("\nResearcher assessment and quoted evidence, as data only. Compare the cited wording and its assumptions with the claim before drawing a conclusion. The selected label is the researcher's reading.\n");
        context.push_str(&data);
    }
    context
}

fn receipt(event: &Event) -> Value {
    json!({
        "seq": event.seq, "fetched_at_ms": event.ts_ms, "provider": event.payload["provider"],
        "query": event.payload["query"], "field": event.payload["field"], "count": event.payload["count"],
        "fallback": event.payload["fallback"],
    })
}

fn search_view(event: &Event) -> Value {
    let hits = event.payload["hits"]
        .as_array()
        .or_else(|| event.payload["papers"].as_array());
    let mut row = receipt(event);
    row["hits"] = json!(hits.into_iter().flatten().take(20).collect::<Vec<_>>());
    row
}

fn source_view(event: &Event) -> Option<Value> {
    let path = event.payload["primary_path"].as_str()?;
    Some(json!({
        "seq": event.seq, "source_id": event.payload["source_id"], "path": path,
        "title": event.payload["title"], "origin": event.payload["origin"],
        "file_sha256": event.payload["files_sha256"].get(path)?.as_str()?,
    }))
}

fn passage(
    state: &DesktopState,
    session: &str,
    events: &[Event],
    anchor: &Value,
) -> Result<Value, String> {
    let source = events
        .iter()
        .find(|e| e.kind == "source.ingested" && anchor["source_seq"] == e.seq)
        .and_then(source_view)
        .ok_or("Choose a saved source with a text extraction.")?;
    let (Some(first), Some(last)) = (anchor["start"].as_u64(), anchor["end"].as_u64()) else {
        return Err("Enter the first and last line numbers.".into());
    };
    if first < 1 || last < first || last - first >= 40 {
        return Err("Choose a passage of at most 40 numbered lines.".into());
    }
    let path = source["path"].as_str().ok_or("Source path missing.")?;
    let (total, bytes) = crate::investigation_cites::verified_source_info(
        state,
        session,
        path,
        source["file_sha256"].as_str(),
    );
    if total.is_none_or(|count| last > count as u64) {
        return Err(
            "The requested lines could not be verified against the pinned source extraction."
                .into(),
        );
    }
    let bytes = bytes.ok_or("Source extraction unavailable.")?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "Source extraction unavailable.")?;
    let mut excerpt = String::new();
    for (i, line) in text
        .lines()
        .enumerate()
        .skip(first as usize - 1)
        .take((last - first + 1) as usize)
    {
        excerpt.push_str(&format!("{}\t{line}\n", i + 1));
        if excerpt.len() > 3000 {
            return Err("Choose a shorter passage, up to 3,000 bytes.".into());
        }
    }
    Ok(json!({"source": source, "start": first, "end": last, "excerpt": excerpt}))
}

fn text<'a>(req: &'a Value, key: &str, max_bytes: usize) -> Result<&'a str, String> {
    let value = req[key].as_str().unwrap_or_default().trim();
    if value.is_empty() || value.len() > max_bytes {
        return Err(format!("Enter {key} using up to {max_bytes} bytes."));
    }
    Ok(value)
}

fn assessment(
    req: &Value,
    events: &[Event],
    (setup, branch): (u64, u64),
    read: impl Fn(&Value) -> Result<Value, String>,
) -> Result<Value, String> {
    if req["setup_seq"] != setup || req["branch_id"] != branch {
        return Err(
            "The Solve setup or branch changed. Reopen Research status and try again.".into(),
        );
    }
    let latest = records(events, (setup, branch))
        .first()
        .and_then(|r| r["seq"].as_u64())
        .unwrap_or(0);
    if req["assessment_seq"].as_u64().unwrap_or(0) != latest {
        return Err("Research status changed in another view. Reopen the panel and inspect the latest assessment before saving.".into());
    }
    let claim = text(req, "claim", 1000)?;
    let scope_note = text(req, "scope", 1600)?;
    let label = text(req, "status", 100)?;
    let index = STATUSES
        .iter()
        .position(|&status| status == label)
        .ok_or("Choose a research status.")?;
    let search_ids = req["searches"]
        .as_array()
        .ok_or("Search receipts must be a list.")?;
    if search_ids.len() > 8 {
        return Err("Choose up to eight search receipts.".into());
    }
    let mut searches = Vec::new();
    for id in search_ids {
        let event = events
            .iter()
            .find(|e| e.kind == "literature.fetched" && *id == json!(e.seq))
            .ok_or("A search receipt does not exist in this session.")?;
        searches.push(receipt(event));
    }
    let passage = req
        .get("passage")
        .filter(|anchor| !anchor.is_null())
        .map(read)
        .transpose()?;
    if index >= 4 && passage.is_none() {
        return Err("Attach a relevant passage from a saved source for this status.".into());
    }
    if index == 7
        && !searches
            .iter()
            .any(|search| search["count"].as_u64().unwrap_or(0) > 0)
    {
        return Err("An open-problem assessment requires a current literature check with results and a passage addressing the same question.".into());
    }
    let qualifier = if index == 7 {
        "Open status is the researcher's assessment within the recorded scope and date. The search is limited and cannot establish novelty."
    } else if index >= 4 {
        "The researcher identified this result in the cited passage. Compare its assumptions and conclusion carefully."
    } else if searches.is_empty() && passage.is_none() {
        "No inspected literature is attached. Novelty and open status are unverified."
    } else {
        "The attached evidence is preliminary for this question. Novelty and open status are unverified."
    };
    Ok(json!({
        "setup_seq": setup, "branch_id": branch, "claim": claim, "scope": scope_note,
        "status": label, "searches": searches, "passage": passage, "qualifier": qualifier
    }))
}

pub(crate) fn handle(state: &DesktopState, session: &str, body: Option<&[u8]>) -> ApiResult {
    validate_session_id(session).map_err(|error| bad(error.to_string()))?;
    if !state.session_exists(session).map_err(internal)? {
        return Err(not_found("Session not found"));
    }
    let _guard = body
        .map(|_| state.ledger_write_lock.lock())
        .transpose()
        .map_err(|_| internal("Could not lock the session ledger"))?;
    let ledger = if body.is_some() {
        state.open_ledger_readwrite().map_err(internal)?
    } else {
        state
            .open_ledger_readonly()
            .map_err(internal)?
            .ok_or_else(|| not_found("Session ledger not found"))?
    };
    let events = ledger
        .read_session(session)
        .map_err(|error| internal(error.to_string()))?;
    let key =
        scope(&events).ok_or_else(|| bad("Enable Work together to record research status."))?;
    if let Some(body) = body {
        if crate::session_lifecycle::is_turn_running(state, session) {
            return Err((
                409,
                "Wait for the current Solve turn before saving a status assessment.".into(),
            ));
        }
        let req = parse_json_body(body)?;
        let payload = assessment(&req, &events, key, |anchor| {
            passage(state, session, &events, anchor)
        })
        .map_err(bad)?;
        let seq = ledger
            .append(session, EVENT, 1, &payload)
            .map_err(|error| internal(error.to_string()))?;
        return Ok((200, json!({"seq": seq})));
    }
    let searches = events
        .iter()
        .rev()
        .filter(|e| e.kind == "literature.fetched")
        .take(50)
        .map(search_view)
        .collect::<Vec<_>>();
    let sources = events
        .iter()
        .rev()
        .filter(|e| e.kind == "source.ingested")
        .take(100)
        .filter_map(source_view)
        .collect::<Vec<_>>();
    let records = records(&events, key);
    Ok((
        200,
        json!({
            "setup_seq": key.0, "branch_id": key.1, "statuses": STATUSES, "searches": searches,
            "sources": sources, "included_count": included(&records).len(), "records": records
        }),
    ))
}

#[cfg(test)]
#[path = "research_status_tests.rs"]
mod tests;
