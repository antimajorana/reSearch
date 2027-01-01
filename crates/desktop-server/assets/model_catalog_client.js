// Shared client model catalogue & picker preference store.
// Consumes server-curated `catalog` metadata from GET /api/models, or synthesizes an
// equivalent catalog generically when mocks supply only flat `models` lists.
// Zero hardcoded model IDs; zero innerHTML writes.

export const GLOBAL_KEY = 're-search-model-choice';

const EFFORT_ORDER = Object.freeze(['', 'low', 'medium', 'high', 'xhigh', 'max']);
const EFFORT_LABELS = Object.freeze({ '': 'Default', low: 'Low', medium: 'Medium', high: 'High', xhigh: 'Extra High', max: 'Max' });
const EFFORT_SUFFIX_RE = /-(low|medium|high|xhigh|max)$/i;
const EFFORT_LABEL_TAIL_RE = /\s*(?:\((?:low|medium|high|extra\s*high|x-?high|max)\)|[·—-]\s*(?:low|medium|high|extra\s*high|x-?high|max))$/i;
const PARAM_SIZE_RE = /^\d+(?:\.\d+)?[bm]$/i;
const DATE_TOKEN_RE = /^(?:19|20)\d{6}$/;
const SHORT_DATE_RE = /^(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])$/;
const CLI_PROVIDERS = new Set(['claude-cli', 'antigravity', 'codex-cli']);

let store = { providers: [], pickerSettings: { show_older: false, enabled: {} }, loadedAt: 0, ttlMs: 10 * 60 * 1000 };
const listeners = new Set();

export function normalizeEffortId(raw) {
  const v = String(raw || '').trim().toLowerCase();
  return (v === 'low' || v === 'medium' || v === 'high' || v === 'xhigh' || v === 'max') ? v : '';
}

export function effortLabelFor(id) {
  return EFFORT_LABELS[normalizeEffortId(id)] || 'Default';
}

export function normalizeEfforts(raw) {
  const seen = new Set();
  const list = [];
  for (const item of Array.isArray(raw) ? raw : []) {
    const id = typeof item === 'string' ? normalizeEffortId(item) : normalizeEffortId(item?.id ?? item?.value ?? '');
    if (seen.has(id)) continue;
    seen.add(id);
    const label = typeof item === 'object' && item?.label ? String(item.label).trim() : effortLabelFor(id);
    list.push({ id, label: label || effortLabelFor(id) });
  }
  if (list.length === 0) return [{ id: '', label: 'Default' }];
  list.sort((a, b) => EFFORT_ORDER.indexOf(a.id) - EFFORT_ORDER.indexOf(b.id));
  return list;
}

export function normalizePickerSettings(raw) {
  const enabled = {};
  if (raw && typeof raw.enabled === 'object' && raw.enabled !== null) {
    for (const [k, v] of Object.entries(raw.enabled)) if (typeof v === 'boolean' && k) enabled[String(k)] = v;
  }
  return { show_older: Boolean(raw?.show_older), enabled };
}

export function deriveShortProviderLabel(label, id) {
  const raw = String(label || id || '').trim();
  return raw ? (raw.split(/\s*(?:\(|·)/)[0].trim() || raw) : String(id || 'Provider');
}

export function formatShortModelLabel(rawLabel, modelId, providerLabel = '', providerId = '') {
  const fallback = String(modelId || rawLabel || '').trim();
  let text = String(rawLabel || modelId || '').trim();
  if (!text) return fallback;
  if (/^models\//i.test(text)) text = text.slice(7).trim();
  const tokens = new Set();
  const push = (v) => { const s = String(v || '').trim(); if (s) tokens.add(s); };
  push(providerLabel);
  const base = String(providerLabel || '').split(/\s*(?:\(|·)/)[0].trim();
  push(base);
  if (/\s+api$/i.test(base)) push(base.replace(/\s+api$/i, '').trim());
  push(providerId);
  const ordered = [...tokens].sort((a, b) => b.length - a.length);
  for (const tok of ordered) {
    const esc = tok.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const stripped = text.replace(new RegExp(`^${esc}(?:\\s*(?:/|:|·|—)\\s*|\\s+-\\s+)`, 'i'), '').trim();
    if (stripped && stripped !== text) { text = stripped; break; }
  }
  for (const tok of ordered) {
    const esc = tok.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const stripped = text.replace(new RegExp(`(?:\\s*\\(${esc}\\)|\\s*(?:·|—|/)\\s*${esc}|\\s+-\\s+${esc})$`, 'i'), '').trim();
    if (stripped && stripped !== text) { text = stripped; break; }
  }
  return text || fallback;
}

function parseYmdTriplet(y, m, d) {
  if (!/^(?:19|20)\d{2}$/.test(y) || !/^(?:0?[1-9]|1[0-2])$/.test(m) || !/^(?:0?[1-9]|[12]\d|3[01])$/.test(d)) return 0;
  return Number.parseInt(y, 10) * 10000 + Number.parseInt(m, 10) * 100 + Number.parseInt(d, 10);
}

function parseMmddPair(m, d) {
  if (!/^(?:0[1-9]|1[0-2])$/.test(m) || !/^(?:0[1-9]|[12]\d|3[01])$/.test(d)) return 0;
  return Number.parseInt(m, 10) * 100 + Number.parseInt(d, 10);
}

export function extractFamilyAndVersion(rawId) {
  const clean = String(rawId || '').trim().replace(/^models\//i, '');
  const rawParts = clean.split(/[-_\s/:]+/).filter(Boolean);
  const parts = [];
  let dateScore = 0;
  let isLatestAlias = false;
  let isPrerelease = false;
  for (let i = 0; i < rawParts.length; i += 1) {
    const low = rawParts[i].toLowerCase();
    if (i + 2 < rawParts.length) {
      const ymd = parseYmdTriplet(rawParts[i], rawParts[i + 1], rawParts[i + 2]);
      if (ymd) { dateScore = Math.max(dateScore, ymd); i += 2; continue; }
    }
    if (DATE_TOKEN_RE.test(low)) { dateScore = Math.max(dateScore, Number.parseInt(low, 10)); continue; }
    if (low === 'latest') { isLatestAlias = true; continue; }
    if (i > 0 && (low === 'preview' || low === 'exp' || low === 'beta' || low === 'alpha')) {
      isPrerelease = true;
      if (i + 2 < rawParts.length) {
        const mmdd = parseMmddPair(rawParts[i + 1], rawParts[i + 2]);
        if (mmdd) { dateScore = Math.max(dateScore, mmdd); i += 2; continue; }
      }
      if (i + 1 < rawParts.length && rawParts[i + 1].length === 4) {
        const mmdd = parseMmddPair(rawParts[i + 1].slice(0, 2), rawParts[i + 1].slice(2));
        if (mmdd) { dateScore = Math.max(dateScore, mmdd); i += 1; continue; }
      }
      if (i + 1 === rawParts.length) continue;
    }
    if (i >= 2 && i + 1 === rawParts.length && /^\d{3}$/.test(low)) {
      dateScore = Math.max(dateScore, Number.parseInt(low, 10));
      continue;
    }
    parts.push(low);
  }
  const familyTokens = [];
  let versionTuple = [];
  for (let i = 0; i < parts.length; i += 1) {
    const low = parts[i];
    if (PARAM_SIZE_RE.test(low) || versionTuple.length > 0) { familyTokens.push(low); continue; }
    const dotted = low.match(/^v?(\d+(?:\.\d+)+)$/);
    if (dotted) { versionTuple = dotted[1].split('.').map((n) => Number.parseInt(n, 10)); continue; }
    const alphaDotted = low.match(/^([a-z]+?)(\d+(?:\.\d+)+)$/);
    if (alphaDotted) {
      familyTokens.push(alphaDotted[1]);
      versionTuple = alphaDotted[2].split('.').map((n) => Number.parseInt(n, 10));
      continue;
    }
    const letterNum = low.match(/^o(\d{1,2})$/);
    if (letterNum) { familyTokens.push('o'); versionTuple = [Number.parseInt(letterNum[1], 10)]; continue; }
    const vNum = low.match(/^v(\d{1,2})$/);
    if (vNum) { versionTuple = [Number.parseInt(vNum[1], 10)]; continue; }
    if (/^\d{1,2}$/.test(low)) {
      const nums = [Number.parseInt(low, 10)];
      while (i + 1 < parts.length && /^\d{1,2}$/.test(parts[i + 1]) && !SHORT_DATE_RE.test(parts[i + 1])) {
        nums.push(Number.parseInt(parts[++i], 10));
      }
      versionTuple = nums;
      continue;
    }
    familyTokens.push(low);
  }
  const family = familyTokens.join('-') || clean.toLowerCase();
  return {
    family, version: versionTuple.length ? versionTuple.join('.') : null,
    versionTuple, dateScore, isLatestAlias, isPrerelease,
  };
}

export function compareVersionTuples(a, b) {
  const aa = Array.isArray(a) ? a : [];
  const bb = Array.isArray(b) ? b : [];
  for (let i = 0; i < Math.max(aa.length, bb.length); i += 1) {
    if ((aa[i] ?? 0) !== (bb[i] ?? 0)) return (aa[i] ?? 0) - (bb[i] ?? 0);
  }
  return 0;
}

function normalizeServerEntry(entry, providerId, providerLabel) {
  const id = String(entry?.id || entry?.base_id || '').trim();
  if (!id) return null;
  const baseId = String(entry?.base_id || id).trim();
  const parsed = extractFamilyAndVersion(baseId);
  const efforts = normalizeEfforts(entry?.efforts);
  const effortModels = entry?.effort_models && typeof entry.effort_models === 'object' ? { ...entry.effort_models } : null;
  const rawDef = normalizeEffortId(entry?.default_effort ?? '');
  const defaultEffort = efforts.some((e) => e.id === rawDef) ? rawDef : (efforts[0]?.id ?? '');
  return {
    id, base_id: baseId, provider: providerId,
    label: formatShortModelLabel(entry?.label || baseId, id, providerLabel, providerId),
    family: String(entry?.family || parsed.family),
    version: entry?.version !== undefined ? entry.version : parsed.version,
    is_latest: entry?.is_latest !== false, default: Boolean(entry?.default),
    default_effort: defaultEffort, efforts, effort_models: effortModels,
  };
}

function synthesizeCatalog(models, providerId, providerLabel) {
  const byBase = new Map();
  const order = [];
  for (const m of Array.isArray(models) ? models : []) {
    if (!m || typeof m !== 'object') continue;
    const rawId = String(m.id || m.model || '').trim();
    if (!rawId) continue;
    if (m.efforts || m.effort_models || m.base_id || m.is_latest !== undefined) {
      const norm = normalizeServerEntry({ ...m, id: rawId }, providerId, providerLabel);
      if (norm && !byBase.has(norm.base_id)) { byBase.set(norm.base_id, { entry: norm, explicit: m.is_latest !== undefined }); order.push(norm.base_id); }
      continue;
    }
    const sm = rawId.match(EFFORT_SUFFIX_RE);
    const eff = sm ? sm[1].toLowerCase() : '';
    const baseId = sm ? rawId.slice(0, sm.index) : rawId;
    let shortLabel = formatShortModelLabel(m.label || rawId, rawId, providerLabel, providerId);
    if (sm) shortLabel = shortLabel.replace(EFFORT_LABEL_TAIL_RE, '').trim() || baseId;
    let b = byBase.get(baseId);
    if (!b) {
      b = { baseId, label: shortLabel, defaultId: rawId, defaultFlag: Boolean(m.default), defaultEffort: eff, effortModels: sm ? {} : null, efforts: [] };
      byBase.set(baseId, b); order.push(baseId);
    }
    if (sm) {
      b.effortModels = b.effortModels || {};
      b.effortModels[eff] = rawId;
      if (!b.efforts.some((e) => e.id === eff)) b.efforts.push({ id: eff, label: effortLabelFor(eff) });
      if (m.default) { b.defaultFlag = true; b.defaultEffort = eff; b.defaultId = rawId; }
    } else if (m.default) { b.defaultFlag = true; b.defaultId = rawId; }
  }
  const entries = order.map((key) => {
    const b = byBase.get(key);
    if (b.entry) return { ...b.entry, _explicit: b.explicit, _parsed: extractFamilyAndVersion(b.entry.base_id) };
    const parsed = extractFamilyAndVersion(b.baseId);
    const hasMap = Boolean(b.effortModels && Object.keys(b.effortModels).length > 0);
    const efforts = hasMap ? normalizeEfforts(b.efforts) : [{ id: '', label: 'Default' }];
    const defaultEffort = !hasMap ? '' : (b.defaultFlag && b.effortModels[b.defaultEffort] ? b.defaultEffort : (b.effortModels.medium ? 'medium' : (efforts[0]?.id ?? '')));
    const wireId = hasMap && defaultEffort && b.effortModels[defaultEffort] ? b.effortModels[defaultEffort] : b.defaultId;
    return {
      id: wireId, base_id: b.baseId, provider: providerId, label: b.label, family: parsed.family, version: parsed.version,
      is_latest: true, default: b.defaultFlag, default_effort: defaultEffort, efforts, effort_models: hasMap ? b.effortModels : null,
      _explicit: false, _parsed: parsed,
    };
  });
  const compareParsedRank = (a, b) => {
    const hv = (a.versionTuple.length > 0 ? 1 : 0) - (b.versionTuple.length > 0 ? 1 : 0);
    if (hv !== 0) return hv;
    const vc = compareVersionTuples(a.versionTuple, b.versionTuple);
    if (vc !== 0) return vc;
    const pr = (a.isPrerelease ? 0 : 1) - (b.isPrerelease ? 0 : 1);
    if (pr !== 0) return pr;
    const la = (a.isLatestAlias ? 1 : 0) - (b.isLatestAlias ? 1 : 0);
    if (la !== 0) return la;
    const ud = (a.dateScore === 0 ? 1 : 0) - (b.dateScore === 0 ? 1 : 0);
    if (ud !== 0) return ud;
    return (a.dateScore || 0) - (b.dateScore || 0);
  };
  const bestByFamily = new Map();
  for (const e of entries) {
    if (e._explicit) continue;
    const cur = bestByFamily.get(e.family);
    if (!cur || compareParsedRank(e._parsed, cur) > 0) {
      bestByFamily.set(e.family, e._parsed);
    }
  }
  return entries.map(({ _explicit, _parsed, ...clean }) => {
    let isLatest = clean.is_latest;
    if (!_explicit) {
      const best = bestByFamily.get(clean.family);
      if (best) isLatest = compareParsedRank(_parsed, best) >= 0;
    }
    return { ...clean, is_latest: isLatest };
  });
}

export function normalizeProviderGroups(raw) {
  const list = Array.isArray(raw) ? raw : (Array.isArray(raw?.providers) ? raw.providers : []);
  if (list.length === 0) return [];
  const isGroups = list.some((x) => x && typeof x === 'object' && (Array.isArray(x.catalog) || Array.isArray(x.models)));
  if (!isGroups) {
    const grouped = new Map();
    for (const item of list) {
      const pid = String(item?.provider || '').trim(), mid = String(item?.model || item?.id || '').trim();
      if (!pid || !mid) continue;
      let g = grouped.get(pid);
      if (!g) {
        const label = String(item.providerLabel || pid).trim();
        g = {
          id: pid, label, short_label: String(item.shortLabel || deriveShortProviderLabel(label, pid)),
          kind: CLI_PROVIDERS.has(pid) ? 'subscription' : 'api-key',
          route: String(item.route || (CLI_PROVIDERS.has(pid) ? pid : 'api')),
          session_note: String(item.sessionNote || ''), source: 'live', stale: false, error: null, models: [],
        };
        grouped.set(pid, g);
      }
      g.models.push({
        id: mid, base_id: item.baseId || undefined, provider: pid, label: String(item.label || mid),
        family: item.family, version: item.version, is_latest: item.isLatest, default: Boolean(item.default),
        default_effort: item.defaultEffort, efforts: item.efforts, effort_models: item.effortModels,
      });
    }
    return [...grouped.values()].map((g) => ({ ...g, catalog: synthesizeCatalog(g.models, g.id, g.label) }));
  }
  return list.filter((g) => g && typeof g === 'object' && g.id).map((g) => {
    const pid = String(g.id).trim(), label = String(g.label || pid).trim();
    const models = Array.isArray(g.models) ? g.models : [];
    const catalog = Array.isArray(g.catalog) && g.catalog.length > 0
      ? g.catalog.map((e) => normalizeServerEntry(e, pid, label)).filter(Boolean)
      : synthesizeCatalog(models, pid, label);
    return {
      id: pid, label, short_label: String(g.short_label || deriveShortProviderLabel(label, pid)).trim(),
      kind: String(g.kind || (CLI_PROVIDERS.has(pid) ? 'subscription' : 'api-key')),
      route: String(g.route || (CLI_PROVIDERS.has(pid) ? pid : 'api')).trim(),
      session_note: String(g.session_note || ''), source: String(g.source || 'live'),
      stale: Boolean(g.stale), error: g.error ?? null, models: models.map((m) => ({ ...m })), catalog,
    };
  });
}

export function isCatalogModelVisible(providerId, entry, pickerSettings) {
  if (!providerId || !entry) return false;
  const key = `${providerId}::${entry.base_id || entry.id}`;
  if (typeof pickerSettings?.enabled?.[key] === 'boolean') return pickerSettings.enabled[key];
  return Boolean(entry.is_latest !== false || pickerSettings?.show_older);
}

export function matchCatalogEntry(group, wireModelId) {
  const target = String(wireModelId || '').trim();
  if (!group || !target) return null;
  const catalog = group.catalog || [];
  for (const entry of catalog) {
    if (entry.effort_models && typeof entry.effort_models === 'object') {
      for (const [eff, slug] of Object.entries(entry.effort_models)) {
        if (String(slug) === target) return { entry, effort: normalizeEffortId(eff) };
      }
    }
    if (entry.id === target || entry.base_id === target) return { entry, effort: normalizeEffortId(entry.default_effort) };
  }
  const m = target.match(EFFORT_SUFFIX_RE);
  if (m) {
    const base = target.slice(0, m.index);
    const suffixEff = normalizeEffortId(m[1]);
    for (const entry of catalog) {
      if (entry.id === base || entry.base_id === base) {
        const supported = Array.isArray(entry.efforts) ? entry.efforts.map(normalizeEffortId) : [];
        const hasVariant = Boolean(entry.effort_models?.[suffixEff]) || supported.includes(suffixEff);
        return { entry, effort: hasVariant ? suffixEff : (normalizeEffortId(entry.default_effort) || suffixEff) };
      }
    }
  }
  return null;
}

export function getVisibleCatalogForProvider(group, pickerSettings, savedModelId = null) {
  if (!group) return [];
  const visible = (group.catalog || []).filter((e) => isCatalogModelVisible(group.id, e, pickerSettings));
  const saved = String(savedModelId || '').trim();
  if (saved && !visible.some((e) => e.id === saved || e.base_id === saved || (e.effort_models && Object.values(e.effort_models).includes(saved)))) {
    const matched = matchCatalogEntry(group, saved);
    visible.push(matched ? matched.entry : {
      id: saved, base_id: saved, provider: group.id, label: formatShortModelLabel(saved, saved, group.label, group.id),
      family: saved, version: null, is_latest: true, default: false, default_effort: '',
      efforts: [{ id: '', label: 'Default' }], effort_models: null,
    });
  }
  return visible;
}

export function resolveWireSelection(group, entry, effort) {
  if (!group || !entry) return { provider: '', model: '', baseModel: '', label: '', effort: '', efforts: [] };
  const efforts = normalizeEfforts(entry.efforts);
  const defaultEff = normalizeEffortId(entry.default_effort);
  const hasExplicit = effort !== undefined && effort !== null;
  const requested = normalizeEffortId(effort);
  const validEffort = (hasExplicit && efforts.some((e) => e.id === requested) && (requested !== '' || effort === '' || defaultEff === ''))
    ? requested
    : (efforts.some((e) => e.id === defaultEff) ? defaultEff : (efforts[0]?.id ?? ''));
  const wireId = entry.effort_models && validEffort && entry.effort_models[validEffort]
    ? String(entry.effort_models[validEffort]) : String(entry.id);
  return { provider: group.id, model: wireId, baseModel: String(entry.base_id || entry.id), label: String(entry.label || entry.base_id || entry.id), effort: validEffort, efforts };
}

function emitCatalogUpdate() {
  const snap = getCatalogSnapshot();
  for (const fn of [...listeners]) { try { fn(snap); } catch { /* isolate */ } }
}

export function notifyCatalogSubscribers() {
  emitCatalogUpdate();
}

export function setCatalogSnapshot(raw, opts = {}) {
  const providers = normalizeProviderGroups(raw);
  const pickerSettings = raw && typeof raw === 'object' && !Array.isArray(raw) && raw.picker_settings
    ? normalizePickerSettings(raw.picker_settings)
    : (opts.pickerSettings ? normalizePickerSettings(opts.pickerSettings) : store.pickerSettings);
  const ttlS = Number(raw?.cache_ttl_s);
  store = { providers, pickerSettings, loadedAt: Date.now(), ttlMs: Number.isFinite(ttlS) && ttlS > 0 ? ttlS * 1000 : store.ttlMs };
  if (opts.notify !== false) emitCatalogUpdate();
  return getCatalogSnapshot();
}

export function getCatalogSnapshot() {
  return { providers: store.providers, pickerSettings: getPickerSettings(), loadedAt: store.loadedAt, ttlMs: store.ttlMs };
}

export function setPickerSettings(next, opts = {}) {
  store = { ...store, pickerSettings: normalizePickerSettings(next) };
  if (opts.notify !== false) emitCatalogUpdate();
  return getPickerSettings();
}

export function getPickerSettings() {
  return { show_older: Boolean(store.pickerSettings.show_older), enabled: { ...(store.pickerSettings.enabled || {}) } };
}

export function subscribeCatalog(fn) {
  if (typeof fn !== 'function') return () => {};
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

export function resetCatalogStore() {
  store = { providers: [], pickerSettings: { show_older: false, enabled: {} }, loadedAt: 0, ttlMs: 10 * 60 * 1000 };
}
