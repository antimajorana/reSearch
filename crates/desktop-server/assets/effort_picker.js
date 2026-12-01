// Per-session and global reasoning-effort persistence backing the 3-step picker's
// `#composer-effort` control (duplicate `#composer-effort-btn` and `#effort-popover` removed).

const EFFORT_OPTIONS = [
  { id: '', label: 'Default' },
  { id: 'low', label: 'Low' },
  { id: 'medium', label: 'Medium' },
  { id: 'high', label: 'High' },
  { id: 'xhigh', label: 'Extra High' },
  { id: 'max', label: 'Max' },
];

const GLOBAL_EFFORT_KEY = 're-search-effort-choice';
const SESSION_EFFORT_KEY = 're-search-effort-by-session';
const MAX_SESSIONS = 200;

let currentEffort = '';
let allowedEfforts = null;
let activeSessionId = null;
let callbacks = {};

function readJsonStore(key, fallback) {
  try {
    const raw = window.localStorage.getItem(key);
    return raw ? JSON.parse(raw) : fallback;
  } catch {
    return fallback;
  }
}

function writeJsonStore(key, val) {
  try {
    window.localStorage.setItem(key, JSON.stringify(val));
  } catch {
    // Ignore storage unavailability
  }
}

export function normalizeEffort(raw) {
  const v = String(raw || '').trim().toLowerCase();
  if (v === 'low' || v === 'medium' || v === 'high' || v === 'xhigh' || v === 'max') return v;
  return '';
}

function visibleEffortOptions() {
  if (!Array.isArray(allowedEfforts) || allowedEfforts.length === 0) return EFFORT_OPTIONS;
  return allowedEfforts.map((item) => {
    const id = normalizeEffort(typeof item === 'string' ? item : item?.id);
    const meta = EFFORT_OPTIONS.find((o) => o.id === id) || EFFORT_OPTIONS[0];
    return { ...meta, id, label: (typeof item === 'object' && item?.label) ? String(item.label) : meta.label };
  });
}

export function setAllowedEfforts(efforts) {
  if (!Array.isArray(efforts) || efforts.length === 0) {
    allowedEfforts = null;
    return;
  }
  allowedEfforts = efforts.map((e) => (typeof e === 'string'
    ? { id: normalizeEffort(e), label: '' }
    : { id: normalizeEffort(e?.id), label: String(e?.label || '') }));
  if (!allowedEfforts.some((e) => e.id === currentEffort)) {
    currentEffort = allowedEfforts[0].id;
  }
}

export function initEffortPicker(opts = {}) {
  callbacks = opts;
  currentEffort = normalizeEffort(readJsonStore(GLOBAL_EFFORT_KEY, ''));
}

export function closeEffortWindow() {
  // Popover removed; retained as no-op for caller compatibility.
}

export function getReasoningEffort() {
  return currentEffort || undefined;
}

export function setReasoningEffort(rawEffort, opts = {}) {
  const norm = normalizeEffort(rawEffort);
  const options = visibleEffortOptions();
  currentEffort = options.some((o) => o.id === norm) ? norm : (options[0]?.id ?? '');
  if (opts.persist !== false) {
    writeJsonStore(GLOBAL_EFFORT_KEY, currentEffort);
    if (activeSessionId) rememberEffortForSession(activeSessionId, currentEffort);
  }
  if (!opts.silent && typeof callbacks.onEffortChanged === 'function') {
    callbacks.onEffortChanged(currentEffort);
  }
}

export function applySessionEffort(sessionId, sess) {
  activeSessionId = sessionId || null;
  const metaEffort = sess && sess.meta ? normalizeEffort(sess.meta.reasoning_effort) : '';
  const storedMap = readJsonStore(SESSION_EFFORT_KEY, {});
  const remembered = activeSessionId && storedMap[activeSessionId] !== undefined
    ? normalizeEffort(storedMap[activeSessionId])
    : null;
  const globalVal = normalizeEffort(readJsonStore(GLOBAL_EFFORT_KEY, ''));
  const hasExplicit = Boolean(metaEffort) || remembered !== null || Boolean(globalVal);
  const options = visibleEffortOptions();
  if (hasExplicit) {
    const rawTarget = remembered !== null ? remembered : (metaEffort || globalVal);
    currentEffort = options.some((o) => o.id === rawTarget) ? rawTarget : (options[0]?.id ?? '');
  } else if (!options.some((o) => o.id === currentEffort)) {
    currentEffort = options[0]?.id ?? '';
  }
  if (typeof callbacks.onEffortChanged === 'function') {
    callbacks.onEffortChanged(currentEffort);
  }
}

export function rememberEffortForSession(sessionId, effort) {
  if (!sessionId) return;
  const norm = normalizeEffort(effort);
  const map = readJsonStore(SESSION_EFFORT_KEY, {});
  delete map[sessionId];
  map[sessionId] = norm;
  const keys = Object.keys(map);
  for (const k of keys.slice(0, Math.max(0, keys.length - MAX_SESSIONS))) delete map[k];
  writeJsonStore(SESSION_EFFORT_KEY, map);
  writeJsonStore(GLOBAL_EFFORT_KEY, norm);
}
