// Helper utilities extracted from `mode_stages.js` to stay well below the 600-line ceiling.
import * as api from './api.js';
import { normalizeProviderGroups } from './model_catalog_client.js';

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
