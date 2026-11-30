//! Bounded per-session `SessionProjection` caches attached to [`crate::state::DesktopState`] (`H3`).

use ledger::{Ledger, ProjectionCache, SessionProjection};

use crate::idea_projection::IdeaProjection;
use crate::investigation_projection::{ChildStatusProjection, DesktopInvestigationProjection};
use crate::solve_projection::SolveViewProjection;
use crate::usage_projection::SessionUsageProjection;

/// Dedicated incremental fold caches for all 4 hot view paths plus child handoff summaries.
#[derive(Default)]
pub struct DesktopProjections {
    pub solve: ProjectionCache<SolveViewProjection>,
    pub idea: ProjectionCache<IdeaProjection>,
    pub investigation: ProjectionCache<DesktopInvestigationProjection>,
    pub child_status: ProjectionCache<ChildStatusProjection>,
    pub usage: ProjectionCache<SessionUsageProjection>,
}

/// Read-only helper returning `P::empty()` when no ledger DB exists on disk yet.
pub fn get_or_empty<P: SessionProjection>(
    cache: &ProjectionCache<P>,
    ledger: Option<&Ledger>,
    session_id: &str,
) -> Result<P, String> {
    match ledger {
        Some(l) => cache.get_or_update(l, session_id).map_err(|e| e.to_string()),
        None => Ok(P::empty()),
    }
}
