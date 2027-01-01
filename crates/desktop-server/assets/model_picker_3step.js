// Shared 3-step model picker (Provider -> Model -> Effort) for Chat, Investigate, Solve, and Explore.
// Zero hardcoded model IDs; zero innerHTML writes; Rule-S8-safe labels.
import {
  getCatalogSnapshot,
  getPickerSettings,
  getVisibleCatalogForProvider,
  matchCatalogEntry,
  normalizeEffortId,
  normalizeProviderGroups,
  resolveWireSelection,
  subscribeCatalog,
} from './model_catalog_client.js';

const CLI_ROUTES = new Set(['claude-cli', 'antigravity', 'codex-cli']);
const REFRESH_ACTION = '__refresh__';
const CONNECT_ACTION = '__connect__';

function makeEl(doc, tag, className, text) {
  const node = doc.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function makeOpt(doc, label, value, selected = false, disabled = false) {
  const opt = makeEl(doc, 'option', '', label);
  opt.value = String(value);
  opt.selected = Boolean(selected);
  opt.disabled = Boolean(disabled);
  return opt;
}

function routeOf(group) {
  if (group && typeof group.route === 'string' && group.route) return group.route;
  return CLI_ROUTES.has(group?.id) ? group.id : 'api';
}

function isGroupAllowed(group, allowCli, routeLock) {
  if (!group) return false;
  const r = routeOf(group);
  if (!allowCli && (CLI_ROUTES.has(group.id) || CLI_ROUTES.has(r))) return false;
  if (routeLock && r !== routeLock) return false;
  return true;
}

function parseKey(raw) {
  const s = String(raw || '');
  const idx = s.indexOf('::');
  if (idx < 0) return { provider: '', model: s };
  return { provider: s.slice(0, idx), model: s.slice(idx + 2) };
}

export function createThreeStepModelPicker(hostOrEls, opts = {}) {
  const isAttached = Boolean(hostOrEls && hostOrEls.providerSelect && hostOrEls.modelSelect && hostOrEls.effortSelect);
  const doc = (isAttached ? hostOrEls.modelSelect.ownerDocument : hostOrEls?.ownerDocument)
    || (typeof document !== 'undefined' ? document : null);
  if (!doc) throw new Error('createThreeStepModelPicker requires a DOM environment');

  const testIdPrefix = opts.testIdPrefix ? String(opts.testIdPrefix) : '';
  const allowEmpty = Boolean(opts.allowEmpty);
  const emptyProvider = Boolean(opts.emptyProvider);
  let allowCli = opts.allowCli !== false;
  const includeActions = Boolean(opts.includeActions);
  let routeLock = opts.routeLock || null;
  const modelValueMode = opts.modelValueMode === 'id' ? 'id' : 'key';
  const onChange = typeof opts.onChange === 'function' ? opts.onChange : null;
  const onAction = typeof opts.onAction === 'function' ? opts.onAction : null;
  const hasExplicitProviders = opts.providers !== undefined;
  const hasExplicitSettings = opts.pickerSettings !== undefined;

  let providers = hasExplicitProviders
    ? normalizeProviderGroups(opts.providers)
    : getCatalogSnapshot().providers;
  let pickerSettings = hasExplicitSettings ? opts.pickerSettings : null;
  let locked = Boolean(opts.disabled);
  let isLoading = Boolean(opts.loading);
  const parseOptEffort = (v) => (v && typeof v.effort === 'string' ? normalizeEffortId(v.effort) : null);
  let selected = {
    provider: String(opts.value?.provider || '').trim(),
    model: String(opts.value?.model || '').trim(),
    effort: parseOptEffort(opts.value),
  };
  let displayProviderId = selected.provider;

  let rootEl = null;
  let providerSelect;
  let modelSelect;
  let effortSelect;

  if (isAttached) {
    ({ providerSelect, modelSelect, effortSelect } = hostOrEls);
    rootEl = providerSelect.parentNode || null;
  } else {
    rootEl = makeEl(doc, 'div', 'model-picker-3step');
    if (testIdPrefix) rootEl.setAttribute('data-testid', `${testIdPrefix}-picker`);
    providerSelect = makeEl(doc, 'select', 'compact-select model-picker-step model-picker-provider');
    modelSelect = makeEl(doc, 'select', 'compact-select model-picker-step model-picker-model');
    effortSelect = makeEl(doc, 'select', 'compact-select model-picker-step model-picker-effort');
    providerSelect.setAttribute('aria-label', opts.providerAriaLabel || 'Provider');
    modelSelect.setAttribute('aria-label', opts.modelAriaLabel || 'Model');
    effortSelect.setAttribute('aria-label', opts.effortAriaLabel || 'Reasoning effort');
    rootEl.append(providerSelect, modelSelect, effortSelect);
    hostOrEls.replaceChildren(rootEl);
  }

  providerSelect.setAttribute('data-picker-step', 'provider');
  modelSelect.setAttribute('data-picker-step', 'model');
  effortSelect.setAttribute('data-picker-step', 'effort');
  if (testIdPrefix) {
    providerSelect.setAttribute('data-testid', `${testIdPrefix}-provider`);
    modelSelect.setAttribute('data-testid', `${testIdPrefix}-select`);
    effortSelect.setAttribute('data-testid', `${testIdPrefix}-effort`);
  }

  const effectiveSettings = () => pickerSettings || getPickerSettings();

  function allowedGroups() {
    const settings = effectiveSettings();
    const out = [];
    for (const g of providers) {
      if (!isGroupAllowed(g, allowCli, routeLock)) continue;
      const savedForGroup = selected.provider === g.id ? selected.model : null;
      const visible = getVisibleCatalogForProvider(g, settings, savedForGroup);
      if (visible.length > 0) out.push({ group: g, visible });
    }
    return out;
  }

  function resolveCurrent(groups) {
    if (selected.provider && selected.model) {
      const hit = groups.find((x) => x.group.id === selected.provider);
      if (hit) {
        const matched = matchCatalogEntry(hit.group, selected.model)
          || (() => {
            const e = hit.visible.find((x) => x.id === selected.model || x.base_id === selected.model);
            return e ? { entry: e, effort: e.default_effort } : null;
          })();
        if (matched) {
          const allowsDefault = (matched.entry.efforts || []).some((e) => e.id === '');
          const keepEffort = selected.effort !== null && selected.effort !== undefined && (selected.effort !== '' || allowsDefault || !matched.effort);
          const eff = keepEffort ? selected.effort : matched.effort;
          const resolved = resolveWireSelection(hit.group, matched.entry, eff);
          return { group: hit.group, entry: matched.entry, resolved };
        }
      }
      if (allowEmpty) {
        return {
          group: { id: selected.provider, label: selected.provider, short_label: selected.provider },
          entry: { id: selected.model, base_id: selected.model, label: selected.model, efforts: [{ id: '', label: 'Default' }], default_effort: '' },
          resolved: { provider: selected.provider, model: selected.model, baseModel: selected.model, label: selected.model, effort: '', efforts: [{ id: '', label: 'Default' }] },
          detached: true,
        };
      }
    }
    if (!allowEmpty && groups.length > 0) {
      const chosenGroup = groups.find((x) => x.group.id === displayProviderId) || groups[0];
      const defEntry = chosenGroup.visible.find((e) => e.default) || chosenGroup.visible[0];
      if (defEntry) {
        const eff = selected.effort && selected.effort !== '' ? selected.effort : undefined;
        const resolved = resolveWireSelection(chosenGroup.group, defEntry, eff);
        selected = { provider: resolved.provider, model: resolved.model, effort: resolved.effort };
        return { group: chosenGroup.group, entry: defEntry, resolved };
      }
    }
    return null;
  }

  function modelOptionValue(groupId, entry) {
    return modelValueMode === 'id' ? String(entry.id) : `${groupId}::${entry.id}`;
  }

  function emitSelection(resolved) {
    if (onChange) onChange({ ...resolved });
  }

  function render() {
    const groups = allowedGroups();
    const current = resolveCurrent(groups);
    if (current) {
      displayProviderId = current.group.id;
    } else if (emptyProvider) {
      displayProviderId = '';
    } else if (!groups.some((x) => x.group.id === displayProviderId)) {
      displayProviderId = groups[0]?.group.id || '';
    }

    const pending = isLoading && groups.length === 0 && !current?.detached;

    // Step 1: Provider select
    providerSelect.replaceChildren();
    if (pending) {
      providerSelect.append(makeOpt(doc, 'Loading models…', '', true, true));
      providerSelect.value = '';
      providerSelect.disabled = true;
    } else if (groups.length === 0 && !current?.detached) {
      providerSelect.append(makeOpt(doc, 'No provider connected', '', true, true));
      if (includeActions) providerSelect.append(makeOpt(doc, 'Open Connect...', CONNECT_ACTION));
      providerSelect.value = '';
      providerSelect.disabled = locked || !includeActions;
    } else {
      if (emptyProvider) {
        providerSelect.append(makeOpt(doc, 'Not selected', '', !current));
      }
      for (const { group } of groups) {
        const label = group.short_label || group.label || group.id;
        providerSelect.append(makeOpt(doc, group.stale ? `${label} (saved)` : label, group.id, group.id === displayProviderId));
      }
      if (current?.detached) {
        const dLabel = current.group.short_label || current.group.label || current.group.id;
        providerSelect.append(makeOpt(doc, `${dLabel} (${isLoading ? 'loading…' : 'unavailable'})`, current.group.id, true));
      }
      if (includeActions) {
        const more = makeEl(doc, 'optgroup');
        more.label = 'More';
        more.setAttribute('label', 'More');
        more.append(
          makeOpt(doc, 'Refresh model lists...', REFRESH_ACTION),
          makeOpt(doc, 'Connect another provider...', CONNECT_ACTION),
        );
        providerSelect.append(more);
      }
      providerSelect.value = displayProviderId;
      providerSelect.disabled = locked;
    }

    // Step 2: Model select (visible models for active provider only)
    modelSelect.replaceChildren();
    const active = groups.find((x) => x.group.id === displayProviderId) || null;
    const hasModels = Boolean(active && active.visible.length > 0);
    modelSelect.classList?.toggle?.('is-empty', groups.length === 0 && !pending);

    if (pending) {
      modelSelect.append(makeOpt(doc, 'Loading models…', '', true, true));
    } else if (allowEmpty) {
      modelSelect.append(makeOpt(doc, 'Not selected', '', !current));
    } else if (!hasModels) {
      modelSelect.append(makeOpt(doc, groups.length ? 'No model for this session' : 'No model connected', '', true, true));
    }

    let selectedVal = '';
    if (active) {
      for (const entry of active.visible) {
        const val = modelOptionValue(active.group.id, entry);
        const isMatch = Boolean(
          current && !current.detached && current.group.id === active.group.id
          && (current.entry.base_id === entry.base_id || current.entry.id === entry.id),
        );
        const opt = makeOpt(doc, entry.label || entry.base_id || entry.id, val, isMatch);
        opt.title = String(entry.id);
        if (isMatch) selectedVal = val;
        modelSelect.append(opt);
      }
    }
    if (current?.detached) {
      const val = modelOptionValue(current.group.id, current.entry);
      const opt = makeOpt(doc, current.entry.label, val, true);
      opt.title = String(current.entry.id);
      modelSelect.append(opt);
      selectedVal = val;
    }
    modelSelect.value = current ? selectedVal : '';
    modelSelect.disabled = locked || pending || (!hasModels && !allowEmpty);

    // Step 3: Effort select (ONLY supported efforts for the active model)
    effortSelect.replaceChildren();
    const efforts = current ? current.resolved.efforts : [{ id: '', label: 'Default' }];
    const activeEffort = current ? current.resolved.effort : '';
    for (const ef of efforts) {
      effortSelect.append(makeOpt(doc, ef.label, ef.id, ef.id === activeEffort));
    }
    effortSelect.value = activeEffort;
    effortSelect.disabled = locked || !current || efforts.length <= 1;
  }

  function handleProviderChange() {
    const val = String(providerSelect.value || '');
    if (val === REFRESH_ACTION || val === CONNECT_ACTION) {
      render();
      if (onAction) onAction(val === REFRESH_ACTION ? 'refresh' : 'connect');
      return;
    }
    if (emptyProvider && !val) {
      selected = { provider: '', model: '', effort: null };
      displayProviderId = '';
      render();
      emitSelection({ provider: '', model: '', baseModel: '', label: '', effort: '', efforts: [] });
      return;
    }
    const groups = allowedGroups();
    const hit = groups.find((x) => x.group.id === val);
    if (!hit) { render(); return; }
    displayProviderId = hit.group.id;
    const defEntry = hit.visible.find((e) => e.default) || hit.visible[0];
    if (!defEntry) { render(); return; }
    const keptEff = selected.effort && selected.effort !== '' ? selected.effort : undefined;
    const resolved = resolveWireSelection(hit.group, defEntry, keptEff);
    selected = { provider: resolved.provider, model: resolved.model, effort: resolved.effort };
    render();
    emitSelection(resolved);
  }

  function handleModelChange() {
    const val = String(modelSelect.value || '');
    if (!val) {
      selected = { provider: '', model: '', effort: null };
      render();
      emitSelection({ provider: '', model: '', baseModel: '', label: '', effort: '', efforts: [] });
      return;
    }
    const groups = allowedGroups();
    let targetGroupId = displayProviderId;
    let targetModelId = val;
    if (modelValueMode === 'key' && val.includes('::')) {
      const parsed = parseKey(val);
      targetGroupId = parsed.provider;
      targetModelId = parsed.model;
    }
    const hit = groups.find((x) => x.group.id === targetGroupId);
    if (!hit) { render(); return; }
    displayProviderId = hit.group.id;
    const matched = matchCatalogEntry(hit.group, targetModelId);
    const entry = matched?.entry || hit.visible.find((e) => e.id === targetModelId || e.base_id === targetModelId);
    if (!entry) { render(); return; }
    const keptEff = selected.effort && selected.effort !== '' ? selected.effort : undefined;
    const resolved = resolveWireSelection(hit.group, entry, keptEff);
    selected = { provider: resolved.provider, model: resolved.model, effort: resolved.effort };
    render();
    emitSelection(resolved);
  }

  function handleEffortChange() {
    const nextEff = normalizeEffortId(effortSelect.value);
    const groups = allowedGroups();
    const current = resolveCurrent(groups);
    if (!current || current.detached) { render(); return; }
    const resolved = resolveWireSelection(current.group, current.entry, nextEff);
    selected = { provider: resolved.provider, model: resolved.model, effort: resolved.effort };
    render();
    emitSelection(resolved);
  }

  providerSelect.addEventListener('change', handleProviderChange);
  modelSelect.addEventListener('change', handleModelChange);
  effortSelect.addEventListener('change', handleEffortChange);

  const shouldSubscribe = opts.autoSubscribe !== undefined ? Boolean(opts.autoSubscribe) : !hasExplicitProviders;
  const unsub = shouldSubscribe
    ? subscribeCatalog((snap) => {
        if (!hasExplicitProviders) providers = snap.providers;
        if (!hasExplicitSettings) pickerSettings = null;
        render();
      })
    : () => {};

  render();

  return {
    element: rootEl,
    providerSelect,
    modelSelect,
    effortSelect,
    getSelection() {
      const current = resolveCurrent(allowedGroups());
      return current ? { ...current.resolved } : { provider: '', model: '', baseModel: '', label: '', effort: '', efforts: [] };
    },
    setValue(next) {
      selected = {
        provider: String(next?.provider || '').trim(),
        model: String(next?.model || '').trim(),
        effort: parseOptEffort(next),
      };
      if (selected.provider) displayProviderId = selected.provider;
      render();
      return this.getSelection();
    },
    setDisabled(flag) {
      locked = Boolean(flag);
      render();
    },
    update(patch = {}) {
      if (patch.providers !== undefined) providers = normalizeProviderGroups(patch.providers);
      if (patch.pickerSettings !== undefined) pickerSettings = patch.pickerSettings;
      if (patch.routeLock !== undefined) routeLock = patch.routeLock;
      if (patch.allowCli !== undefined) allowCli = Boolean(patch.allowCli);
      if (patch.disabled !== undefined) locked = Boolean(patch.disabled);
      if (patch.loading !== undefined) isLoading = Boolean(patch.loading);
      if (patch.value !== undefined) {
        selected = {
          provider: String(patch.value?.provider || '').trim(),
          model: String(patch.value?.model || '').trim(),
          effort: parseOptEffort(patch.value),
        };
        if (selected.provider) displayProviderId = selected.provider;
      }
      render();
    },
    destroy() { unsub(); },
  };
}

export function mountInvestigationSetupPicker(slotEl, bridge = {}) {
  if (!slotEl) return null;
  const doc = slotEl.ownerDocument || (typeof document !== 'undefined' ? document : null);
  if (!doc) return null;
  const wrap = makeEl(doc, 'div', 'investigation-model-field');
  wrap.append(makeEl(doc, 'label', 'investigation-model-label', 'Model & effort'));
  const pickerHost = makeEl(doc, 'div', 'investigation-model-picker-host');
  wrap.append(pickerHost);
  slotEl.replaceChildren(wrap);
  const picker = createThreeStepModelPicker(pickerHost, {
    testIdPrefix: 'investigate-model',
    allowEmpty: false,
    allowCli: true,
    modelValueMode: 'key',
    value: typeof bridge.getChoice === 'function' ? bridge.getChoice() : undefined,
    onChange: (sel) => { if (typeof bridge.setChoice === 'function') bridge.setChoice(sel); },
  });
  return picker;
}
