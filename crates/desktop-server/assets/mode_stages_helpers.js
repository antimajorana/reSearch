// Helper utilities extracted from `mode_stages.js` to stay well below the 600-line ceiling.
import * as api from './api.js';
import { normalizeProviderGroups } from './model_catalog_client.js';

import { EXPLORE_VISIBILITY_STORAGE_KEY } from './idea_state.js';

export function dismissProjectsOverlay(getEl) {
  const projEl = getEl('project-overview');
  if (projEl && !projEl.hidden) {
    const toggle = getEl('projects-open-btn');
    if (toggle && toggle.getAttribute?.('aria-expanded') === 'true') toggle.click?.();
    if (!projEl.hidden) projEl.hidden = true;
  }
  getEl('app-shell')?.removeAttribute?.('data-project-overview');
}

export function maybeRestoreHomeExplore(getEl, activeId) {
  const homeCard = getEl('home-explore-card');
  if (!homeCard) return;
  if (activeId) { homeCard.hidden = true; return; }
  let enabled = false;
  try { enabled = typeof localStorage !== 'undefined' && localStorage?.getItem(EXPLORE_VISIBILITY_STORAGE_KEY) === '1'; } catch { enabled = false; }
  homeCard.hidden = !(enabled && (homeCard.children?.length || 0) > 0);
}

export function ensureIdeaStylesheet() {
  if (typeof document === 'undefined' || !document.head || typeof document.querySelector !== 'function') return;
  if (document.querySelector('link[href="/assets/idea.css"]')) return;
  const link = Object.assign(document.createElement('link'), { rel: 'stylesheet', href: '/assets/idea.css' });
  document.head.appendChild(link);
}

export function normalizeMode(raw) {
  const norm = String(raw || '').trim().toLowerCase();
  if (norm === 'solve' || norm === 'explore') return norm;
  return (norm === 'investigation' || norm === 'investigate') ? 'investigate' : 'research';
}

export function normalizeConnectedModels(raw) {
  const groups = normalizeProviderGroups(raw);
  const out = [];
  const seen = new Set();
  for (const g of groups) {
    for (const entry of g.catalog || []) {
      const key = `${g.id}::${entry.base_id || entry.id}`;
      if (seen.has(key)) continue;
      seen.add(key);
      out.push({
        provider: g.id,
        model: entry.id,
        baseId: entry.base_id || entry.id,
        providerLabel: g.label,
        shortLabel: g.short_label,
        label: entry.label,
        route: g.route,
        family: entry.family,
        version: entry.version,
        isLatest: entry.is_latest,
        default: entry.default,
        defaultEffort: entry.default_effort,
        efforts: entry.efforts,
        effortModels: entry.effort_models,
      });
    }
  }
  return out;
}

export function detectModelConnected(deps = {}) {
  if (typeof deps.isModelConnected === 'function') return Boolean(deps.isModelConnected());
  const sel = typeof document !== 'undefined' && typeof document.getElementById === 'function' ? document.getElementById('composer-model') : null;
  return Boolean(sel?.options && Array.from(sel.options).some((opt) => opt && !opt.disabled && opt.value && !String(opt.value).startsWith('__')));
}

export async function resolveStageGrant({ sessionId, grant, approved, customFetch, apiMod = api, fetchJson }) {
  const encSid = encodeURIComponent(sessionId);
  let callId = grant?.call_id || '';
  let digest = grant?.digest || '';
  if (!callId || !digest) {
    const pendingResp = (!customFetch && typeof apiMod.getPendingApprovals === 'function')
      ? await apiMod.getPendingApprovals(sessionId)
      : await fetchJson('GET', `/api/sessions/${encSid}/approvals`);
    const list = Array.isArray(pendingResp?.pending) ? pendingResp.pending : [];
    const match = list.find((p) => (
      (grant?.call_id && p.call_id === grant.call_id)
      || (grant?.caller && p.caller === grant.caller && (!grant.tool_id || (p.tool_id || p.tool) === grant.tool_id))
      || (grant?.effect && p.effect === grant.effect)
    ));
    if (match) { callId = match.call_id; digest = match.digest; }
  }
  if (!callId || !digest) {
    return { approved: false, pending: true, reason: 'Approvals are prompted when the first turn starts.' };
  }
  const payload = { digest, approved: Boolean(approved), approve_for_session: Boolean(approved && grant?.kind === 'session_capability') };
  return (!customFetch && typeof apiMod.respondApproval === 'function')
    ? apiMod.respondApproval(sessionId, callId, payload)
    : fetchJson('POST', `/api/sessions/${encSid}/approvals/${encodeURIComponent(callId)}`, payload);
}

export async function resolveStageConnectedModels(deps = {}, { customFetch, apiMod = api } = {}) {
  if (typeof deps.listConnectedModels === 'function') {
    try { return normalizeConnectedModels(await deps.listConnectedModels()); } catch { return []; }
  }
  if (!customFetch && typeof apiMod?.getModels === 'function') {
    try { return normalizeConnectedModels(await apiMod.getModels(false)); } catch { return []; }
  }
  return [];
}

export const solveDagSig = (v) => `${(Array.isArray(v?.steps) ? v.steps : []).map((s) => `${s?.entry_id || ''}:${s?.badge?.label || ''}:${s?.badge?.own || ''}`).join(',')}|${Array.isArray(v?.checks) ? v.checks.length : 0}|${v?.done ? `${v.done.seq || ''}:${v.done.status || ''}:${v.done.final_entry_id || ''}` : ''}`;

export function mapPendingApprovalGrants(v) {
  const pending = Array.isArray(v?.approval_grants?.pending_approvals) ? v.approval_grants.pending_approvals : [];
  return pending.map((p) => ({
    id: p.call_id, call_id: p.call_id, digest: p.digest, caller: p.caller,
    tool_id: p.tool_id || p.tool, effect: p.effect, status: 'pending',
    kind: p.allow_session_approve ? 'session_capability' : 'worker_session',
    label: `${p.tool_id || p.tool || 'tool'} (${p.caller || 'solver'})`,
  }));
}

export async function submitSolveStepCorrection({ payload, currentView, deps = {}, postAndRefresh, encSid }) {
  if (typeof deps.onStepCorrected === 'function') return deps.onStepCorrected(payload);
  const hasConnected = Boolean(
    currentView?.model_connected
    || (Array.isArray(currentView?.connected_models) && currentView.connected_models.length > 0)
    || detectModelConnected(deps),
  );
  if (hasConnected) {
    return postAndRefresh(`/api/sessions/${encSid}/solve/continue`, {
      correct_entry_id: payload?.entryId,
      note: payload?.correctionText || payload?.text || '',
    });
  }
  return { ok: false, error: 'Connect a model before requesting a correction.' };
}

export async function openSolveSessionSource(sessionId, target, deps = {}) {
  if (!sessionId || !target?.source_id) return false;
  if (typeof deps.onOpenSource === 'function') return deps.onOpenSource(target, sessionId);
  if (typeof deps.openSessionSource === 'function') {
    return deps.openSessionSource(sessionId, target.source_id, target.path, target);
  }
  const mod = await import('./canvas_sources.js');
  return mod.openSessionSource?.(sessionId, target.source_id, target.path, target);
}

export function navigateLessonOrigin(origin, deps = {}, doc = null) {
  if (typeof deps.onNavigateOrigin === 'function') return deps.onNavigateOrigin(origin);
  const sid = String(origin?.session_id || origin?.session || '').trim();
  if (!sid) return false;
  const rail = typeof globalThis !== 'undefined' ? globalThis.__reSearchSessionRail : null;
  if (typeof rail?.selectById === 'function') {
    rail.selectById(sid);
    return true;
  }
  const targetDoc = doc || (typeof document !== 'undefined' ? document : null);
  const escapedSid = sid.replace(/["\\]/g, '\\$&');
  let row = null;
  try {
    row = typeof targetDoc?.querySelector === 'function'
      ? targetDoc.querySelector(`[data-session-id="${escapedSid}"]`)
      : null;
  } catch {
    return false;
  }
  if (row && typeof row.click === 'function') {
    row.click();
    return true;
  }
  return false;
}

export async function fileAndRefreshSession(rail, id) {
  if (!id || typeof rail?.fileAndRefresh !== 'function') return;
  try { await rail.fileAndRefresh(id); } catch { /* ignore */ }
}

