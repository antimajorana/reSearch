// The composer's unified 3-step model picker (Provider -> Model -> Effort), backed by
// GET /api/models and model_catalog_client.js. Falls back to single-select mode when
// only #composer-model exists (minimal DOM unit tests), hiding route-locked optgroups.
// Zero hardcoded model IDs; zero innerHTML writes.
import * as api from '/assets/api.js';
import {
  GLOBAL_KEY,
  formatShortModelLabel,
  getCatalogSnapshot,
  getPickerSettings,
  getVisibleCatalogForProvider,
  matchCatalogEntry,
  normalizeEffortId,
  notifyCatalogSubscribers,
  resolveWireSelection,
  setCatalogSnapshot,
  subscribeCatalog,
} from '/assets/model_catalog_client.js';
import { createThreeStepModelPicker, mountInvestigationSetupPicker } from '/assets/model_picker_3step.js';

export { GLOBAL_KEY, formatShortModelLabel };

const CONNECT_VALUE = '__connect__';
const REFRESH_VALUE = '__refresh__';
const PLACEHOLDER_VALUE = '__none__';
const CLI_ROUTE_ID = 'claude-cli';
const AGY_ROUTE_ID = 'antigravity';
const CODEX_ROUTE_ID = 'codex-cli';
const LEDGER_ROUTES = { 'claude-code-cli': CLI_ROUTE_ID, antigravity: AGY_ROUTE_ID, 'codex-cli': CODEX_ROUTE_ID };
const SESSION_KEY = 're-search-model-by-session';
const KNOWN_MODELS_KEY = 're-search-known-models';
const MAX_REMEMBERED_SESSIONS = 200;

let providerEl = null;
let selectEl = null;
let effortEl = null;
let noteEl = null;
let threeStep = null;
let invSetupPicker = null;
let callbacks = {};
let groups = [];
let loadedAt = 0;
let ttlMs = 10 * 60 * 1000;
let choice = null; // { provider, model, effort? }
let currentEffort = '';
let sessionId = null;
let sessionRouteNote = '';
let loading = null;
let modelsAttempted = false;
let loadRevision = 0;
let connectBtn = null;
let newModelKeys = new Set();
let pollTimer = null;
let routeLock = null;
let pendingPreferred = null;
let unsubCatalog = null;
let suppressCatalogSync = false;

function routeOf(g) {
  if (g && typeof g.route === 'string' && g.route) return g.route;
  return g?.id === CLI_ROUTE_ID || g?.id === AGY_ROUTE_ID || g?.id === CODEX_ROUTE_ID ? g.id : 'api';
}

function allowed(g) {
  if (!g || !routeLock) return true;
  return routeOf(g) === routeLock;
}

function readStore(key, fallback) {
  try {
    const raw = window.localStorage.getItem(key);
    return raw ? JSON.parse(raw) : fallback;
  } catch { return fallback; }
}

function writeStore(key, value) {
  try { window.localStorage.setItem(key, JSON.stringify(value)); } catch { /* ignore */ }
}

function validChoice(c) {
  if (!c || typeof c.provider !== 'string' || typeof c.model !== 'string') return null;
  const p = c.provider.trim(), m = c.model.trim();
  if (!p || !m) return null;
  return { provider: p, model: m, ...(typeof c.effort === 'string' ? { effort: normalizeEffortId(c.effort) } : {}) };
}

function findModel(c) {
  if (!c) return null;
  const settings = getPickerSettings();
  for (const g of groups) {
    if (g.id !== c.provider || !allowed(g)) continue;
    const matched = matchCatalogEntry(g, c.model);
    if (matched) {
      const allowsDefault = (matched.entry.efforts || []).some((e) => e.id === '');
      const keepEffort = c.effort !== undefined && c.effort !== null && (c.effort !== '' || allowsDefault || !matched.effort);
      const resolved = resolveWireSelection(g, matched.entry, keepEffort ? c.effort : matched.effort);
      return { group: g, entry: matched.entry, resolved };
    }
    const vis = getVisibleCatalogForProvider(g, settings, c.model);
    const entry = vis.find((e) => e.id === c.model || e.base_id === c.model);
    if (entry) {
      const allowsDefault = (entry.efforts || []).some((e) => e.id === '');
      const keepEffort = c.effort !== undefined && c.effort !== null && (c.effort !== '' || allowsDefault || !entry.default_effort);
      const resolved = resolveWireSelection(g, entry, keepEffort ? c.effort : entry.default_effort);
      return { group: g, entry, resolved };
    }
    for (const m of g.models || []) {
      if (m.id === c.model) {
        return { group: g, entry: { id: m.id, base_id: m.id, label: m.label || m.id, efforts: [{ id: '', label: 'Default' }], default_effort: '' }, resolved: { provider: g.id, model: m.id, baseModel: m.id, label: m.label || m.id, effort: '', efforts: [{ id: '', label: 'Default' }] } };
      }
    }
  }
  return null;
}

function firstDefault() {
  const settings = getPickerSettings();
  for (const g of groups.filter(allowed)) {
    const visible = getVisibleCatalogForProvider(g, settings, null);
    const entry = visible.find((x) => x.default) || visible[0];
    if (entry) {
      const resolved = resolveWireSelection(g, entry, undefined);
      return { provider: g.id, model: resolved.model, effort: resolved.effort };
    }
    const models = g.models || [];
    const m = models.find((x) => x.default) || models[0];
    if (m) return { provider: g.id, model: m.id, effort: '' };
  }
  return null;
}

function syncEffortCallbacks(found) {
  if (!found) return;
  currentEffort = found.resolved.effort;
  if (typeof callbacks.onEffortSync === 'function') {
    callbacks.onEffortSync(found.resolved.effort, found.resolved.efforts);
  }
}

function applyUserSelection(sel, { notifySelect = true } = {}) {
  if (!sel || !sel.provider || !sel.model) return;
  choice = { provider: sel.provider, model: sel.model, effort: normalizeEffortId(sel.effort) };
  currentEffort = choice.effort;
  writeStore(GLOBAL_KEY, { provider: choice.provider, model: choice.model, effort: choice.effort });
  if (threeStep) threeStep.setValue(choice);
  if (invSetupPicker) invSetupPicker.setValue(choice);
  updateNote();
  const found = findModel(choice);
  if (found) syncEffortCallbacks(found);
  if (notifySelect && typeof callbacks.onModelSelected === 'function') {
    callbacks.onModelSelected({
      provider: choice.provider,
      model: choice.model,
      label: sel.label || found?.resolved?.label || choice.model,
      effort: currentEffort,
      efforts: sel.efforts || found?.resolved?.efforts || [],
    });
  }
}

export function initModelPicker(opts = {}) {
  callbacks = opts;
  providerEl = document.getElementById('composer-provider');
  selectEl = document.getElementById('composer-model');
  effortEl = document.getElementById('composer-effort');
  noteEl = document.getElementById('composer-route-note');
  connectBtn = document.getElementById('composer-connect');
  if (connectBtn) connectBtn.addEventListener('click', openConnect);
  if (!selectEl) return;

  const maybeReload = () => { if (Date.now() - loadedAt > ttlMs) loadModels(false); };
  for (const el of [providerEl, selectEl, effortEl]) {
    if (!el) continue;
    el.addEventListener('focus', maybeReload);
    el.addEventListener('mousedown', maybeReload);
  }
  window.addEventListener('focus', () => { if (Date.now() - loadedAt > ttlMs) loadModels(true); });
  document.addEventListener('visibilitychange', () => { if (!document.hidden && Date.now() - loadedAt > ttlMs) loadModels(true); });
  if (!pollTimer) {
    pollTimer = setInterval(() => {
      if (!document.hidden && loadedAt > 0 && Date.now() - loadedAt >= ttlMs) loadModels(true);
    }, 60_000);
    pollTimer.unref?.();
  }

  if (providerEl && effortEl) {
    threeStep = createThreeStepModelPicker(
      { providerSelect: providerEl, modelSelect: selectEl, effortSelect: effortEl },
      {
        allowEmpty: false,
        allowCli: true,
        includeActions: true,
        routeLock,
        modelValueMode: 'id',
        autoSubscribe: false,
        onChange: (sel) => applyUserSelection(sel, { notifySelect: true }),
        onAction: (action) => {
          if (action === 'connect') openConnect();
          else if (action === 'refresh') loadModels(true).then(() => notify('Model lists refreshed from connected providers.'));
        },
      },
    );
  } else {
    threeStep = null;
    selectEl.addEventListener('change', () => {
      const value = selectEl.value;
      if (value === CONNECT_VALUE) { render(); openConnect(); return; }
      if (value === REFRESH_VALUE) { render(); loadModels(true).then(() => notify('Model lists refreshed from connected providers.')); return; }
      const [gi, mi] = value.split(':').map((n) => Number.parseInt(n, 10));
      const g = groups[gi];
      const m = g && g.models ? g.models[mi] : null;
      if (!m || !allowed(g)) { render(); return; }
      applyUserSelection({ provider: g.id, model: m.id, label: m.label || m.id, effort: currentEffort }, { notifySelect: true });
    });
  }

  if (unsubCatalog) unsubCatalog();
  unsubCatalog = subscribeCatalog((snap) => {
    if (suppressCatalogSync) return;
    groups = snap.providers;
    const pref = groups.length > 0 ? pendingPreferred : null;
    if (groups.length > 0) pendingPreferred = null;
    pickChoice(pref);
    render();
  });

  render();
}

function detectNewlyDiscoveredModels(fetchedGroups) {
  const known = readStore(KNOWN_MODELS_KEY, {});
  const nextKnown = { ...known };
  const announcements = [];
  for (const g of fetchedGroups || []) {
    const models = Array.isArray(g.models) ? g.models : [];
    if (!g.id || models.length === 0) continue;
    const prevList = Array.isArray(known[g.id]) ? known[g.id] : null;
    const ids = models.map((m) => String(m.id || '')).filter(Boolean);
    if (prevList) {
      const prevSet = new Set(prevList);
      const added = ids.filter((id) => !prevSet.has(id));
      for (const id of added) newModelKeys.add(`${g.id}::${id}`);
      if (added.length > 0 && !g.stale) {
        const preview = added.slice(0, 2).join(', ') + (added.length > 2 ? ` (+${added.length - 2} more)` : '');
        announcements.push(`${g.label || g.id}: ${preview}`);
      }
    }
    nextKnown[g.id] = Array.from(new Set([...(prevList || []), ...ids])).slice(-200);
  }
  writeStore(KNOWN_MODELS_KEY, nextKnown);
  if (announcements.length > 0) notify(`New models available — ${announcements.join('; ')}`);
}

export function loadModels(refresh = false) {
  if (loading && !refresh) return loading;
  const revision = ++loadRevision;
  loading = (async () => {
    const first = loadedAt === 0;
    let updatedCatalog = false;
    try {
      const data = await api.getModels(refresh);
      if (revision !== loadRevision) return;
      const snap = setCatalogSnapshot(data, { notify: false });
      updatedCatalog = true;
      groups = snap.providers;
      ttlMs = snap.ttlMs;
      loadedAt = snap.loadedAt;
      detectNewlyDiscoveredModels(groups);
      for (const g of groups.filter((x) => x.error && (first || refresh))) {
        const shown = g.source === 'fallback' ? 'a built-in list' : 'the last list';
        notify(`${g.label}: could not fetch the model list (${g.error}); showing ${shown}.`);
      }
    } catch (err) {
      if (revision === loadRevision) notify(`Could not load models: ${err.message}`);
    } finally {
      if (revision === loadRevision) {
        loading = null;
        modelsAttempted = true;
      }
    }
    if (revision !== loadRevision) return;
    const pref = groups.length > 0 ? pendingPreferred : null;
    if (groups.length > 0) pendingPreferred = null;
    pickChoice(pref);
    render();
    if (updatedCatalog) {
      suppressCatalogSync = true;
      try { notifyCatalogSubscribers(); } finally { suppressCatalogSync = false; }
    }
    try {
      if (typeof document !== 'undefined' && typeof document.dispatchEvent === 'function' && typeof CustomEvent === 'function') {
        const snap = getCatalogSnapshot();
        document.dispatchEvent(new CustomEvent('research:models-updated', { detail: { providers: groups, picker_settings: snap.pickerSettings } }));
      }
    } catch { /* non-DOM test harness */ }
  })();
  return loading;
}

function openConnect() {
  if (typeof callbacks.onOpenConnect === 'function') callbacks.onOpenConnect();
}

function lockOf(sess) {
  const events = Array.isArray(sess && sess.events) ? sess.events : [];
  const started = events.some((e) => e && (e.kind === 'session.start' || e.kind === 'session.resume'))
    || (Array.isArray(sess && sess.messages) && sess.messages.length > 0);
  if (!started) return null;
  return LEDGER_ROUTES[sess.route] || 'api';
}

export function applySession(id, sess) {
  sessionId = id || null;
  routeLock = lockOf(sess);
  const meta = (sess && sess.meta) || {};
  const metaEffort = typeof meta.reasoning_effort === 'string' && meta.reasoning_effort.trim()
    ? normalizeEffortId(meta.reasoning_effort)
    : undefined;
  const remembered = sessionId ? validChoice(readStore(SESSION_KEY, {})[sessionId]) : null;
  if (remembered && remembered.effort === undefined && metaEffort !== undefined
    && remembered.provider === String(meta.default_provider || '')
    && remembered.model === String(meta.default_model || '')) {
    remembered.effort = metaEffort;
  }
  const used = Array.isArray(sess && sess.messages) && sess.messages.length > 0;
  const fromMeta = (used || Boolean(meta.route)) && meta.default_provider && meta.default_model
    ? {
        provider: String(meta.default_provider),
        model: String(meta.default_model),
        ...(metaEffort !== undefined ? { effort: metaEffort } : {}),
      }
    : null;
  const routeGroup = meta.route ? groups.find((g) => g.id === meta.route) : null;
  const isAgy = routeLock === AGY_ROUTE_ID || meta.route === AGY_ROUTE_ID || (sess && sess.route === AGY_ROUTE_ID);
  sessionRouteNote = routeGroup && routeGroup.session_note
    ? String(routeGroup.session_note)
    : (isAgy ? String((sess && sess.route_label) || (meta && meta.route_label) || '') : '');
  const onRoute = (c) => (c && (!meta.route || c.provider === meta.route) ? c : null);
  const preferred = onRoute(remembered) || onRoute(fromMeta) || remembered || fromMeta;
  pendingPreferred = groups.length === 0 ? preferred : null;
  pickChoice(preferred);
  render();
}

function pickChoice(preferred) {
  const candidates = [validChoice(preferred), choice, validChoice(readStore(GLOBAL_KEY, null))];
  for (const cand of candidates) {
    const found = findModel(cand);
    if (found) {
      choice = { provider: found.resolved.provider, model: found.resolved.model, effort: found.resolved.effort };
      syncEffortCallbacks(found);
      return;
    }
  }
  const def = firstDefault();
  choice = def;
  const found = findModel(choice);
  if (found) syncEffortCallbacks(found);
}

export function setComposerEffort(effort) {
  currentEffort = normalizeEffortId(effort);
  const found = choice ? findModel({ ...choice, effort: currentEffort }) : null;
  if (found) {
    choice = { provider: found.resolved.provider, model: found.resolved.model, effort: found.resolved.effort };
    currentEffort = choice.effort;
    writeStore(GLOBAL_KEY, { provider: choice.provider, model: choice.model, effort: choice.effort });
    syncEffortCallbacks(found);
    if (threeStep) threeStep.setValue(choice);
    if (invSetupPicker) invSetupPicker.setValue(choice);
    updateNote();
  }
}

export function getModelChoice() {
  const found = choice ? findModel(choice) : null;
  return found ? { provider: found.resolved.provider, model: found.resolved.model } : null;
}

export function getConnectedModelGroups() {
  return groups.map((g) => ({ ...g, models: Array.isArray(g.models) ? [...g.models] : [], catalog: Array.isArray(g.catalog) ? [...g.catalog] : [] }));
}

export function noModelReason() {
  if (getModelChoice() || !routeLock) return null;
  if (!groups.some((g) => (g.models || []).length > 0 || (g.catalog || []).length > 0)) return null;
  if (routeLock === CLI_ROUTE_ID) {
    return 'This session runs on your Claude subscription (Claude Code), which is not available right now. Start a new session to use another model.';
  }
  if (routeLock === AGY_ROUTE_ID) {
    return 'This session uses the Antigravity CLI. Check its availability under Settings → Providers, or start a new session to use another model.';
  }
  if (routeLock === CODEX_ROUTE_ID) {
    return 'This session uses the Codex CLI. Check its availability under Settings → Providers, or start a new session to use another model.';
  }
  return "This session runs in re:Search's own loop (an API provider or your ChatGPT plan), and none is connected right now. Start a new session to use a subscription CLI.";
}

export function rememberForSession(id, c) {
  if (!id || !c) return;
  const eff = typeof c.effort === 'string' ? normalizeEffortId(c.effort) : currentEffort;
  const map = readStore(SESSION_KEY, {});
  delete map[id];
  map[id] = { provider: c.provider, model: c.model, ...(typeof eff === 'string' ? { effort: eff } : {}) };
  const keys = Object.keys(map);
  for (const k of keys.slice(0, Math.max(0, keys.length - MAX_REMEMBERED_SESSIONS))) delete map[k];
  writeStore(SESSION_KEY, map);
  writeStore(GLOBAL_KEY, map[id]);
}

function makeOption(label, value) {
  const opt = document.createElement('option');
  opt.textContent = String(label);
  opt.value = String(value);
  return opt;
}

function render() {
  if (!selectEl) return;
  const hasModels = groups.some((g) => (g.catalog || g.models || []).length > 0);
  const pending = !modelsAttempted && groups.length === 0;
  if (connectBtn) connectBtn.hidden = hasModels || pending;
  if (threeStep) {
    threeStep.update({ providers: groups, routeLock, loading: pending, value: choice || { provider: '', model: '', effort: '' } });
    if (invSetupPicker) invSetupPicker.update({ providers: groups, routeLock, loading: pending, value: choice || { provider: '', model: '', effort: '' } });
    updateNote();
    return;
  }
  selectEl.replaceChildren();
  const current = findModel(choice);
  if (!hasModels || !current) {
    const label = pending ? 'Loading models…' : (hasModels ? 'No model for this session' : 'No model connected');
    const placeholder = makeOption(label, PLACEHOLDER_VALUE);
    placeholder.disabled = true;
    placeholder.selected = true;
    selectEl.append(placeholder);
  }
  selectEl.classList.toggle('is-empty', !hasModels && !pending);
  groups.forEach((g, gi) => {
    const models = g.models || [];
    const usable = allowed(g);
    if (!usable || models.length === 0) return;
    const og = document.createElement('optgroup');
    const name = String(g.label || g.id);
    og.label = g.stale ? `${name} (saved list)` : name;
    og.setAttribute?.('label', og.label);
    models.forEach((m, mi) => {
      const isNew = newModelKeys.has(`${g.id}::${m.id}`);
      const shortName = formatShortModelLabel(m.label || m.id, m.id, name, g.id);
      const opt = makeOption(`${shortName}${isNew ? ' ✦ New' : ''}`, `${gi}:${mi}`);
      opt.title = String(m.id);
      if (current && current.group === g && current.resolved.model === m.id) opt.selected = true;
      og.append(opt);
    });
    selectEl.append(og);
  });
  const more = document.createElement('optgroup');
  more.label = 'More';
  more.setAttribute?.('label', 'More');
  if (hasModels) more.append(makeOption('Refresh model lists...', REFRESH_VALUE));
  more.append(makeOption(hasModels ? 'Connect another provider...' : 'Open Connect...', CONNECT_VALUE));
  selectEl.append(more);
  if (!current) selectEl.value = PLACEHOLDER_VALUE;
  updateNote();
}

function updateNote() {
  const current = findModel(choice);
  const route = current ? routeOf(current.group) : routeLock;
  const cli = route === CLI_ROUTE_ID || route === AGY_ROUTE_ID || route === CODEX_ROUTE_ID;
  for (const id of ['review-mode-options', 'review-agent-options']) {
    const controls = document.getElementById(id);
    if (controls) controls.hidden = cli;
  }
  const reviewNote = document.getElementById('cli-review-note');
  if (reviewNote) reviewNote.hidden = !cli;
  if (!noteEl) return;
  const note = (current && current.group.session_note) || sessionRouteNote;
  noteEl.textContent = note ? String(note) : '';
  noteEl.hidden = !note;
}

function notify(msg) {
  if (typeof callbacks.onNotify === 'function') callbacks.onNotify(msg);
}

if (typeof globalThis !== 'undefined') {
  globalThis.__reSearchModelPicker = {
    getModelChoice,
    setComposerEffort,
    mountInvestigationSetupPicker(slotEl) {
      if (invSetupPicker) { invSetupPicker.destroy(); invSetupPicker = null; }
      invSetupPicker = mountInvestigationSetupPicker(slotEl, {
        getChoice: () => choice || undefined,
        setChoice: (sel) => applyUserSelection(sel, { notifySelect: false }),
      });
      if (invSetupPicker) invSetupPicker.update({ providers: groups, routeLock, loading: !modelsAttempted && groups.length === 0, value: choice || { provider: '', model: '', effort: '' } });
      return invSetupPicker;
    },
    syncInvestigationSetupPicker(locked) {
      invSetupPicker?.setDisabled?.(locked);
    },
  };
}
