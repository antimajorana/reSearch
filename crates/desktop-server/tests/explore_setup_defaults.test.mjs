import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { syncTopbarSessionMenu, wireModeStageEvents } from '../assets/app_topbar.js';
import { renderWhereILooked } from '../assets/idea_search.js';
import { renderIdeaSetupCard } from '../assets/idea_setup.js';
import { createModeStagesController } from '../assets/mode_stages.js';
import { GLOBAL_KEY, setCatalogSnapshot } from '../assets/model_catalog_client.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(here, '..', 'assets');

function makeDom() {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const prevStorage = globalThis.localStorage;
  const prevCustomEvent = globalThis.CustomEvent;
  const storageMap = new Map();
  const docListeners = new Map();

  function makeEl(tag) {
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const node = {
      tagName: String(tag).toUpperCase(),
      children: [],
      parentNode: null,
      dataset: {},
      style: {},
      hidden: false,
      disabled: false,
      checked: false,
      selected: false,
      value: '',
      title: '',
      label: '',
      _text: '',
      get textContent() {
        return this.children.length ? this.children.map((c) => c.textContent || '').join('') : this._text;
      },
      set textContent(v) {
        this._text = String(v ?? '');
        this.children = [];
      },
      get options() {
        return this.querySelectorAll('option');
      },
      setAttribute(k, v) {
        attrs.set(k, String(v));
        if (k === 'id') this.id = String(v);
        if (k === 'label') this.label = String(v);
      },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      removeAttribute(k) { attrs.delete(k); },
      classList: {
        add(c) { classes.add(c); },
        remove(c) { classes.delete(c); },
        contains(c) { return classes.has(c); },
        toggle(c, f) { if (f === undefined) { if (classes.has(c)) classes.delete(c); else classes.add(c); } else if (f) classes.add(c); else classes.delete(c); },
      },
      append(...nodes) {
        for (const n of nodes) {
          if (!n) continue;
          n.parentNode = this;
          this.children.push(n);
        }
      },
      appendChild(n) { this.append(n); return n; },
      replaceChildren(...nodes) { this.children = []; this.append(...nodes); },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      dispatch(type, ev = {}) {
        for (const fn of listeners.get(type) || []) fn({ target: this, preventDefault() {}, ...ev });
      },
      querySelectorAll(sel) {
        const out = [];
        const walk = (n) => {
          for (const c of n.children || []) {
            if (matches(c, sel)) out.push(c);
            walk(c);
          }
        };
        walk(this);
        return out;
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
    };
    node.ownerDocument = doc;
    return node;
  }

  function matches(node, sel) {
    if (sel.startsWith('#')) return node.id === sel.slice(1);
    const attrM = sel.match(/^\[([^=\]]+)="([^"]*)"\]$/);
    if (attrM) return node.getAttribute(attrM[1]) === attrM[2];
    return node.tagName === sel.toUpperCase();
  }

  const localStorageMock = {
    getItem: (k) => (storageMap.has(k) ? storageMap.get(k) : null),
    setItem: (k, v) => { storageMap.set(k, String(v)); },
    removeItem: (k) => { storageMap.delete(k); },
    clear: () => { storageMap.clear(); },
  };

  const doc = {
    createElement: makeEl,
    createElementNS: (_ns, tag) => makeEl(tag),
    createTextNode: (txt) => ({ nodeType: 3, textContent: String(txt ?? ''), children: [] }),
    getElementById: () => null,
    addEventListener(type, fn) {
      if (!docListeners.has(type)) docListeners.set(type, []);
      docListeners.get(type).push(fn);
    },
    dispatchEvent(ev) {
      for (const fn of docListeners.get(ev.type) || []) fn(ev);
    },
  };

  globalThis.document = doc;
  globalThis.window = { localStorage: localStorageMock };
  globalThis.localStorage = localStorageMock;
  globalThis.CustomEvent = class CustomEvent {
    constructor(type, init = {}) { this.type = type; this.detail = init.detail; }
  };

  return {
    doc,
    makeEl,
    storage: localStorageMock,
    restore() {
      globalThis.document = prevDoc;
      globalThis.window = prevWin;
      globalThis.localStorage = prevStorage;
      globalThis.CustomEvent = prevCustomEvent;
      setCatalogSnapshot({ providers: [] });
    },
  };
}

const SAMPLE_PROVIDERS = [
  {
    id: 'claude-cli',
    label: 'Claude Code',
    short_label: 'Claude',
    route: 'claude-cli',
    connected: true,
    catalog: [
      { id: 'claude-sonnet-5-5', base_id: 'claude-sonnet-5-5', label: 'Sonnet 5.5', is_latest: true, is_default: true, efforts: ['default', 'high'], default_effort: 'high' },
    ],
  },
  {
    id: 'chatgpt',
    label: 'ChatGPT',
    short_label: 'ChatGPT',
    route: 'api',
    connected: true,
    catalog: [
      { id: 'gpt-6.2-astra', base_id: 'gpt-6.2-astra', label: 'Astra 6.2', is_latest: true, is_default: true, efforts: ['default', 'medium', 'high'], default_effort: 'medium' },
    ],
  },
];

test('N10: syncTopbarSessionMenu with skipTitle preserves "Explore an idea" during new-mode explore flow', () => {
  const dom = makeDom();
  try {
    const titleEl = dom.makeEl('h1');
    const menuEl = dom.makeEl('details');
    menuEl.open = true;

    let exploreTriggered = false;
    wireModeStageEvents({
      onNewExploreMode: () => {
        exploreTriggered = true;
        titleEl.textContent = 'Explore an idea';
        titleEl.dataset.rawTitle = 'Explore an idea';
        syncTopbarSessionMenu({ menuEl, titleEl, skipTitle: true }, null);
      },
    });
    dom.doc.dispatchEvent(new CustomEvent('re-search:new-mode', { detail: { mode: 'explore' } }));

    assert.equal(exploreTriggered, true);
    assert.equal(titleEl.textContent, 'Explore an idea');
    assert.equal(menuEl.hidden, true);
    assert.equal(menuEl.open, false);

    // Guard against regression in app.js onNewExploreMode handler.
    const appSrc = fs.readFileSync(path.join(assetsDir, 'app.js'), 'utf8');
    assert.match(
      appSrc,
      /setActiveTitle\('Explore an idea'\);\s*syncTopbarSessionMenu\(\{\s*\.\.\.topbarMenuEls\(el\),\s*skipTitle:\s*true\s*\},\s*null\)/,
    );
  } finally {
    dom.restore();
  }
});

test('N10: renderIdeaSetupCard seeds initialModel and falls back to stored choice only if connected', () => {
  const dom = makeDom();
  try {
    // Explicit initialModel pre-selects that provider & model.
    const host1 = dom.makeEl('div');
    const card1 = renderIdeaSetupCard(host1, {
      hasModel: true,
      providers: SAMPLE_PROVIDERS,
      initialModel: { provider: 'chatgpt', model: 'gpt-6.2-astra', effort: 'high' },
    });
    const prov1 = host1.querySelector('[data-testid="explore-model-provider"]');
    const model1 = host1.querySelector('[data-testid="explore-model-select"]');
    assert.equal(prov1.value, 'chatgpt');
    assert.equal(model1.value, 'chatgpt::gpt-6.2-astra');
    assert.deepEqual(card1.getState().selectedModel, {
      provider: 'chatgpt',
      model: 'gpt-6.2-astra',
      effort: 'high',
    });
    card1.destroy();

    // Stored GLOBAL_KEY choice matching a connected provider/model is adopted.
    dom.storage.setItem(GLOBAL_KEY, JSON.stringify({ provider: 'chatgpt', model: 'gpt-6.2-astra', effort: 'medium' }));
    const host2 = dom.makeEl('div');
    const card2 = renderIdeaSetupCard(host2, { hasModel: true, providers: SAMPLE_PROVIDERS });
    assert.equal(host2.querySelector('[data-testid="explore-model-provider"]').value, 'chatgpt');
    assert.equal(card2.getState().selectedModel.model, 'gpt-6.2-astra');
    card2.destroy();

    // Stored GLOBAL_KEY choice for a disconnected provider is ignored (no false selection).
    dom.storage.setItem(GLOBAL_KEY, JSON.stringify({ provider: 'ollama', model: 'llama-99' }));
    const host3 = dom.makeEl('div');
    const card3 = renderIdeaSetupCard(host3, { hasModel: true, providers: SAMPLE_PROVIDERS });
    assert.equal(host3.querySelector('[data-testid="explore-model-provider"]').value, '');
    assert.equal(card3.getState().selectedModel.provider, '');
    card3.destroy();
  } finally {
    dom.restore();
  }
});

test('Restoring an Explore draft only reselects approved queries that are still in the local preview', async () => {
  const dom = makeDom();
  try {
    const host = dom.makeEl('div');
    let queries = [{ provider: 'arxiv', q: 'spin chain' }, { provider: 'arxiv', q: 'area law' }];
    const opts = { providers: [], previewFn: async () => ({ first_queries: queries }) };
    const form = renderIdeaSetupCard(host, opts);
    host.querySelector('#idea-setup-text').value = 'Area laws in spin chains';
    await form.runPreviewNow();
    const checkbox = host.querySelector('[data-preview-section="first-queries"]').querySelector('input');
    checkbox.checked = false;
    checkbox.dispatch('change');
    const draft = form.getDraft();
    form.destroy();
    queries = [...queries, { provider: 'arxiv', q: 'new suggestion' }];
    const restored = renderIdeaSetupCard(host, { ...opts, draft });
    await Promise.resolve();
    assert.deepEqual(restored.getState().selectedQueries, [queries[1]]);
    restored.destroy();
  } finally {
    dom.restore();
  }
});

test('N10: empty Explore picker shows "Not selected" placeholder ("") instead of pre-selecting claude-cli', () => {
  const dom = makeDom();
  try {
    const host = dom.makeEl('div');
    const card = renderIdeaSetupCard(host, { hasModel: true, providers: SAMPLE_PROVIDERS });
    const provSel = host.querySelector('[data-testid="explore-model-provider"]');
    const modelSel = host.querySelector('[data-testid="explore-model-select"]');
    const provOpts = provSel.querySelectorAll('option');

    assert.equal(provSel.value, '');
    assert.notEqual(provSel.value, 'claude-cli');
    assert.equal(provOpts[0].value, '');
    assert.equal(provOpts[0].textContent, 'Not selected');
    assert.equal(provOpts[0].selected, true);
    assert.equal(modelSel.value, '');
    assert.deepEqual(card.getState().selectedModel, { provider: '', model: '', effort: '' });
    card.destroy();
  } finally {
    dom.restore();
  }
});

test('M8/N9: renderWhereILooked classifies arXiv HTTP 403 as refused (HTTP 403), retry later without no answer', () => {
  const dom = makeDom();
  try {
    const panel = renderWhereILooked({
      scope_summary: 'Scope (quick preset) — external services: arXiv: refused (HTTP 403 on 3 queries); the service is refusing requests from this machine, retry later; INSPIRE-HEP: answered (3 hits, 1 query).',
      providers: [
        { name: 'arxiv', label: 'arXiv', state: 'failed', queries_ok: 0, queries_failed: 3, hits: 0, retryable: true, summary: 'arXiv: refused (HTTP 403 on 3 queries); the service is refusing requests from this machine, retry later' },
        { name: 'inspire', label: 'INSPIRE-HEP', state: 'ok', queries_ok: 1, queries_failed: 0, hits: 3, retryable: false, summary: 'INSPIRE-HEP: answered (3 hits, 1 query)' },
      ],
      queries: [
        { qid: 'q-1', provider: 'arxiv', q: 'all:"toric code"', status: 'failed', http_status: 403, count: 0, error: 'HTTP 403 from `arxiv`: 403 Forbidden' },
        { qid: 'q-2', provider: 'inspire', q: '"toric code"', status: 'ok', http_status: 200, count: 3, error: null },
      ],
      library: { hits: 0, owned_hits: 0 },
      not_searched: [],
    });
    const text = panel.textContent;
    assert.match(text, /refused \(HTTP 403\)/i);
    assert.match(text, /retry later/i);
    assert.doesNotMatch(text, /no answer/i);
  } finally {
    dom.restore();
  }
});

test('openExploreCreated activates session before fileAndRefresh so Solve navigation cannot be hijacked', async () => {
  const dom = makeDom();
  const prevNav = globalThis.__reSearchNav;
  const prevRail = globalThis.__reSearchSessionRail;
  const prevCustomEvent = globalThis.CustomEvent;
  const order = [];
  let navSeq = 1;
  let releaseFile;
  try {
    globalThis.CustomEvent = class CustomEvent {
      constructor(type, init) { this.type = type; this.detail = init?.detail; }
    };
    dom.doc.dispatchEvent = (ev) => { order.push(`dispatch:${ev.type}:${ev.detail?.id}`); return true; };
    const hostMap = new Map([
      ['explore-session-stage', dom.makeEl('div')],
      ['solve-session-stage', dom.makeEl('div')],
      ['app-shell', dom.makeEl('div')],
      ['active-session-title', dom.makeEl('h1')],
    ]);
    globalThis.__reSearchNav = {
      claim: () => ++navSeq,
      current: () => navSeq,
    };
    globalThis.__reSearchSessionRail = {
      upsertSession: async () => true,
      fileAndRefresh: () => {
        order.push('fileAndRefresh:start');
        return new Promise((resolve) => { releaseFile = () => { order.push('fileAndRefresh:done'); resolve(); }; });
      },
    };
    const ctrl = createModeStagesController({
      getElementById: (id) => hostMap.get(id) || null,
      fetchJson: async () => ({ idea: { text: 'test', stage: 'idea' }, view: {} }),
    });
    const p = ctrl.openExploreCreated({ id: 's-exp-1', title: 'Explore 1', idea: { text: 'test' } });
    for (let i = 0; i < 20 && !releaseFile; i += 1) await new Promise((r) => setTimeout(r, 5));
    assert.equal(typeof releaseFile, 'function', 'expected fileAndRefresh to be awaited');
    // Session activation must already have fired BEFORE fileAndRefresh started (never after!).
    assert.deepEqual(order, ['dispatch:re-search:session-activated:s-exp-1', 'fileAndRefresh:start']);
    globalThis.__reSearchNav.claim();
    releaseFile();
    await p;
    assert.equal(order.filter((x) => x.startsWith('dispatch:')).length, 1);
  } finally {
    globalThis.__reSearchNav = prevNav;
    globalThis.__reSearchSessionRail = prevRail;
    globalThis.CustomEvent = prevCustomEvent;
    dom.restore();
  }
});
