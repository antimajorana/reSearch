//! Read-only skeleton loading and in-memory synthesis for Investigate `GET` endpoints (H4).
//!
//! `GET /investigation/{skeleton,mapview,node-text,legacy}` MUST NEVER create directories, open a
//! read-write ledger, delete blobs, or write blobs/events to disk. When a pinned source lacks a
//! persisted `investigation.skeleton` event or its blob is missing/corrupt on disk, this module
//! computes and hash-verifies the skeleton purely in memory.

use crate::investigation::{is_investigation, latest};
use crate::investigation_skeleton::{
    build_skeleton_from_receipt, derive_paper_identity, find_source_receipt, is_lower_hex_prefix,
    is_skeleton_receipt, latest_skeleton_for_source, open_and_read, receipt_for_skeleton_event,
    SkeletonRecord, EVENT_INVESTIGATION_PAPER, EVENT_INVESTIGATION_SKELETON,
};
use crate::routes_session::{bad, internal, not_found};
use crate::state::DesktopState;
use ledger::{Event, Ledger};
use research_tools::paper_key::PaperKey;
use research_tools::skeleton::PaperSkeleton;

fn storage(err: impl ToString) -> (u16, String) {
    internal(err.to_string())
}

/// Loads a persisted skeleton blob or rebuilds it from hash-pinned ingested files.
///
/// Only removes/persists a repaired blob when `persist` is `true` (explicit read-write callers).
pub(crate) fn load_skeleton_with_mode(
    state: &DesktopState,
    ledger: &Ledger,
    session_id: &str,
    ev: &Event,
    receipt: Option<&Event>,
    persist: bool,
) -> Result<SkeletonRecord, (u16, String)> {
    let blob_hash = ev.payload["blob"]
        .as_str()
        .ok_or_else(|| internal("stored investigation.skeleton missing `blob` hash"))?;
    // Rule 6.13: keep stored skeleton unchanged when its blob matches the recorded digest.
    if let Some(bytes) = ledger
        .get_blob(blob_hash)
        .ok()
        .filter(|b| ledger::sha256_hex(b) == blob_hash)
    {
        let skeleton: PaperSkeleton = serde_json::from_slice(&bytes).map_err(storage)?;
        return Ok(SkeletonRecord {
            event_seq: ev.seq,
            blob_hash: blob_hash.to_string(),
            skeleton,
            timing: None,
            rebuilt: false,
        });
    }
    // Rule 6.2: missing or corrupt blob triggers a deterministic rebuild from hash-pinned files.
    let receipt = receipt.ok_or_else(|| {
        internal("skeleton blob mismatch: source.ingested receipt missing for rebuild")
    })?;
    let (paper_key, version) = match ev.payload["paper_key"]
        .as_str()
        .and_then(|s| PaperKey::parse(s).ok())
    {
        Some(k) => (k, ev.payload["version"].as_str().map(str::to_string)),
        None => derive_paper_identity(receipt, None, None).map_err(internal)?,
    };
    let env = state.research_env_for_session(session_id).map_err(internal)?;
    let (rebuilt_skel, timing) =
        build_skeleton_from_receipt(&env.sandbox(), session_id, receipt, paper_key, version)
            .map_err(|e| internal(format!("skeleton blob mismatch and rebuild failed: {e}")))?;
    let rebuilt_bytes = serde_json::to_vec(&rebuilt_skel).map_err(storage)?;
    if ledger::sha256_hex(&rebuilt_bytes) != blob_hash {
        return Err(internal(
            "skeleton blob mismatch: rebuild from hash-pinned source produced a different digest",
        ));
    }
    if persist {
        if ledger.is_read_only() {
            return Err(internal(
                "cannot persist repaired skeleton blob through a read-only ledger",
            ));
        }
        if blob_hash.len() == 64 && is_lower_hex_prefix(blob_hash, 64) {
            let _ = std::fs::remove_file(
                state
                    .cfg
                    .data_dir
                    .join("blobs")
                    .join(&blob_hash[..2])
                    .join(blob_hash),
            );
        }
        ledger.put_blob(&rebuilt_bytes).map_err(storage)?;
    }
    Ok(SkeletonRecord {
        event_seq: ev.seq,
        blob_hash: blob_hash.to_string(),
        skeleton: rebuilt_skel,
        timing: Some(timing),
        rebuilt: true,
    })
}

/// Strictly read-only variant of `ensure_skeleton_on_open` for HTTP `GET` routes.
pub(crate) fn ensure_skeleton_on_open_readonly(
    state: &DesktopState,
    session_id: &str,
) -> Result<Option<SkeletonRecord>, (u16, String)> {
    let (ledger, events) = open_and_read(state, session_id)?;
    ensure_skeleton_from_projection(state, &ledger, session_id, &events)
}

/// Strictly read-only skeleton loader consuming already-projected Investigation domain events (`H3`).
pub(crate) fn ensure_skeleton_from_projection(
    state: &DesktopState,
    ledger: &Ledger,
    session_id: &str,
    events: &[Event],
) -> Result<Option<SkeletonRecord>, (u16, String)> {
    if !is_investigation(events) {
        return Ok(None);
    }
    let Some(source_id) =
        latest(events, EVENT_INVESTIGATION_PAPER).and_then(|e| e.payload["source_id"].as_str())
    else {
        return Ok(None);
    };
    let Some(receipt) =
        find_source_receipt(events, source_id, None).filter(|r| is_skeleton_receipt(r))
    else {
        return Ok(None);
    };
    if let Some(ev) = latest_skeleton_for_source(events, source_id, receipt.seq) {
        return load_skeleton_with_mode(state, ledger, session_id, ev, Some(receipt), false)
            .map(Some);
    }
    let (paper_key, version) = derive_paper_identity(receipt, None, None).map_err(bad)?;
    let env = state.research_env_for_session(session_id).map_err(internal)?;
    let (skeleton, timing) =
        match build_skeleton_from_receipt(&env.sandbox(), session_id, receipt, paper_key, version) {
            Ok(pair) => pair,
            Err(_) => return Ok(None),
        };
    let json_bytes = serde_json::to_vec(&skeleton).map_err(storage)?;
    let blob_hash = ledger::sha256_hex(&json_bytes);
    Ok(Some(SkeletonRecord {
        event_seq: receipt.seq,
        blob_hash,
        skeleton,
        timing: Some(timing),
        rebuilt: false,
    }))
}

/// Strictly read-only query loader for `GET /investigation/skeleton` and `GET /investigation/node-text`.
pub(crate) fn load_skeleton_for_query_readonly(
    state: &DesktopState,
    session_id: &str,
    requested_seq: Option<u64>,
) -> Result<Option<SkeletonRecord>, (u16, String)> {
    let (ledger, events) = open_and_read(state, session_id)?;
    if let Some(seq) = requested_seq {
        if let Some(ev) = events
            .iter()
            .find(|e| e.seq == seq && e.kind == EVENT_INVESTIGATION_SKELETON)
        {
            return load_skeleton_with_mode(
                state,
                &ledger,
                session_id,
                ev,
                receipt_for_skeleton_event(&events, ev),
                false,
            )
            .map(Some);
        }
        let matches_pinned_receipt = is_investigation(&events)
            && latest(&events, EVENT_INVESTIGATION_PAPER)
                .and_then(|e| e.payload["source_id"].as_str())
                .and_then(|sid| find_source_receipt(&events, sid, None))
                .filter(|r| is_skeleton_receipt(r))
                .is_some_and(|r| r.seq == seq);
        if matches_pinned_receipt {
            drop(ledger);
            return ensure_skeleton_on_open_readonly(state, session_id);
        }
        return Err(not_found(format!("no skeleton at seq {seq}")));
    }
    if latest(&events, EVENT_INVESTIGATION_PAPER).is_some() {
        drop(ledger);
        return ensure_skeleton_on_open_readonly(state, session_id);
    }
    match latest(&events, EVENT_INVESTIGATION_SKELETON) {
        Some(ev) => load_skeleton_with_mode(
            state,
            &ledger,
            session_id,
            ev,
            receipt_for_skeleton_event(&events, ev),
            false,
        )
        .map(Some),
        None => Ok(None),
    }
}
