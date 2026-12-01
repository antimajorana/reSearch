import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile } from 'node:fs/promises';
import { pathToFileURL } from 'node:url';

function rewritePickerImports(source, apiBinding) {
  const catalogUrl = pathToFileURL(new URL('../assets/model_catalog_client.js', import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1')).href;
  const threeStepUrl = pathToFileURL(new URL('../assets/model_picker_3step.js', import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1')).href;
  return source
    .replace("import * as api from '/assets/api.js';", apiBinding)
    .replaceAll("'/assets/model_catalog_client.js'", `'${catalogUrl}'`)
    .replaceAll("'/assets/model_picker_3step.js'", `'${threeStepUrl}'`);
}

test('a delayed startup discovery cannot erase a model loaded by a newer refresh', async (t) => {
  const source = await readFile(new URL('../assets/model_picker.js', import.meta.url), 'utf8');
  const oldWindow = globalThis.window;
  const pending = [];
  globalThis.window = { localStorage: { getItem() { return null; }, setItem() {} } };
  globalThis.modelDiscoveryFixture = () => new Promise(resolve => pending.push(resolve));
  t.after(() => { globalThis.window = oldWindow; delete globalThis.modelDiscoveryFixture; });
  const code = rewritePickerImports(source, 'const api = {getModels: globalThis.modelDiscoveryFixture};');
  const { loadModels, getModelChoice } = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));
  const startup = loadModels(false);
  const refreshed = loadModels(true);
  pending[1]({ providers:[{ id:'antigravity', models:[{id:'gemini-carbon'}] }] });
  await refreshed;
  pending[0]({ providers:[] });
  await startup;
  assert.deepEqual(getModelChoice(), { provider:'antigravity', model:'gemini-carbon' });
});

function makePickerEl(tag) {
  const attrs = new Map();
  const classes = new Set();
  const listeners = new Map();
  return {
    tagName: String(tag).toUpperCase(),
    children: [],
    value: '',
    label: '',
    title: '',
    textContent: '',
    disabled: false,
    selected: false,
    hidden: false,
    classList: { toggle: (c, f) => (f ? classes.add(c) : classes.delete(c)) },
    setAttribute(k, v) { attrs.set(String(k), String(v)); },
    getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
    append(...nodes) { this.children.push(...nodes); },
    replaceChildren(...nodes) { this.children = [...nodes]; },
    addEventListener(evt, fn) { (listeners.get(evt) || listeners.set(evt, []).get(evt)).push(fn); },
    dispatch(evt, ev = {}) { for (const fn of listeners.get(evt) || []) fn({ target: this, ...ev }); },
  };
}

test('model_picker renders Antigravity (Google) label and clean session note', async (t) => {
  const source = await readFile(new URL('../assets/model_picker.js', import.meta.url), 'utf8');
  const oldWindow = globalThis.window;
  const oldDocument = globalThis.document;
  const oldSetInterval = globalThis.setInterval;
  const selectEl = makePickerEl('select');
  const noteEl = makePickerEl('span');
  globalThis.window = {
    localStorage: { getItem() { return null; }, setItem() {} },
    addEventListener() {},
  };
  globalThis.document = {
    hidden: false,
    getElementById: (id) => (id === 'composer-model' ? selectEl : id === 'composer-route-note' ? noteEl : null),
    createElement: makePickerEl,
    addEventListener() {},
    dispatchEvent() {},
  };
  globalThis.setInterval = () => ({ unref() {} });
  globalThis.modelPickerLabelFixture = async () => ({
    providers: [{
      id: 'antigravity',
      label: 'Antigravity (Google)',
      route: 'antigravity',
      session_note: 'Antigravity CLI',
      models: [{ id: 'gemini-3.8-flash-medium', label: 'Gemini 3.8 Flash (Medium)', default: true }],
    }],
  });
  t.after(() => {
    globalThis.window = oldWindow;
    globalThis.document = oldDocument;
    globalThis.setInterval = oldSetInterval;
    delete globalThis.modelPickerLabelFixture;
  });
  const code = rewritePickerImports(source, 'const api = { getModels: globalThis.modelPickerLabelFixture };');
  const picker = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));
  picker.initModelPicker();
  await picker.loadModels(true);
  assert.equal(selectEl.children[0].getAttribute('label'), 'Antigravity (Google)');
  assert.equal(noteEl.textContent, 'Antigravity CLI');
  picker.applySession('s-agy', { route: 'antigravity', route_label: 'Antigravity (Google)', events: [{ kind: 'session.start' }], messages: [] });
  assert.equal(noteEl.textContent, 'Antigravity CLI');
});

test('main model picker groups connected models under provider <optgroup> headings with concise short names and exact wire values', async (t) => {
  const source = await readFile(new URL('../assets/model_picker.js', import.meta.url), 'utf8');
  const oldWindow = globalThis.window;
  const oldDocument = globalThis.document;
  const oldSetInterval = globalThis.setInterval;
  const selectEl = makePickerEl('select');
  const noteEl = makePickerEl('span');
  const connectBtn = makePickerEl('button');
  globalThis.setInterval = () => ({ unref() {} });
  globalThis.window = {
    localStorage: { getItem() { return null; }, setItem() {} },
    addEventListener() {},
  };
  globalThis.document = {
    hidden: false,
    getElementById: (id) => ({ 'composer-model': selectEl, 'composer-route-note': noteEl, 'composer-connect': connectBtn }[id] || null),
    createElement: makePickerEl,
    addEventListener() {},
    dispatchEvent() {},
  };
  globalThis.modelPickerFixture = async () => ({
    providers: [
      {
        id: 'chatgpt',
        label: 'ChatGPT (your subscription, Sign in with ChatGPT)',
        route: 'api',
        models: [
          { id: 'gpt-5.4', label: 'ChatGPT (your subscription, Sign in with ChatGPT) / gpt-5.4', default: true },
          { id: 'o4-mini', label: 'o4-mini (ChatGPT)' },
        ],
      },
      {
        id: 'gemini',
        label: 'Google Gemini API',
        route: 'api',
        models: [
          { id: 'gemini-2.5-pro', label: 'models/gemini-2.5-pro' },
        ],
      },
    ],
  });
  t.after(() => {
    globalThis.window = oldWindow;
    globalThis.document = oldDocument;
    globalThis.setInterval = oldSetInterval;
    delete globalThis.modelPickerFixture;
  });

  const code = rewritePickerImports(source, 'const api = { getModels: globalThis.modelPickerFixture };');
  const { initModelPicker, loadModels, formatShortModelLabel } = await import(
    'data:text/javascript;base64,' + Buffer.from(code).toString('base64')
  );

  assert.equal(formatShortModelLabel('OpenAI API / gpt-4.1', 'gpt-4.1', 'OpenAI API', 'openai'), 'gpt-4.1');
  assert.equal(formatShortModelLabel('gpt-4.1 (OpenAI API)', 'gpt-4.1', 'OpenAI API', 'openai'), 'gpt-4.1');
  assert.equal(formatShortModelLabel('models/gemini-2.5-pro', 'gemini-2.5-pro', 'Google Gemini API', 'gemini'), 'gemini-2.5-pro');

  initModelPicker();
  await loadModels(true);

  const optgroups = selectEl.children.filter((c) => c.tagName === 'OPTGROUP');
  assert.equal(optgroups.length, 3, 'two provider optgroups plus More');
  assert.equal(optgroups[0].getAttribute('label'), 'ChatGPT (your subscription, Sign in with ChatGPT)');
  assert.deepEqual(
    optgroups[0].children.map((o) => ({ text: o.textContent, value: o.value })),
    [
      { text: 'gpt-5.4', value: '0:0' },
      { text: 'o4-mini', value: '0:1' },
    ],
  );
  assert.equal(optgroups[1].getAttribute('label'), 'Google Gemini API');
  assert.deepEqual(
    optgroups[1].children.map((o) => ({ text: o.textContent, value: o.value })),
    [{ text: 'gemini-2.5-pro', value: '1:0' }],
  );
});

test('applySession before loadModels preserves session model & effort and never leaks across sessions', async (t) => {
  const source = await readFile(new URL('../assets/model_picker.js', import.meta.url), 'utf8');
  const oldWindow = globalThis.window;
  const oldDocument = globalThis.document;
  const oldSetInterval = globalThis.setInterval;
  const store = new Map();
  store.set('re-search-model-choice', JSON.stringify({ provider: 'openai', model: 'gpt-4.1', effort: '' }));

  const providerEl = makePickerEl('select');
  const modelEl = makePickerEl('select');
  const effortEl = makePickerEl('select');
  globalThis.window = {
    localStorage: {
      getItem: (k) => store.get(k) ?? null,
      setItem: (k, v) => store.set(k, String(v)),
    },
    addEventListener() {},
  };
  globalThis.document = {
    hidden: false,
    getElementById(id) {
      if (id === 'composer-provider') return providerEl;
      if (id === 'composer-model') return modelEl;
      if (id === 'composer-effort') return effortEl;
      return null;
    },
    createElement: makePickerEl,
    addEventListener() {},
  };
  globalThis.setInterval = () => 0;

  let resolveModels;
  globalThis.modelPickerRaceFixture = () => new Promise((r) => { resolveModels = r; });
  t.after(() => {
    globalThis.window = oldWindow;
    globalThis.document = oldDocument;
    globalThis.setInterval = oldSetInterval;
    delete globalThis.modelPickerRaceFixture;
  });

  const code = rewritePickerImports(source, 'const api = { getModels: globalThis.modelPickerRaceFixture };');
  const mp = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));
  const syncedEfforts = [];
  mp.initModelPicker({ onEffortSync: (eff) => syncedEfforts.push(eff) });

  const loadPromise = mp.loadModels(false);
  mp.applySession('s-race', {
    id: 's-race',
    route: 'claude-code-cli',
    messages: [{ role: 'user', text: 'hi' }],
    meta: { route: 'claude-cli', default_provider: 'claude-cli', default_model: 'claude-opus-5-5', reasoning_effort: 'max' },
  });
  resolveModels({
    providers: [
      { id: 'openai', label: 'OpenAI API', connected: true, catalog: [{ id: 'gpt-4.1', base_id: 'gpt-4.1', label: 'GPT 4.1', is_latest: true, is_default: true, efforts: ['default'], default_effort: 'default' }] },
      { id: 'claude-cli', label: 'Claude Code CLI', short_label: 'Claude', connected: true, catalog: [{ id: 'claude-opus-5-5', base_id: 'claude-opus-5-5', label: 'Opus 5.5', is_latest: true, is_default: true, efforts: ['default', 'low', 'medium', 'high', 'xhigh', 'max'], default_effort: 'medium' }] },
      { id: 'chatgpt', label: 'ChatGPT', connected: true, catalog: [{ id: 'gpt-6.2-astra', base_id: 'gpt-6.2-astra', label: 'Astra 6.2', is_latest: true, is_default: true, efforts: ['default', 'low', 'medium', 'high', 'xhigh'], default_effort: 'medium' }] },
    ],
  });
  await loadPromise;

  assert.deepEqual(mp.getModelChoice(), { provider: 'claude-cli', model: 'claude-opus-5-5' });
  assert.equal(effortEl.value, 'max');
  assert.equal(syncedEfforts.at(-1), 'max');

  // Switching to a session without reasoning_effort uses its model default_effort ('medium'), not stale 'max'.
  mp.applySession('s-legacy', {
    id: 's-legacy',
    route: null,
    messages: [{ role: 'user', text: 'prev' }],
    meta: { default_provider: 'chatgpt', default_model: 'gpt-6.2-astra' },
  });
  assert.deepEqual(mp.getModelChoice(), { provider: 'chatgpt', model: 'gpt-6.2-astra' });
  assert.equal(effortEl.value, 'medium');

  // Changing composer effort updates GLOBAL_KEY and persists into new unused sessions.
  mp.setComposerEffort('xhigh');
  assert.equal(JSON.parse(store.get('re-search-model-choice')).effort, 'xhigh');
  mp.applySession('s-fresh', { id: 's-fresh', messages: [], meta: {} });
  assert.equal(effortEl.value, 'xhigh');
});

test('loadModels notifies already-mounted auto-subscribed 3-step pickers (Explore startup race)', async (t) => {
  const source = await readFile(new URL('../assets/model_picker.js', import.meta.url), 'utf8');
  const catalogUrl = pathToFileURL(new URL('../assets/model_catalog_client.js', import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1')).href;
  const threeStepUrl = pathToFileURL(new URL('../assets/model_picker_3step.js', import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1')).href;
  const catalogClient = await import(catalogUrl);
  const { createThreeStepModelPicker } = await import(threeStepUrl);

  const oldWindow = globalThis.window;
  const oldDocument = globalThis.document;
  const oldSetInterval = globalThis.setInterval;
  const store = new Map();
  globalThis.window = { localStorage: { getItem: (k) => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, String(v)) } };
  globalThis.document = {
    hidden: false,
    createElement: makePickerEl,
    createTextNode: (txt) => ({ textContent: String(txt ?? '') }),
    getElementById: () => null,
    addEventListener() {},
  };
  globalThis.setInterval = () => ({ unref() {} });
  let resolveModels;
  globalThis.modelPickerNotifyFixture = () => new Promise((r) => { resolveModels = r; });
  t.after(() => {
    globalThis.window = oldWindow;
    globalThis.document = oldDocument;
    globalThis.setInterval = oldSetInterval;
    delete globalThis.modelPickerNotifyFixture;
    catalogClient.setCatalogSnapshot({ providers: [] });
  });

  catalogClient.setCatalogSnapshot({ providers: [] });
  const exploreHost = makePickerEl('div');
  const explorePicker = createThreeStepModelPicker(exploreHost, { testIdPrefix: 'explore-model', allowEmpty: true, allowCli: true });
  assert.equal(explorePicker.providerSelect.children.length, 1);

  const code = rewritePickerImports(source, 'const api = { getModels: globalThis.modelPickerNotifyFixture };');
  const mp = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));
  mp.initModelPicker({});
  const loadPromise = mp.loadModels(false);
  resolveModels({
    providers: [{ id: 'claude-cli', label: 'Claude Code', short_label: 'Claude', route: 'claude-cli', connected: true, catalog: [{ id: 'claude-sonnet-5-5', base_id: 'claude-sonnet-5-5', label: 'Sonnet 5.5', is_latest: true, is_default: true, efforts: ['default', 'high'], default_effort: 'high' }] }],
  });
  await loadPromise;

  assert.equal(explorePicker.providerSelect.children.some((o) => o.value === 'claude-cli'), true);
  assert.equal(explorePicker.providerSelect.disabled, false);
  explorePicker.destroy();
});

test('#22 hides route-locked unusable optgroups in single-select fallback while keeping gi:mi indices valid', async (t) => {
  const source = await readFile(new URL('../assets/model_picker.js', import.meta.url), 'utf8');
  const oldWindow = globalThis.window;
  const oldDocument = globalThis.document;
  const oldSetInterval = globalThis.setInterval;
  const store = new Map();
  const selectEl = makePickerEl('select');
  globalThis.window = {
    localStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)) },
    addEventListener() {},
  };
  globalThis.document = {
    hidden: false,
    getElementById: (id) => (id === 'composer-model' ? selectEl : null),
    createElement: makePickerEl,
    addEventListener() {},
    dispatchEvent() {},
  };
  globalThis.setInterval = () => ({ unref() {} });
  globalThis.modelPickerLockHideFixture = async () => ({
    providers: [
      { id: 'claude-cli', label: 'Claude Code CLI', route: 'claude-cli', models: [{ id: 'claude-sonnet-5', label: 'Sonnet 5' }] },
      { id: 'antigravity', label: 'Antigravity (Google)', route: 'antigravity', models: [{ id: 'gemini-4-neon-medium', label: 'Gemini 4 Neon' }] },
      { id: 'openai', label: 'OpenAI', route: 'api', models: [{ id: 'gpt-5-nano', label: 'GPT 5 Nano' }, { id: 'gpt-5', label: 'GPT 5', default: true }] },
    ],
  });
  t.after(() => {
    globalThis.window = oldWindow;
    globalThis.document = oldDocument;
    globalThis.setInterval = oldSetInterval;
    delete globalThis.modelPickerLockHideFixture;
  });
  const code = rewritePickerImports(source, 'const api = { getModels: globalThis.modelPickerLockHideFixture };');
  const mp = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));
  mp.initModelPicker();
  await mp.loadModels(true);
  mp.applySession('s-api', { route: 'api', events: [{ kind: 'session.start' }], messages: [{ role: 'user', text: 'hi' }] });

  const labels = selectEl.children.filter((c) => c.tagName === 'OPTGROUP').map((og) => og.label);
  assert.deepEqual(labels, ['OpenAI', 'More']);
  assert.equal(labels.some((l) => l.includes('not available in this session')), false);
  const openaiGroup = selectEl.children.find((c) => c.tagName === 'OPTGROUP' && c.label === 'OpenAI');
  assert.equal(openaiGroup.children[0].value, '2:0');
  selectEl.value = '2:0';
  selectEl.dispatch('change');
  assert.deepEqual(mp.getModelChoice(), { provider: 'openai', model: 'gpt-5-nano' });
});

test('#20 legacy Antigravity slug gemini-4-neon-high with empty effort preserves high effort', async (t) => {
  const source = await readFile(new URL('../assets/model_picker.js', import.meta.url), 'utf8');
  const oldWindow = globalThis.window;
  const oldDocument = globalThis.document;
  const oldSetInterval = globalThis.setInterval;
  const store = new Map();
  store.set('re-search-model-choice', JSON.stringify({ provider: 'antigravity', model: 'gemini-4-neon-high', effort: '' }));

  const providerEl = makePickerEl('select');
  const modelEl = makePickerEl('select');
  const effortEl = makePickerEl('select');
  globalThis.window = {
    localStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)) },
    addEventListener() {},
  };
  globalThis.document = {
    hidden: false,
    getElementById: (id) => (
      id === 'composer-provider' ? providerEl
        : id === 'composer-model' ? modelEl
          : id === 'composer-effort' ? effortEl
            : null
    ),
    createElement: makePickerEl,
    addEventListener() {},
    dispatchEvent() {},
  };
  globalThis.setInterval = () => ({ unref() {} });
  globalThis.modelPickerLegacyAgyFixture = async () => ({
    providers: [{
      id: 'antigravity',
      label: 'Antigravity (Google)',
      short_label: 'Antigravity',
      route: 'antigravity',
      connected: true,
      catalog: [{
        id: 'gemini-4-neon-medium',
        base_id: 'gemini-4-neon',
        label: 'Gemini 4 Neon',
        is_latest: true,
        default: true,
        default_effort: 'medium',
        efforts: ['low', 'medium', 'high'],
        effort_models: {
          low: 'gemini-4-neon-low',
          medium: 'gemini-4-neon-medium',
          high: 'gemini-4-neon-high',
        },
      }],
    }],
  });
  t.after(() => {
    globalThis.window = oldWindow;
    globalThis.document = oldDocument;
    globalThis.setInterval = oldSetInterval;
    delete globalThis.modelPickerLegacyAgyFixture;
  });
  const code = rewritePickerImports(source, 'const api = { getModels: globalThis.modelPickerLegacyAgyFixture };');
  const mp = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));
  mp.initModelPicker();
  await mp.loadModels(true);

  assert.deepEqual(mp.getModelChoice(), { provider: 'antigravity', model: 'gemini-4-neon-high' });
  assert.equal(effortEl.value, 'high');

  mp.applySession('s-legacy-agy', {
    id: 's-legacy-agy',
    route: 'antigravity',
    meta: { route: 'antigravity', default_provider: 'antigravity', default_model: 'gemini-4-neon-high' },
    messages: [],
  });
  assert.deepEqual(mp.getModelChoice(), { provider: 'antigravity', model: 'gemini-4-neon-high' });
  assert.equal(effortEl.value, 'high');
});

test('matchCatalogEntry maps retired Antigravity effort suffix back to family entry (#20)', async () => {
  const { matchCatalogEntry } = await import(new URL('../assets/model_catalog_client.js', import.meta.url).href);
  const agyGroup = {
    provider: 'antigravity',
    catalog: [{
      id: 'gemini-4-neon',
      base_id: 'gemini-4-neon',
      efforts: ['low', 'medium'],
      default_effort: 'medium',
      effort_models: {
        low: 'gemini-4-neon-low',
        medium: 'gemini-4-neon-medium',
      },
    }],
  };
  const retired = matchCatalogEntry(agyGroup, 'gemini-4-neon-high');
  assert.equal(retired?.entry?.id, 'gemini-4-neon');
  assert.equal(retired?.effort, 'medium');
  const exact = matchCatalogEntry(agyGroup, 'gemini-4-neon-low');
  assert.equal(exact?.effort, 'low');
});

test('N16 model_picker shows Loading models… before first fetch and clears on rejection or empty result', async (t) => {
  const source = await readFile(new URL('../assets/model_picker.js', import.meta.url), 'utf8');
  const oldWindow = globalThis.window;
  const oldDocument = globalThis.document;
  const oldSetInterval = globalThis.setInterval;
  const runCase = async ({ threeStep, mode }) => {
    const providerEl = makePickerEl('select');
    const modelEl = makePickerEl('select');
    const effortEl = makePickerEl('select');
    const connectBtn = makePickerEl('button');
    globalThis.window = { localStorage: { getItem: () => null, setItem() {} }, addEventListener() {} };
    globalThis.document = {
      hidden: false,
      getElementById: (id) => (
        id === 'composer-model' ? modelEl
          : id === 'composer-connect' ? connectBtn
            : threeStep && id === 'composer-provider' ? providerEl
              : threeStep && id === 'composer-effort' ? effortEl
                : null
      ),
      createElement: makePickerEl,
      addEventListener() {},
      dispatchEvent() {},
    };
    globalThis.setInterval = () => ({ unref() {} });
    let settle;
    globalThis.modelPickerN16Fixture = () => new Promise((res, rej) => { settle = { res, rej }; });
    const code = rewritePickerImports(source, `const api = { getModels: globalThis.modelPickerN16Fixture }; // ${threeStep}-${mode}`);
    const mp = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'));
    mp.initModelPicker({ onNotify() {} });

    assert.equal(connectBtn.hidden, true, 'connectBtn stays hidden while models are pending');
    assert.equal(modelEl.children[0]?.textContent, 'Loading models…');
    if (threeStep) assert.equal(providerEl.children[0]?.textContent, 'Loading models…');

    const p = mp.loadModels(false);
    if (mode === 'reject') settle.rej(new Error('network down'));
    else settle.res({ providers: [] });
    await p;

    assert.equal(connectBtn.hidden, false, 'connectBtn shows once loadModels settles empty/failed');
    assert.equal(modelEl.children[0]?.textContent, 'No model connected');
    if (threeStep) assert.equal(providerEl.children[0]?.textContent, 'No provider connected');
  };
  t.after(() => {
    globalThis.window = oldWindow;
    globalThis.document = oldDocument;
    globalThis.setInterval = oldSetInterval;
    delete globalThis.modelPickerN16Fixture;
  });

  await runCase({ threeStep: false, mode: 'reject' });
  await runCase({ threeStep: true, mode: 'reject' });
  await runCase({ threeStep: true, mode: 'empty' });
});
