// Explore mode REST API helpers (package X4).
// Uses the CSRF token initialized by api.js (never puts tokens in URLs).
import { getCsrfToken } from './api.js';

const TOKEN_STORAGE_KEY = 're-search-token';
let activeExploreSessionId = '';

function rememberSessionId(id) {
  const trimmed = String(id || '').trim();
  if (trimmed) activeExploreSessionId = trimmed;
}

export function setActiveExploreSessionId(id) {
  activeExploreSessionId = String(id || '').trim();
  return activeExploreSessionId;
}

export function getActiveExploreSessionId() {
  const globalSid = typeof globalThis !== 'undefined'
    ? String(globalThis.__reSearchActiveSessionId || '').trim()
    : '';
  if (globalSid) return globalSid;
  if (typeof document !== 'undefined' && typeof document.querySelector === 'function') {
    const activeEl = document.querySelector(
      '#session-list .session-item.is-active, #session-list .session-item.active, #session-list [aria-current="true"]',
    );
    const domSid = String(
      activeEl?.getAttribute?.('data-session-id') || activeEl?.dataset?.sessionId || '',
    ).trim();
    if (domSid) return domSid;
  }
  return activeExploreSessionId;
}

export async function openExploreChildSession(info) {
  const id = info?.session_id || info?.id;
  if (!id) return;
  const rawMode = String(info?.mode || 'solve');
  const mode = rawMode === 'investigate' ? 'investigation' : rawMode;
  const title = String(
    info?.title
    || info?.prefill?.title
    || info?.receipt?.packet?.title
    || (mode === 'investigation' ? 'Investigate' : 'Solve'),
  );
  const rail = typeof globalThis !== 'undefined' ? globalThis.__reSearchSessionRail : null;
  if (rail && typeof rail.upsertSession === 'function') {
    await rail.upsertSession({ id, title, mode, archived: false }, { select: true });
    return;
  }
  const stages = typeof globalThis !== 'undefined' ? globalThis.__reSearchModeStages : null;
  if (stages && typeof stages.syncFromRail === 'function') {
    await stages.syncFromRail(id, [{ id, mode }]);
    return;
  }
  if (typeof document !== 'undefined' && typeof document.dispatchEvent === 'function' && typeof CustomEvent === 'function') {
    document.dispatchEvent(new CustomEvent('research:open-session', { detail: { session_id: id, mode, title } }));
  }
}

export function resolveIdeaToken() {
  const tok = getCsrfToken();
  if (tok) return tok;
  if (typeof document !== 'undefined' && typeof document.querySelector === 'function') {
    const meta = document.querySelector('meta[name="re-search-csrf"]');
    if (meta && typeof meta.content === 'string' && meta.content.trim()) {
      return meta.content.trim();
    }
  }
  try {
    if (typeof window !== 'undefined' && window?.sessionStorage) {
      const stored = window.sessionStorage.getItem(TOKEN_STORAGE_KEY);
      if (stored && stored.trim()) return stored.trim();
    }
  } catch {
    // sessionStorage unavailable.
  }
  return '';
}

async function ideaJson(method, path, body) {
  const headers = {};
  const token = resolveIdeaToken();
  if (token) headers['X-ReSearch-Token'] = token;
  const init = { method, credentials: 'same-origin', headers };
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    init.body = JSON.stringify(body);
  }
  const resp = await fetch(path, init);
  const text = await resp.text();
  let data = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = { raw: text };
    }
  }
  if (!resp.ok) {
    const msg = (data && (data.error || data.message)) || `HTTP ${resp.status}`;
    const err = new Error(msg);
    err.status = resp.status;
    err.payload = data;
    throw err;
  }
  return data;
}

/** Local-only preview: zero network requests, zero sessions created. */
export function previewIdea(payload) {
  return ideaJson('POST', '/api/idea/preview', payload);
}

/** Create an Explore session (`POST /api/sessions` with `mode: "explore"`). */
export async function createExploreSession(payload) {
  const res = await ideaJson('POST', '/api/sessions', { ...payload, mode: 'explore' });
  rememberSessionId(res?.id);
  return res;
}

/** Fetch an Explore session including its `"idea"` view projection. */
export async function getExploreSession(sessionId) {
  const res = await ideaJson('GET', `/api/sessions/${encodeURIComponent(sessionId)}`);
  rememberSessionId(res?.id || sessionId);
  return res;
}

/** Invoke an Explore session operation (`POST /api/sessions/{id}/idea/{op}`). */
export async function postIdeaOp(sessionId, op, payload = {}) {
  const res = await ideaJson(
    'POST',
    `/api/sessions/${encodeURIComponent(sessionId)}/idea/${encodeURIComponent(op)}`,
    payload,
  );
  rememberSessionId(sessionId);
  return res;
}

/** Dispatch an approval decision through the shared desktop approval route. */
export async function decideIdeaApproval(sessionId, callId, payload) {
  const res = await ideaJson(
    'POST',
    `/api/sessions/${encodeURIComponent(sessionId)}/approvals/${encodeURIComponent(callId)}`,
    payload,
  );
  rememberSessionId(sessionId);
  return res;
}

/** Attach a user-supplied PDF/TeX file (or uploaded source_id) to an Explore paper key (X9). */
export function attachIdeaPdf(sessionId, attachPayload) {
  return postIdeaOp(sessionId, 'read', { attach_pdf: attachPayload });
}

/** Fetch read-only F7 incoming/outgoing hand-offs and child session statuses (`00-overview.md` 4.1 Rule 5). */
export async function getExploreHandoffs(sessionId) {
  const res = await ideaJson('GET', `/api/sessions/${encodeURIComponent(sessionId)}/handoffs`);
  rememberSessionId(sessionId);
  return res;
}

/** Send structured Explore citations into a new Solve session (`POST /api/sessions/{id}/idea/citations-to-solve`). */
export async function sendExploreCitationsToSolve(sessionId, payload = {}) {
  const sid = String(sessionId || '').trim();
  if (!sid) throw new Error('sessionId is required to send citations to Solve');
  const res = await ideaJson(
    'POST',
    `/api/sessions/${encodeURIComponent(sid)}/idea/citations-to-solve`,
    payload,
  );
  rememberSessionId(sid);
  return res;
}
