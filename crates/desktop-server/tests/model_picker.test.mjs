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
