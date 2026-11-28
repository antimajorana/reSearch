import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile } from 'node:fs/promises';

test('a delayed startup discovery cannot erase a model loaded by a newer refresh', async (t) => {
  const source = await readFile(new URL('../assets/model_picker.js', import.meta.url), 'utf8');
  const oldWindow = globalThis.window;
  const pending = [];
  globalThis.window = { localStorage: { getItem() { return null; }, setItem() {} } };
  globalThis.modelDiscoveryFixture = () => new Promise(resolve => pending.push(resolve));
  t.after(() => { globalThis.window = oldWindow; delete globalThis.modelDiscoveryFixture; });
  const code = source.replace("import * as api from '/assets/api.js';", 'const api = {getModels: globalThis.modelDiscoveryFixture};');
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
  const code = source.replace("import * as api from '/assets/api.js';", 'const api = { getModels: globalThis.modelPickerLabelFixture };');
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

  const code = source.replace("import * as api from '/assets/api.js';", 'const api = { getModels: globalThis.modelPickerFixture };');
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
