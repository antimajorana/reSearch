// Secondary smaller floating window for selecting reasoning effort after picking a model
// (and anytime via the compact "Effort: ..." pill next to the model selector).
// Zero hardcoded model IDs; zero innerHTML writes.

const EFFORT_OPTIONS = [
  { id: '', label: 'Default', badge: 'Default', desc: 'Use provider & model default behavior' },
  { id: 'low', label: 'Low', badge: 'Low', desc: 'Fast replies & quick sanity checks' },
  { id: 'medium', label: 'Medium', badge: 'Medium', desc: 'Balanced derivation depth & speed' },
  { id: 'high', label: 'High', badge: 'High', desc: 'Deep multi-step reasoning & proofs' },
  { id: 'xhigh', label: 'Extra High', badge: 'X-High', desc: 'Extended thinking budget' },
  { id: 'max', label: 'Max', badge: 'Max', desc: 'Maximum reasoning depth supported' },
];

const GLOBAL_EFFORT_KEY = 're-search-effort-choice';
const SESSION_EFFORT_KEY = 're-search-effort-by-session';
const MAX_SESSIONS = 200;

let popoverEl = null;
let triggerBtn = null;
let returnFocus = null;
let gridEl = null;
let modelLabelEl = null;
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
    const label = (typeof item === 'object' && item?.label) ? String(item.label) : meta.label;
    return { ...meta, id, label };
  });
}

export function setAllowedEfforts(efforts) {
  if (!Array.isArray(efforts) || efforts.length === 0) {
    allowedEfforts = null;
  } else {
    allowedEfforts = efforts.map((e) => (typeof e === 'string'
      ? { id: normalizeEffort(e), label: '' }
      : { id: normalizeEffort(e?.id), label: String(e?.label || '') }));
    if (!allowedEfforts.some((e) => e.id === currentEffort)) {
      currentEffort = allowedEfforts[0].id;
    }
  }
  renderGrid();
  syncTrigger();
}

export function initEffortPicker(opts = {}) {
  callbacks = opts;
  popoverEl = document.getElementById('effort-popover');
  triggerBtn = document.getElementById('composer-effort-btn');
  gridEl = document.getElementById('effort-options-grid');
  modelLabelEl = document.getElementById('effort-model-label');
  const closeBtn = document.getElementById('effort-close-btn');

  currentEffort = normalizeEffort(readJsonStore(GLOBAL_EFFORT_KEY, ''));

  if (triggerBtn) {
    triggerBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      if (popoverEl && !popoverEl.hidden) closeEffortWindow();
      else openEffortWindow(null);
    });
  }
  if (closeBtn) closeBtn.addEventListener('click', () => closeEffortWindow());

  document.addEventListener('click', (ev) => {
    if (!popoverEl || popoverEl.hidden) return;
    if (popoverEl.contains(ev.target) || (triggerBtn && triggerBtn.contains(ev.target))) return;
    if (ev.target && ev.target.id === 'composer-model') return;
    closeEffortWindow(false);
  });

  renderGrid();
  syncTrigger();
}

export function openEffortWindow(choice = null) {
  if (!popoverEl) return;
  if (popoverEl.hidden) {
    returnFocus = choice ? document.getElementById('composer-model') : document.querySelector('#research-options summary');
  }
  const effective = choice && choice.model
    ? choice
    : (typeof callbacks.getModelChoice === 'function' ? callbacks.getModelChoice() : null);
  if (Array.isArray(effective?.efforts) && effective.efforts.length > 0) {
    setAllowedEfforts(effective.efforts);
  }
  if (modelLabelEl) {
    const label = effective && effective.model
      ? `${effective.provider} · ${effective.label || effective.model}`
      : 'No model selected';
    modelLabelEl.textContent = label;
  }
  renderGrid();
  popoverEl.hidden = false;
  const active = popoverEl.querySelector('.effort-option.is-active') || popoverEl.querySelector('.effort-option');
  if (active) active.focus();
}

export function closeEffortWindow(restoreFocus = true) {
  if (!popoverEl || popoverEl.hidden) return;
  popoverEl.hidden = true;
  if (restoreFocus) returnFocus?.focus();
  returnFocus = null;
}

export function getReasoningEffort() {
  return currentEffort || undefined;
}

export function setReasoningEffort(rawEffort, opts = {}) {
  const norm = normalizeEffort(rawEffort);
  const options = visibleEffortOptions();
  currentEffort = options.some((o) => o.id === norm) ? norm : (options[0]?.id ?? '');
  writeJsonStore(GLOBAL_EFFORT_KEY, currentEffort);
  if (activeSessionId) rememberEffortForSession(activeSessionId, currentEffort);
  renderGrid();
  syncTrigger();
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
    const rawTarget = metaEffort || (remembered !== null ? remembered : globalVal);
    currentEffort = options.some((o) => o.id === rawTarget) ? rawTarget : (options[0]?.id ?? '');
  } else if (!options.some((o) => o.id === currentEffort)) {
    currentEffort = options[0]?.id ?? '';
  }
  renderGrid();
  syncTrigger();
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

function renderGrid() {
  if (!gridEl) return;
  gridEl.replaceChildren();
  for (const opt of visibleEffortOptions()) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `effort-option${currentEffort === opt.id ? ' is-active' : ''}`;
    btn.setAttribute('data-effort', opt.id || 'default');
    btn.setAttribute('aria-pressed', currentEffort === opt.id ? 'true' : 'false');
    const nameEl = document.createElement('span');
    nameEl.className = 'effort-opt-name';
    nameEl.textContent = opt.label;
    const descEl = document.createElement('span');
    descEl.className = 'effort-opt-desc';
    descEl.textContent = opt.desc;
    btn.append(nameEl, descEl);
    btn.addEventListener('click', () => {
      setReasoningEffort(opt.id);
      closeEffortWindow();
    });
    gridEl.appendChild(btn);
  }
}

function syncTrigger() {
  if (!triggerBtn) return;
  const options = visibleEffortOptions();
  const meta = options.find((o) => o.id === currentEffort) || options[0] || EFFORT_OPTIONS[0];
  triggerBtn.textContent = `Effort: ${meta.badge || meta.label}`;
  triggerBtn.setAttribute('data-active', currentEffort ? 'true' : 'false');
}
