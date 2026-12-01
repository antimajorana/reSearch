// Comprehensive tests for unified 3-step model selection (Provider -> Model -> Effort),
// family grouping & newest-per-family default, Antigravity slug collapsing & effort resolution,
// wire-honest per-model efforts across all providers, Solve signed-in provider parity, and
// Settings -> Models checkbox + "Show older versions" persistence + live refresh.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { createExploreSessionController } from '../assets/idea.js';
import { renderIdeaSetupCard } from '../assets/idea_setup.js';
import {
  extractFamilyAndVersion,
  getCatalogSnapshot,
  getVisibleCatalogForProvider,
  normalizeProviderGroups,
  setCatalogSnapshot,
  setPickerSettings,
} from '../assets/model_catalog_client.js';
import { createThreeStepModelPicker } from '../assets/model_picker_3step.js';
import { createModelSettingsController } from '../assets/model_settings.js';
import { createSolveSetupView } from '../assets/solve_setup.js';
import { applySolveViewToState, buildSetupSubmission, createInitialSolveState } from '../assets/solve_state.js';
import { normalizeConnectedModels } from '../assets/mode_stages.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(__dirname, '..', 'assets');

function makeDom() {
  let innerHtmlWrites = 0;
  const byId = new Map();
  const docListeners = new Map();
  const winListeners = new Map();
  const storage = new Map();

  const makeEl = (tag = 'div') => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const el = {
      tagName: String(tag).toUpperCase(),
      id: '',
      ownerDocument: null,
      parentNode: null,
      children: [],
      options: [],
      style: {},
      dataset: {},
      type: '',
      value: '',
      title: '',
      hidden: false,
      disabled: false,
      checked: false,
      selected: false,
      rows: 0,
      open: false,
      get firstChild() { return this.children[0] || null; },
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        toggle: (c, f) => {
          const on = f === undefined ? !classes.has(c) : Boolean(f);
          if (on) classes.add(c); else classes.delete(c);
          return on;
        },
        contains: (c) => classes.has(c),
      },
      get textContent() { return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text; },
      set textContent(v) { this.children = []; text = String(v ?? ''); },
      set innerHTML(_v) { innerHtmlWrites += 1; },
      setAttribute(k, v) { attrs.set(String(k), String(v)); if (k === 'id') { this.id = String(v); byId.set(this.id, this); } },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      removeAttribute(k) { attrs.delete(String(k)); },
      append(...nodes) {
        for (const n of nodes) {
          if (n && typeof n === 'object') { n.parentNode = this; }
          this.children.push(n);
          if (this.tagName === 'SELECT' && n?.tagName === 'OPTION') {
            this.options.push(n);
            if (n.selected) this.value = n.value;
          }
        }
      },
      appendChild(n) { this.append(n); return n; },
      replaceChildren(...nodes) { this.children = []; this.options = []; text = ''; this.append(...nodes); },
      addEventListener(type, fn) { if (!listeners.has(type)) listeners.set(type, []); listeners.get(type).push(fn); },
      dispatch(type, ev = {}) { for (const fn of listeners.get(type) || []) fn({ target: this, preventDefault() {}, stopPropagation() {}, ...ev }); },
      contains(node) {
        let cur = node;
        while (cur) { if (cur === this) return true; cur = cur.parentNode; }
        return false;
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const attr = sel.match(/^([a-zA-Z0-9_-]+)?\[([^=\]]+)(?:="?([^"\]]*)"?)?\]$/);
        const match = (n) => {
          if (!n?.tagName) return false;
          if (sel.startsWith('#')) return n.id === sel.slice(1);
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          if (attr) return (!attr[1] || n.tagName === attr[1].toUpperCase()) && (attr[3] === undefined ? n.getAttribute(attr[2]) !== null : n.getAttribute(attr[2]) === attr[3]);
          return n.tagName === sel.toUpperCase();
        };
        const visit = (n) => { for (const c of n.children || []) { if (match(c)) out.push(c); visit(c); } };
        visit(this);
        return out;
      },
    };
    return el;
  };

  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const prevInterval = globalThis.setInterval;
  const doc = {
    hidden: false,
    createElement: (t) => { const n = makeEl(t); n.ownerDocument = doc; return n; },
    createElementNS: (_ns, t) => { const n = makeEl(t); n.ownerDocument = doc; return n; },
    createTextNode: (t) => { const n = makeEl('#text'); n.textContent = String(t ?? ''); n.ownerDocument = doc; return n; },
    getElementById: (id) => byId.get(id) || null,
    addEventListener: (t, fn) => { if (!docListeners.has(t)) docListeners.set(t, []); docListeners.get(t).push(fn); },
    removeEventListener: (t, fn) => { if (docListeners.has(t)) docListeners.set(t, docListeners.get(t).filter((f) => f !== fn)); },
    dispatchEvent: (ev) => { for (const fn of [...(docListeners.get(ev?.type) || [])]) fn(ev); },
  };
  const win = {
    localStorage: {
      getItem: (k) => (storage.has(k) ? storage.get(k) : null),
      setItem: (k, v) => { storage.set(k, String(v)); },
    },
    addEventListener: (t, fn) => { if (!winListeners.has(t)) winListeners.set(t, []); winListeners.get(t).push(fn); },
    removeEventListener: () => {},
  };
  globalThis.document = doc;
  globalThis.window = win;
  globalThis.setInterval = () => ({ unref() {} });

  return {
    doc,
    byId,
    makeEl: (t) => { const n = makeEl(t); n.ownerDocument = doc; return n; },
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() { globalThis.document = prevDoc; globalThis.window = prevWin; globalThis.setInterval = prevInterval; },
  };
}

function buildServerCatalogFixture() {
  return {
    cache_ttl_s: 600,
    picker_settings: { show_older: false, enabled: {} },
    providers: [
      {
        id: 'chatgpt',
        label: 'ChatGPT',
        short_label: 'ChatGPT',
        route: 'api',
        catalog: [
          {
            id: 'gpt-6.2-astra', base_id: 'gpt-6.2-astra', label: 'Astra 6.2', family: 'astra', version: '6.2', is_latest: true, default: true, default_effort: '',
            efforts: [{ id: '', label: 'Default' }, { id: 'low', label: 'Low' }, { id: 'medium', label: 'Medium' }, { id: 'high', label: 'High' }, { id: 'xhigh', label: 'Extra High' }],
          },
          { id: 'gpt-6.1-astra', base_id: 'gpt-6.1-astra', label: 'Astra 6.1', family: 'astra', version: '6.1', is_latest: false, default_effort: '', efforts: [{ id: '', label: 'Default' }, { id: 'low', label: 'Low' }, { id: 'medium', label: 'Medium' }, { id: 'high', label: 'High' }, { id: 'xhigh', label: 'Extra High' }] },
          { id: 'gpt-6.2-sol', base_id: 'gpt-6.2-sol', label: 'Sol 6.2', family: 'sol', version: '6.2', is_latest: true, default_effort: '', efforts: [{ id: '', label: 'Default' }, { id: 'high', label: 'High' }, { id: 'xhigh', label: 'Extra High' }] },
          { id: 'gpt-6.1-terra', base_id: 'gpt-6.1-terra', label: 'Terra 6.1', family: 'terra', version: '6.1', is_latest: true, default_effort: '', efforts: [{ id: '', label: 'Default' }, { id: 'low', label: 'Low' }, { id: 'high', label: 'High' }] },
          { id: 'gpt-4o', base_id: 'gpt-4o', label: 'GPT-4o', family: 'gpt-4o', version: null, is_latest: true, default_effort: '', efforts: [{ id: '', label: 'Default' }] },
        ],
      },
      {
        id: 'claude-cli',
        label: 'Claude Code',
        short_label: 'Claude Code',
        route: 'claude-cli',
        catalog: [
          { id: 'claude-fable-5-2', base_id: 'claude-fable-5-2', label: 'Fable 5.2', family: 'claude-fable', version: '5.2', is_latest: true, default_effort: '', efforts: [{ id: '', label: 'Default' }, { id: 'low', label: 'Low' }, { id: 'medium', label: 'Medium' }, { id: 'high', label: 'High' }, { id: 'xhigh', label: 'Extra High' }, { id: 'max', label: 'Max' }] },
          { id: 'claude-opus-5-5', base_id: 'claude-opus-5-5', label: 'Opus 5.5', family: 'claude-opus', version: '5.5', is_latest: true, default_effort: '', efforts: [{ id: '', label: 'Default' }, { id: 'high', label: 'High' }, { id: 'max', label: 'Max' }] },
          { id: 'claude-sonnet-5-5', base_id: 'claude-sonnet-5-5', label: 'Sonnet 5.5', family: 'claude-sonnet', version: '5.5', is_latest: true, default: true, default_effort: '', efforts: [{ id: '', label: 'Default' }, { id: 'low', label: 'Low' }, { id: 'medium', label: 'Medium' }, { id: 'high', label: 'High' }, { id: 'xhigh', label: 'Extra High' }, { id: 'max', label: 'Max' }] },
          { id: 'claude-sonnet-4-6', base_id: 'claude-sonnet-4-6', label: 'Sonnet 4.6', family: 'claude-sonnet', version: '4.6', is_latest: false, default_effort: '', efforts: [{ id: '', label: 'Default' }, { id: 'low', label: 'Low' }, { id: 'high', label: 'High' }, { id: 'max', label: 'Max' }] },
          { id: 'claude-haiku-4-5', base_id: 'claude-haiku-4-5', label: 'Haiku 4.5', family: 'claude-haiku', version: '4.5', is_latest: true, default_effort: '', efforts: [{ id: '', label: 'Default' }, { id: 'low', label: 'Low' }, { id: 'medium', label: 'Medium' }, { id: 'high', label: 'High' }] },
        ],
      },
      {
        id: 'antigravity',
        label: 'Antigravity (Google)',
        short_label: 'Antigravity',
        route: 'antigravity',
        models: [
          { id: 'gemini-4-carbon-low', label: 'Gemini 4 Carbon (Low)' },
          { id: 'gemini-4-carbon-high', label: 'Gemini 4 Carbon (High)' },
          { id: 'gemini-4-neon-medium', label: 'Gemini 4 Neon (Medium)' },
          { id: 'gemini-4-neon-high', label: 'Gemini 4 Neon (High)' },
          { id: 'gemini-4-neon-xhigh', label: 'Gemini 4 Neon (Extra High)' },
          { id: 'gemini-4-hydrogen-medium', label: 'Gemini 4 Hydrogen (Medium)' },
          { id: 'gemini-3.8-flash-medium', label: 'Gemini 3.8 Flash (Medium)', default: true },
        ],
      },
      {
        id: 'ollama',
        label: 'Ollama',
        short_label: 'Ollama',
        route: 'api',
        catalog: [{ id: 'qwen2.5:14b', base_id: 'qwen2.5:14b', label: 'qwen2.5:14b', family: 'qwen2.5', version: '2.5', is_latest: true, default: true, default_effort: '', efforts: [{ id: '', label: 'Default' }] }],
      },
    ],
  };
}

test('zero hardcoded model IDs live in crates/desktop-server/assets/*.js', () => {
  const forbidden = /\b(?:gpt-[\d.]|claude-(?:\d|sonnet|opus|haiku|fable)|gemini-[\d.]|o[134]-mini|qwen\d|llama\d|astra|terra|fable)\b/i;
  for (const name of fs.readdirSync(assetsDir).filter((f) => f.endsWith('.js'))) {
    const src = fs.readFileSync(path.join(assetsDir, name), 'utf8');
    const m = src.match(forbidden);
    assert.equal(m, null, `unexpected hardcoded model id in ${name}: ${m?.[0]}`);
  }
});

test('family filtering, Antigravity effort-slug resolution, and per-model effort capabilities work across shared 3-step pickers', () => {
  const dom = makeDom();
  try {
    const data = buildServerCatalogFixture();
    setCatalogSnapshot(data);
    const groups = normalizeProviderGroups(data.providers);

    // ChatGPT hides Astra 6.1 by default, keeping newest per family + GPT-4o.
    const gpt = groups.find((g) => g.id === 'chatgpt');
    assert.deepEqual(
      getVisibleCatalogForProvider(gpt, getCatalogSnapshot().pickerSettings).map((e) => e.label),
      ['Astra 6.2', 'Sol 6.2', 'Terra 6.1', 'GPT-4o'],
    );

    // Antigravity fallback synthesizes collapsed effort slugs -> Carbon/Neon/Hydrogen/3.8 Flash.
    const agy = groups.find((g) => g.id === 'antigravity');
    const agyVis = getVisibleCatalogForProvider(agy, getCatalogSnapshot().pickerSettings);
    assert.deepEqual(agyVis.map((e) => e.label), ['Gemini 4 Carbon', 'Gemini 4 Neon', 'Gemini 4 Hydrogen', 'Gemini 3.8 Flash']);

    const host = dom.makeEl('div');
    const changes = [];
    const picker = createThreeStepModelPicker(host, {
      testIdPrefix: 'shared',
      providers: groups,
      modelValueMode: 'id',
      onChange: (sel) => changes.push(sel),
    });

    // Switch Step 1 -> ChatGPT, Step 2 -> GPT-4o -> Step 3 only exposes Default and disables Step 3.
    const provSel = host.querySelector('[data-testid="shared-provider"]');
    const modelSel = host.querySelector('[data-testid="shared-select"]');
    const effSel = host.querySelector('[data-testid="shared-effort"]');
    provSel.value = 'chatgpt';
    provSel.dispatch('change');
    modelSel.value = 'gpt-4o';
    modelSel.dispatch('change');
    assert.deepEqual(effSel.querySelectorAll('option').map((o) => o.value), ['']);
    assert.equal(effSel.disabled, true);

    // Switch Step 2 -> Astra 6.2 -> ChatGPT reasoning efforts exclude 'max'.
    modelSel.value = 'gpt-6.2-astra';
    modelSel.dispatch('change');
    assert.deepEqual(effSel.querySelectorAll('option').map((o) => o.value), ['', 'low', 'medium', 'high', 'xhigh']);
    assert.equal(effSel.disabled, false);

    // Switch Step 1 -> Antigravity, Step 2 -> Gemini 4 Neon, Step 3 -> Extra High resolves exact wire slug!
    provSel.value = 'antigravity';
    provSel.dispatch('change');
    modelSel.value = 'gemini-4-neon-medium';
    modelSel.dispatch('change');
    assert.deepEqual(effSel.querySelectorAll('option').map((o) => o.value), ['medium', 'high', 'xhigh']);
    effSel.value = 'xhigh';
    effSel.dispatch('change');
    assert.equal(picker.getSelection().model, 'gemini-4-neon-xhigh');
    assert.equal(changes.at(-1).model, 'gemini-4-neon-xhigh');
    assert.equal(changes.at(-1).effort, 'xhigh');

    // Detached selection in allowEmpty mode keeps Step 1 consistent with "(unavailable)" until changed.
    const emptyPickerHost = dom.makeEl('div');
    createThreeStepModelPicker(emptyPickerHost, {
      testIdPrefix: 'detached',
      allowEmpty: true,
      providers: groups.filter((g) => g.id !== 'antigravity'),
      value: { provider: 'antigravity', model: 'gemini-4-neon-xhigh' },
    });
    const detachedProv = emptyPickerHost.querySelector('[data-testid="detached-provider"]');
    assert.ok(detachedProv.querySelectorAll('option').some((o) => o.value === 'antigravity' && o.textContent.includes('(unavailable)')));
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('all 4 modes (Chat, Investigate, Solve, Explore) share the 3-step picker and Solve shows all signed-in providers', async () => {
  const dom = makeDom();
  try {
    const data = buildServerCatalogFixture();
    setCatalogSnapshot(data);

    // 1. Chat composer + Investigate setup share model_picker.js -> 3-step controls
    const mpSrc = fs.readFileSync(path.join(assetsDir, 'model_picker.js'), 'utf8');
    const catalogUrl = pathToFileURL(path.join(assetsDir, 'model_catalog_client.js')).href;
    const stepUrl = pathToFileURL(path.join(assetsDir, 'model_picker_3step.js')).href;
    globalThis.__unifiedApiFixture = async () => data;
    const mpCode = mpSrc
      .replace("import * as api from '/assets/api.js';", 'const api = { getModels: globalThis.__unifiedApiFixture };')
      .replaceAll("'/assets/model_catalog_client.js'", `'${catalogUrl}'`)
      .replaceAll("'/assets/model_picker_3step.js'", `'${stepUrl}'`);
    const mpMod = await import(`data:text/javascript;base64,${Buffer.from(mpCode).toString('base64')}`);

    const cProv = dom.makeEl('select'); cProv.setAttribute('id', 'composer-provider');
    const cModel = dom.makeEl('select'); cModel.setAttribute('id', 'composer-model');
    const cEff = dom.makeEl('select'); cEff.setAttribute('id', 'composer-effort');
    const invSlot = dom.makeEl('div');
    mpMod.initModelPicker({});
    await mpMod.loadModels(true);
    globalThis.__reSearchModelPicker.mountInvestigationSetupPicker(invSlot);

    assert.deepEqual(cProv.querySelectorAll('option').map((o) => o.value), ['chatgpt', 'claude-cli', 'antigravity', 'ollama', '__refresh__', '__connect__']);
    assert.ok(invSlot.querySelector('[data-testid="investigate-model-provider"]'));
    assert.ok(invSlot.querySelector('[data-testid="investigate-model-select"]'));
    assert.ok(invSlot.querySelector('[data-testid="investigate-model-effort"]'));
    delete globalThis.__unifiedApiFixture;

    // 2. Solve shows ChatGPT, Claude Code, Antigravity, Ollama in BOTH Solver and Verifier.
    const solveHost = dom.makeEl('div');
    const connectedModels = normalizeConnectedModels(data.providers);
    const solveView = createSolveSetupView(solveHost, { initial: { modelConnected: true, connectedModels } });
    assert.deepEqual(
      solveHost.querySelector('[data-testid="solve-solver-provider"]').querySelectorAll('option').map((o) => o.value),
      ['', 'chatgpt', 'claude-cli', 'antigravity', 'ollama'],
    );
    assert.deepEqual(
      solveHost.querySelector('[data-testid="solve-verifier-provider"]').querySelectorAll('option').map((o) => o.value),
      ['chatgpt', 'claude-cli', 'antigravity', 'ollama'],
    );
    const solverProv = solveHost.querySelector('[data-testid="solve-solver-provider"]');
    solverProv.value = 'claude-cli';
    solverProv.dispatch('change');
    const solverEff = solveHost.querySelector('[data-testid="solve-solver-effort"]');
    assert.ok(solverEff.querySelectorAll('option').some((o) => o.value === 'max'));
    solverEff.value = 'max';
    solverEff.dispatch('change');
    assert.deepEqual(solveView.getState().solver, { provider: 'claude-cli', model: 'claude-sonnet-5-5' });
    assert.equal(solveView.getState().solverEffort, 'max');

    const verifierProv = solveHost.querySelector('[data-testid="solve-verifier-provider"]');
    verifierProv.value = 'antigravity';
    verifierProv.dispatch('change');
    assert.equal(solveView.getState().verifier.provider, 'antigravity');
    assert.ok(String(solveView.getState().verifier.model || '').length > 0);

    // 3. Explore setup + Explore session share 3-step picker and wire chosen model & effort.
    const exploreSetupHost = dom.makeEl('div');
    const expSetup = renderIdeaSetupCard(exploreSetupHost, { hasModel: true, providers: data.providers });
    const expProv = exploreSetupHost.querySelector('[data-testid="explore-model-provider"]');
    expProv.value = 'claude-cli';
    expProv.dispatch('change');
    assert.equal(expSetup.getState().selectedModel.provider, 'claude-cli');

    const expSessionHost = dom.makeEl('div');
    const postedOps = [];
    const expCtrl = createExploreSessionController(expSessionHost, {
      hasModel: true,
      providers: data.providers,
      modelChoice: { provider: 'claude-cli', model: 'claude-sonnet-5-5', effort: 'xhigh' },
      postIdeaOp: async (_sid, op, payload) => { postedOps.push({ op, payload }); return {}; },
    });
    expCtrl.setSessionView('s-exp-u', { statement: { rev: 1, text: 'Test idea' }, candidates: [], where_i_looked: { providers: [] }, stages: [] }, true);
    const expSessEff = expSessionHost.querySelector('[data-testid="explore-session-model-effort"]');
    assert.equal(expSessEff.value, 'xhigh');
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('Settings > Models checkboxes and Show older versions persist and immediately update Solve & catalog', async () => {
  const dom = makeDom();
  try {
    const data = buildServerCatalogFixture();
    setCatalogSnapshot(data);

    const settingsHost = dom.makeEl('div');
    const savedPatches = [];
    const ctrl = createModelSettingsController({
      document: dom.doc,
      hostEl: settingsHost,
      api: {
        getModels: async () => data,
        updateProviderSettings: async (patch) => {
          savedPatches.push(patch);
          return { model_picker: patch.model_picker };
        },
      },
    });

    const solveHost = dom.makeEl('div');
    const connectedModels = normalizeConnectedModels(data.providers);
    const solveView = createSolveSetupView(solveHost, {
      initial: { modelConnected: true, connectedModels, solver: { provider: 'chatgpt', model: 'gpt-6.2-astra' } },
    });
    dom.doc.addEventListener('research:models-updated', (ev) => {
      solveView.applyView({ connected_models: normalizeConnectedModels(ev.detail) });
    });

    ctrl.render();
    // Initially Astra 6.1 and Sonnet 4.6 are hidden as older versions.
    assert.equal(settingsHost.querySelector('[data-model-key="chatgpt::gpt-6.1-astra"]'), null);
    assert.ok(!solveHost.querySelector('[data-testid="solve-solver-select"]').querySelectorAll('option').some((o) => o.value === 'chatgpt::gpt-6.1-astra'));

    // Toggle "Show older versions" ON -> persists and immediately exposes Astra 6.1 in Solve!
    const olderToggle = settingsHost.querySelector('#models-show-older-toggle');
    olderToggle.checked = true;
    olderToggle.dispatch('change');
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(savedPatches.at(-1).model_picker.show_older, true);
    assert.ok(settingsHost.querySelector('[data-model-key="chatgpt::gpt-6.1-astra"]'));
    assert.ok(solveHost.querySelector('[data-testid="solve-solver-select"]').querySelectorAll('option').some((o) => o.value === 'chatgpt::gpt-6.1-astra'));

    // Uncheck Terra 6.1 -> persists enabled["chatgpt::gpt-6.1-terra"] = false and hides Terra 6.1 from picker!
    const terraCb = settingsHost.querySelector('[data-model-key="chatgpt::gpt-6.1-terra"]');
    terraCb.checked = false;
    terraCb.dispatch('change');
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(savedPatches.at(-1).model_picker.enabled['chatgpt::gpt-6.1-terra'], false);
    assert.ok(!solveHost.querySelector('[data-testid="solve-solver-select"]').querySelectorAll('option').some((o) => o.value === 'chatgpt::gpt-6.1-terra'));

    // Reset to newest per family -> clears overrides & restores show_older = false.
    settingsHost.querySelector('#models-reset-defaults-btn').dispatch('click');
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(savedPatches.at(-1).model_picker.show_older, false);
    assert.deepEqual(savedPatches.at(-1).model_picker.enabled, {});
    setPickerSettings({ show_older: false, enabled: {} });
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('extractFamilyAndVersion and synthesizeCatalog match backend date/preview/ollama rules', () => {
  const gpt41 = extractFamilyAndVersion('gpt-4.1');
  const gpt41Dated = extractFamilyAndVersion('gpt-4.1-2025-04-14');
  assert.equal(gpt41.family, 'gpt');
  assert.equal(gpt41Dated.family, 'gpt');
  assert.equal(gpt41Dated.version, '4.1');
  assert.equal(gpt41Dated.dateScore, 20250414);

  const gpt4o = extractFamilyAndVersion('gpt-4o');
  const gpt4oDated = extractFamilyAndVersion('gpt-4o-2024-11-20');
  assert.equal(gpt4o.family, 'gpt-4o');
  assert.equal(gpt4oDated.family, 'gpt-4o');
  assert.equal(gpt4oDated.version, null);
  assert.equal(gpt4oDated.dateScore, 20241120);

  assert.equal(extractFamilyAndVersion('claude-3-5-sonnet-latest').family, 'claude-sonnet');
  assert.equal(extractFamilyAndVersion('claude-3-5-sonnet-20241022').family, 'claude-sonnet');
  assert.equal(extractFamilyAndVersion('gemini-2.5-pro-preview-05-06').family, 'gemini-pro');
  assert.equal(extractFamilyAndVersion('qwen2.5:7b').family, 'qwen-7b');
  assert.equal(extractFamilyAndVersion('qwen2.5:32b').family, 'qwen-32b');

  const synth = normalizeProviderGroups([
    {
      id: 'openai',
      label: 'OpenAI',
      models: [
        { id: 'gpt-4.1-2025-04-14', label: 'GPT-4.1 Snapshot' },
        { id: 'gpt-4.1', label: 'GPT-4.1' },
        { id: 'gpt-4o-2024-11-20', label: 'GPT-4o Snapshot' },
        { id: 'gpt-4o', label: 'GPT-4o' },
      ],
    },
  ])[0].catalog;
  assert.equal(synth.find((e) => e.id === 'gpt-4.1').is_latest, true);
  assert.equal(synth.find((e) => e.id === 'gpt-4.1-2025-04-14').is_latest, false);
  assert.equal(synth.find((e) => e.id === 'gpt-4o').is_latest, true);
  assert.equal(synth.find((e) => e.id === 'gpt-4o-2024-11-20').is_latest, false);
});

test('3-step picker preserves explicit Default effort and Solve setup roundtrips/resets solverEffort', () => {
  const dom = makeDom();
  try {
    const groups = [
      {
        id: 'openai',
        label: 'OpenAI',
        catalog: [{ id: 'gpt-4.1', base_id: 'gpt-4.1', label: 'GPT-4.1', is_latest: true, is_default: true, efforts: ['default'], default_effort: 'default' }],
      },
      {
        id: 'claude-cli',
        label: 'Claude',
        catalog: [{ id: 'claude-opus-5-5', base_id: 'claude-opus-5-5', label: 'Opus 5.5', is_latest: true, is_default: true, efforts: ['default', 'low', 'medium', 'high', 'xhigh', 'max'], default_effort: 'medium' }],
      },
    ];
    const host = dom.makeEl('div');
    const events = [];
    const picker = createThreeStepModelPicker(host, {
      providers: groups,
      value: { provider: 'openai', model: 'gpt-4.1' },
      onChange: (sel) => events.push(sel),
    });
    assert.equal(picker.getSelection().effort, '');

    // Switching from Default-only gpt-4.1 to Opus 5.5 must select Opus 5.5's default ('medium').
    picker.providerSelect.value = 'claude-cli';
    picker.providerSelect.dispatch('change');
    assert.equal(picker.getSelection().effort, 'medium');

    // Selecting explicit Default ('') on Opus 5.5 must stick across renders instead of snapping back to 'medium'.
    picker.effortSelect.value = '';
    picker.effortSelect.dispatch('change');
    assert.equal(picker.getSelection().effort, '');
    assert.equal(picker.effortSelect.value, '');
    assert.equal(events.at(-1).effort, '');

    // Solve state hydration & reset to null.
    let solveState = createInitialSolveState();
    solveState = applySolveViewToState(solveState, {
      setup: {
        statement: 'Check convergence',
        task_kind: 'calculate',
        roles: { solver: { provider: 'claude-cli', model: 'claude-opus-5-5' }, verifier: { provider: '', model: '' } },
        reasoning_effort: 'xhigh',
      },
    });
    assert.equal(solveState.solverEffort, 'xhigh');
    assert.equal(buildSetupSubmission(solveState).reasoning_effort, 'xhigh');
    solveState.solverEffort = '';
    assert.equal(buildSetupSubmission(solveState).reasoning_effort, null);
  } finally {
    dom.restore();
  }
});

test('Explore setup & session unsubscribe stale pickers on re-render/destroy and keep model on cap continue', async () => {
  const dom = makeDom();
  try {
    setCatalogSnapshot({ providers: [] });
    const setupHost = dom.makeEl('div');
    const setup1 = renderIdeaSetupCard(setupHost, {});
    const staleSetupProv = setup1.element.querySelector('[data-testid="explore-model-provider"]');
    const setup2 = renderIdeaSetupCard(setupHost, {});
    const liveSetupProv = setup2.element.querySelector('[data-testid="explore-model-provider"]');

    setCatalogSnapshot(buildServerCatalogFixture());
    assert.equal(staleSetupProv.options.length, 1);
    assert.equal(liveSetupProv.options.some((o) => o.value === 'chatgpt'), true);
    setup2.destroy();
    const afterDestroyCount = liveSetupProv.options.length;
    setCatalogSnapshot({ providers: [] });
    assert.equal(liveSetupProv.options.length, afterDestroyCount);

    const ops = [];
    const sessHost = dom.makeEl('div');
    setCatalogSnapshot(buildServerCatalogFixture());
    const ctrl = createExploreSessionController(sessHost, {
      modelChoice: { provider: 'claude-cli', model: 'claude-sonnet-5-5', effort: 'max' },
      postIdeaOp: async (_sid, op, body) => { ops.push({ op, body }); return { idea: null }; },
    });
    const baseView = {
      statement: { rev: 1, text: 'Test scaling' },
      run_bar: { state: 'paused' },
      budget: { state: 'stopped_at_cap', queries: { used: 6, max: 6 }, papers: { used: 0, max: 6 }, model_calls: { used: 6, max: 6 } },
      stages: [{ id: 'search', stored_state: 'stopped_at_cap', run_state_label: 'Paused' }],
    };
    ctrl.setSessionView('s-cap', baseView, true);
    const staleSessProv = sessHost.querySelector('[data-testid="explore-session-model-provider"]');
    ctrl.setSessionView('s-cap', { ...baseView, statement: { rev: 2, text: 'Test scaling 2' } }, true);
    setCatalogSnapshot({ providers: [] });
    assert.equal(staleSessProv.options.some((o) => o.value === 'claude-cli'), true);
    const liveSessProv = sessHost.querySelector('[data-testid="explore-session-model-provider"]');
    assert.equal(liveSessProv.options.length, 1);

    sessHost.querySelector('[data-run-action="continue"]')?.dispatch('click');
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(ops.at(-1).op, 'continue');
    assert.deepEqual(ops.at(-1).body, {
      extra_queries: 6, extra_papers: 2, extra_model_calls: 6,
      provider: 'claude-cli', model: 'claude-sonnet-5-5', reasoning_effort: 'max',
    });
    ctrl.destroy();
  } finally {
    setCatalogSnapshot({ providers: [] });
    dom.restore();
  }
});
