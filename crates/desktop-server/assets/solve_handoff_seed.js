// Deterministic Solve setup seeding from hand-off packets (#8-9) plus fast loading
// placeholder and fetch helpers extracted from `mode_stages.js`.
// Zero `innerHTML` writes; DOM nodes use `textContent` and attributes only.
import { renderRichInline } from './rich_render.js';

export function renderSessionTitleSafe(el, title) {
  if (!el) return;
  const text = String(title ?? '');
  if (el.dataset) el.dataset.rawTitle = text.trim();
  const kx = typeof globalThis !== 'undefined' ? globalThis.window?.katex : null;
  if (typeof kx?.renderToString === 'function') renderRichInline(el, text, { katex: kx });
  else el.textContent = text;
}

export function syncSessionTitleInUi(titleEl, sessionId, title) {
  const clean = String(title ?? '').trim();
  if (!clean) return;
  if (titleEl) renderSessionTitleSafe(titleEl, clean);
  if (typeof document !== 'undefined' && typeof document.dispatchEvent === 'function' && typeof CustomEvent === 'function') {
    document.dispatchEvent(new CustomEvent('research:session-title', { detail: { id: sessionId, title: clean } }));
  }
  const rail = typeof globalThis !== 'undefined' ? globalThis.__reSearchSessionRail : null;
  if (rail && typeof rail.upsertSession === 'function' && sessionId) {
    void rail.upsertSession({ id: sessionId, title: clean }, { select: false });
  }
}

export function solveInitialFromHandoff(handoffs) {
  const p = handoffs?.prefill;
  if (!p || p.target_mode !== 'solve') return null;
  const seed = {
    statement: p.statement || '',
    taskKind: p.task_kind || 'calculate',
    target: p.target && typeof p.target === 'object' ? p.target : null,
    symbols: Array.isArray(p.symbols) ? p.symbols : [],
    conventions: p.conventions || '',
  };
  if (Array.isArray(p.suggested_done) && p.suggested_done.length > 0) {
    seed.done = p.suggested_done;
  }
  return seed;
}

export function renderSolveLoadingPlaceholder(doc, host) {
  if (!host) return null;
  const d = doc || host.ownerDocument || (typeof document !== 'undefined' ? document : null);
  if (!d || typeof d.createElement !== 'function') {
    host.textContent = 'Loading Solve session…';
    return null;
  }
  const el = d.createElement('div');
  el.className = 'solve-stage-loading';
  el.setAttribute('role', 'status');
  el.textContent = 'Loading Solve session…';
  if (typeof host.replaceChildren === 'function') host.replaceChildren(el);
  else host.textContent = 'Loading Solve session…';
  return el;
}

export function resolveAuthToken(apiMod) {
  const fromApi = typeof apiMod?.getCsrfToken === 'function' ? String(apiMod.getCsrfToken() || '').trim() : '';
  if (fromApi) return fromApi;
  if (typeof document !== 'undefined' && typeof document.querySelector === 'function') {
    const meta = document.querySelector('meta[name="re-search-csrf"]');
    if (meta && typeof meta.content === 'string' && meta.content.trim()) return meta.content.trim();
  }
  try {
    if (typeof window !== 'undefined' && window?.sessionStorage) {
      return String(window.sessionStorage.getItem('re-search-token') || '').trim();
    }
  } catch { /* sessionStorage unavailable */ }
  return '';
}

export async function defaultFetchJson(apiMod, method, path, body) {
  const headers = {};
  const token = resolveAuthToken(apiMod);
  if (token) headers['X-ReSearch-Token'] = token;
  const init = { method, credentials: 'same-origin', headers };
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    init.body = JSON.stringify(body);
  }
  const resp = await fetch(path, init);
  const text = await resp.text();
  let data = null;
  if (text) { try { data = JSON.parse(text); } catch { data = { raw: text }; } }
  if (!resp.ok) {
    const err = new Error((data && (data.error || data.message)) || `HTTP ${resp.status}`);
    err.status = resp.status;
    err.payload = data;
    throw err;
  }
  return data;
}
