// Settings -> Models panel (#settings-models-content): lets users show/hide models per
// connected provider, toggle older versions, reset to newest per family, and refresh lists.
// Zero hardcoded model IDs; zero innerHTML writes.
import * as api from './api.js';
import {
  getCatalogSnapshot,
  isCatalogModelVisible,
  normalizePickerSettings,
  setCatalogSnapshot,
  setPickerSettings,
} from './model_catalog_client.js';

function makeEl(doc, tag, className, text) {
  const node = doc.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function sourceBadgeLabel(source, stale) {
  const s = String(source || '').toLowerCase();
  if (s === 'fallback') return 'offline fallback';
  if (s === 'cache' || stale) return 'cached';
  if (s === 'cli-aliases') return 'cli';
  return 'live';
}

function dispatchModelsUpdated(doc, snap) {
  try {
    if (doc && typeof doc.dispatchEvent === 'function') {
      const detail = { providers: snap.providers, picker_settings: snap.pickerSettings };
      const ev = typeof CustomEvent === 'function'
        ? new CustomEvent('research:models-updated', { detail })
        : { type: 'research:models-updated', detail };
      doc.dispatchEvent(ev);
    }
  } catch { /* non-DOM harness */ }
}

function isInsideHost(hostEl, node) {
  if (!hostEl || !node) return false;
  if (typeof hostEl.contains === 'function') return hostEl.contains(node);
  let cur = node;
  while (cur) {
    if (cur === hostEl) return true;
    cur = cur.parentNode || cur.parentElement || null;
  }
  return false;
}

function captureFocusIdentity(doc, hostEl) {
  const active = doc?.activeElement;
  if (!isInsideHost(hostEl, active)) return null;
  const id = active?.id ? String(active.id) : '';
  const modelKey = typeof active?.getAttribute === 'function' ? String(active.getAttribute('data-model-key') || '') : '';
  return (id || modelKey) ? { id, modelKey } : null;
}

function restoreFocusIdentity(doc, hostEl, identity) {
  if (!identity) return;
  let target = null;
  if (identity.id && typeof hostEl.querySelector === 'function') {
    target = hostEl.querySelector(`#${identity.id}`);
  }
  if (!target && identity.modelKey && typeof hostEl.querySelector === 'function') {
    const safeKey = identity.modelKey.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
    target = hostEl.querySelector(`[data-model-key="${safeKey}"]`);
  }
  if (!target && identity.id && typeof doc?.getElementById === 'function') {
    target = doc.getElementById(identity.id);
  }
  if (target && typeof target.focus === 'function') target.focus();
}

export function renderModelSettings(hostEl, snapshot, handlers = {}) {
  if (!hostEl) return null;
  const doc = hostEl.ownerDocument || (typeof document !== 'undefined' ? document : null);
  if (!doc) return null;
  const focusIdentity = captureFocusIdentity(doc, hostEl);

  const providers = Array.isArray(snapshot?.providers) ? snapshot.providers : [];
  const pickerSettings = normalizePickerSettings(snapshot?.pickerSettings || snapshot?.picker_settings);
  const wrap = makeEl(doc, 'div', 'models-settings-body');

  const intro = makeEl(
    doc,
    'p',
    'models-settings-intro',
    'Choose which models appear in pickers across Chat, Investigate, Solve, and Explore.',
  );
  wrap.append(intro);

  const toolbar = makeEl(doc, 'div', 'models-settings-toolbar');
  const toggleLabel = makeEl(doc, 'label', 'models-toggle-label');
  const showOlderCb = makeEl(doc, 'input', 'models-toggle-checkbox');
  showOlderCb.id = 'models-show-older-toggle';
  showOlderCb.type = 'checkbox';
  showOlderCb.checked = Boolean(pickerSettings.show_older);
  showOlderCb.addEventListener('change', () => handlers.onToggleShowOlder?.(Boolean(showOlderCb.checked)));
  toggleLabel.append(showOlderCb, makeEl(doc, 'span', '', 'Show older versions'));

  const toolbarActions = makeEl(doc, 'div', 'models-toolbar-actions');
  const resetBtn = makeEl(doc, 'button', 'pill-btn sm', 'Reset to newest per family');
  resetBtn.id = 'models-reset-defaults-btn';
  resetBtn.type = 'button';
  resetBtn.addEventListener('click', () => handlers.onResetDefaults?.());

  const refreshBtn = makeEl(doc, 'button', 'pill-btn sm', 'Refresh models');
  refreshBtn.id = 'models-refresh-btn';
  refreshBtn.type = 'button';
  refreshBtn.addEventListener('click', () => handlers.onRefresh?.());

  toolbarActions.append(resetBtn, refreshBtn);
  toolbar.append(toggleLabel, toolbarActions);
  wrap.append(toolbar);

  if (handlers.statusMessage) {
    const status = makeEl(doc, 'p', 'models-settings-status', handlers.statusMessage);
    status.setAttribute('role', 'status');
    wrap.append(status);
  }

  if (providers.length === 0) {
    wrap.append(makeEl(
      doc,
      'p',
      'models-settings-empty',
      'No connected providers yet. Connect a provider under Providers to manage its models.',
    ));
    hostEl.replaceChildren(wrap);
    restoreFocusIdentity(doc, hostEl, focusIdentity);
    return wrap;
  }

  const list = makeEl(doc, 'div', 'models-provider-list');
  for (const group of providers) {
    const card = makeEl(doc, 'section', 'models-provider-card');
    card.setAttribute('data-provider-id', String(group.id));

    const head = makeEl(doc, 'div', 'models-provider-head');
    head.append(
      makeEl(doc, 'h3', 'models-provider-title', group.short_label || group.label || group.id),
      makeEl(doc, 'span', 'badge models-source-badge', sourceBadgeLabel(group.source, group.stale)),
    );
    card.append(head);

    const catalog = Array.isArray(group.catalog) ? group.catalog : [];
    const shown = pickerSettings.show_older
      ? [...catalog].sort((a, b) => Number(b.is_latest !== false) - Number(a.is_latest !== false))
      : catalog.filter((entry) => {
          const key = `${group.id}::${entry.base_id || entry.id}`;
          return entry.is_latest !== false || pickerSettings.enabled[key] === true;
        });
    const hiddenOlderCount = catalog.length - shown.length;

    const checklist = makeEl(doc, 'div', 'models-checklist');
    for (const entry of shown) {
      const key = `${group.id}::${entry.base_id || entry.id}`;
      const row = makeEl(doc, 'label', 'models-item-row');
      const cb = makeEl(doc, 'input', 'models-item-checkbox');
      cb.type = 'checkbox';
      cb.checked = isCatalogModelVisible(group.id, entry, pickerSettings);
      cb.setAttribute('data-model-key', key);
      cb.addEventListener('change', () => handlers.onToggleModel?.(key, Boolean(cb.checked)));

      const main = makeEl(doc, 'span', 'models-item-main');
      main.append(makeEl(doc, 'span', 'models-item-name', entry.label || entry.base_id || entry.id));
      if (entry.version) main.append(makeEl(doc, 'span', 'models-pill', String(entry.version)));
      if (entry.is_latest === false) main.append(makeEl(doc, 'span', 'models-pill models-pill--older', 'older'));

      row.append(cb, main);
      const efforts = Array.isArray(entry.efforts) ? entry.efforts : [];
      if (efforts.length > 0) {
        const effortText = efforts.map((e) => e.label || e.id || 'Default').join(' · ');
        row.append(makeEl(doc, 'span', 'models-efforts-meta', effortText));
      }
      checklist.append(row);
    }
    card.append(checklist);

    if (!pickerSettings.show_older && hiddenOlderCount > 0) {
      card.append(makeEl(
        doc,
        'div',
        'models-hidden-note',
        `${hiddenOlderCount} older version${hiddenOlderCount === 1 ? '' : 's'} hidden`,
      ));
    }
    list.append(card);
  }
  wrap.append(list);
  hostEl.replaceChildren(wrap);
  restoreFocusIdentity(doc, hostEl, focusIdentity);
  return wrap;
}

export function createModelSettingsController(deps = {}) {
  const apiMod = deps.api || api;
  const getDoc = () => deps.document || (typeof document !== 'undefined' ? document : null);
  const getHost = () => deps.hostEl || getDoc()?.getElementById?.('settings-models-content') || null;
  let statusMessage = '';
  let loadSeq = 0;
  let persistSeq = 0;

  async function persistSettings(nextSettings, extra = {}) {
    loadSeq += 1;
    const myPersist = ++persistSeq;
    setPickerSettings(nextSettings);
    const snap = getCatalogSnapshot();
    dispatchModelsUpdated(getDoc(), snap);
    render();
    try {
      const payload = {
        model_picker: {
          show_older: Boolean(nextSettings.show_older),
          enabled: { ...(nextSettings.enabled || {}) },
          ...extra,
        },
      };
      const resp = await apiMod.updateProviderSettings(payload);
      if (myPersist === persistSeq && resp?.model_picker) {
        setPickerSettings(resp.model_picker);
        dispatchModelsUpdated(getDoc(), getCatalogSnapshot());
      }
      if (myPersist === persistSeq) statusMessage = '';
    } catch (err) {
      if (myPersist === persistSeq) statusMessage = `Could not save model preferences: ${err?.message || err}`;
    }
    if (myPersist === persistSeq) render();
  }

  function render() {
    const host = getHost();
    if (!host) return null;
    return renderModelSettings(host, getCatalogSnapshot(), {
      statusMessage,
      onToggleShowOlder: (checked) => {
        const cur = getCatalogSnapshot().pickerSettings;
        void persistSettings({ show_older: checked, enabled: cur.enabled });
      },
      onToggleModel: (key, checked) => {
        const cur = getCatalogSnapshot().pickerSettings;
        void persistSettings({ show_older: cur.show_older, enabled: { ...cur.enabled, [key]: checked } });
      },
      onResetDefaults: () => {
        void persistSettings({ show_older: false, enabled: {} }, { reset: true });
      },
      onRefresh: async () => {
        statusMessage = 'Refreshing models...';
        render();
        await loadModelSettings(true);
      },
    });
  }

  async function loadModelSettings(refresh = false) {
    const seq = ++loadSeq;
    try {
      const data = await apiMod.getModels(refresh);
      if (seq !== loadSeq) return null;
      const snap = setCatalogSnapshot(data);
      statusMessage = refresh ? 'Model lists refreshed.' : '';
      if (refresh) dispatchModelsUpdated(getDoc(), snap);
    } catch (err) {
      if (seq !== loadSeq) return null;
      statusMessage = `Could not load models: ${err?.message || err}`;
    }
    render();
    return getCatalogSnapshot();
  }

  const doc = getDoc();
  if (doc && typeof doc.addEventListener === 'function') {
    doc.addEventListener('research:models-updated', () => { render(); });
  }

  return {
    loadModelSettings,
    render,
    onSettingsTab(tab) {
      if (tab === 'models') {
        render();
        return loadModelSettings(false);
      }
      return null;
    },
  };
}

let defaultController = null;
export function loadModelSettings(refresh = false) {
  if (!defaultController) defaultController = createModelSettingsController();
  return defaultController.loadModelSettings(refresh);
}

if (typeof globalThis !== 'undefined' && typeof document !== 'undefined') {
  defaultController = createModelSettingsController();
  globalThis.__reSearchModelSettings = defaultController;
}
