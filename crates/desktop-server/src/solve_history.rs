//! Older public turns are a branch-local index of event numbers. Replay the
//! original event stream on demand, including multi-part responses, without
//! admitting discarded futures or sending the whole archive to a model.
use super::{EarlierProgress, Event, SolveDiscussion, SolveReply, Value, STALE};
use serde_json::json;

fn read(events: &[Event], wanted: &[u64], restore: bool) -> (EarlierProgress, Vec<SolveReply>) {
    let mut d = SolveDiscussion::default();
    let mut page = vec![];
    let mut past = EarlierProgress::default();
    if wanted.is_empty() {
        return (past, page);
    }
    for event in events {
        d.apply(event);
        let Some(reply) = d.replies.back() else {
            continue;
        };
        if !wanted.contains(&reply.seq) {
            continue;
        }
        if event.seq == reply.seq {
            if restore {
                past = d.past.clone();
                for older in d.replies.iter().take(d.replies.len() - 1) {
                    past.remember(older.clone());
                }
            }
            page.push(reply.clone());
        } else if d.current == Some(reply.seq)
            && matches!(event.kind.as_str(), "model.text" | "model.refusal")
        {
            if let Some(last) = page.last_mut().filter(|last| last.seq == reply.seq) {
                *last = reply.clone();
            }
        }
        if event.kind == "session.end" && page.len() == wanted.len() {
            break;
        }
    }
    (past, page)
}

pub(super) fn restore(events: &[Event], at: u64) -> Result<Value, String> {
    let (past, mut page) = read(events, &[at], true);
    let turn = page
        .pop()
        .filter(|r| r.guided_action.is_some() && !r.refusal)
        .ok_or(STALE)?;
    Ok(json!((past, turn)))
}

impl SolveDiscussion {
    pub(crate) fn archive_page(events: &[Event], req: &Value) -> Result<Value, String> {
        let mut d = Self::default();
        for event in events {
            d.apply(event);
        }
        d.check_branch(req)?;
        if !d.work_together
            || req["setup_seq"].as_u64() != Some(d.setup_seq)
            || req["reply_to"].as_u64() != d.replies.back().map(|r| r.seq)
        {
            return Err(STALE.into());
        }
        let before = req["before"].as_u64().unwrap_or(u64::MAX);
        let index = &d.book.archive;
        let end = index.partition_point(|seq| *seq < before);
        let start = end.saturating_sub(10);
        let (_, page) = read(events, &index[start..end], false);
        if page.len() != end - start {
            return Err(STALE.into());
        }
        Ok(json!({"remaining":start, "replies":page}))
    }
}
