// Regression tests for Wave 3 UI minimalism, polish, Codex CLI recognition,
// engines/MCP settings, OS-aware workspace placeholder, and localStorage drafts.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { renderGuide } from '../assets/guide.js';
import { SOURCES_SUBTITLE } from '../assets/library_sources.js';
import {
  canonicalProviderFamily,
  clearDraft,
  formatLimitsSummary,
  loadDraft,
  loadExploreDraft,
  saveDraft,
  saveExploreDraft,
} from '../assets/solve_state_roles.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(here, '..', 'assets');
const readAsset = (name) => fs.readFileSync(path.join(assetsDir, name), 'utf8');
const dataUrl = (code) => `data:text/javascript;base64,${Buffer.from(code, 'utf8').toString('base64')}`;

const WAVE3_MODULES = [
  'workbench.js', 'guide.js', 'connect.js', 'composer.js',
  'model_picker.js', 'model_picker_3step.js', 'model_catalog_client.js',
  'solve_setup.js', 'solve_setup_fields.js', 'solve_state_roles.js',
  'solve_guidance.js', 'solve_notebook.js', 'mode_stages.js',
  'idea_setup.js', 'library_sources.js', 'library.js',
];

function makeFakeDom() {
  const byId = new Map();
  const makeEl = (tag = 'div', id = '') => {
    let text = '';
    const attrs = new Map(), classes = new Set(), listeners = new Map();
    const node = {
      tagName: String(tag).toUpperCase(), id, parentNode: null, parentElement: null,
      children: [], dataset: {}, style: {}, hidden: false, disabled: false,
      open: false, checked: false, selected: false, title: '', value: '',
      type: '', name: '', placeholder: '', htmlFor: '', spellcheck: true,
      autocomplete: '', tabIndex: 0,
      get className() { return [...classes].join(' '); },
      set className(v) { classes.clear(); for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c); },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
        toggle: (c, f) => { const n = f === undefined ? !classes.has(c) : Boolean(f); n ? classes.add(c) : classes.delete(c); return n; },
      },
      get textContent() { return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text; },
      set textContent(v) { this.children = []; text = String(v ?? ''); },
      setAttribute(k, v) {
        attrs.set(String(k), String(v));
        if (k === 'id') { this.id = String(v); byId.set(this.id, this); }
        if (k === 'class') this.className = v;
      },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      removeAttribute(k) { attrs.delete(String(k)); },
      append(...nodes) {
        for (const n of nodes) {
          if (n && typeof n === 'object') { n.parentNode = this; n.parentElement = this; }
          this.children.push(n);
        }
      },
      appendChild(n) { this.append(n); return n; },
      replaceChildren(...nodes) {
        for (const c of this.children) if (c && typeof c === 'object') { c.parentNode = null; c.parentElement = null; }
        this.children = []; text = ''; this.append(...nodes);
      },
      addEventListener(type, fn) { if (!listeners.has(type)) listeners.set(type, []); listeners.get(type).push(fn); },
      dispatch(type, ev = {}) {
        const e = { target: this, preventDefault() {}, stopPropagation() {}, ...ev };
        for (const fn of [...(listeners.get(type) || [])]) fn(e);
        return e;
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
          if (sel === 'input[data-provider]') return n.tagName === 'INPUT' && n.dataset?.provider !== undefined;
          if (sel.startsWith('#')) return n.id === sel.slice(1);
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const m = sel.match(/^\[([^=\]]+)(?:="([^"]*)")?\]$/);
          if (m) return m[2] === undefined ? n.getAttribute(m[1]) !== null : n.getAttribute(m[1]) === m[2];
          return n.tagName === sel.toUpperCase();
        };
        const walk = (n) => { for (const c of n.children || []) { if (match(c)) out.push(c); walk(c); } };
        walk(this);
        return out;
      },
      closest() { return null; },
      focus() { doc.activeElement = this; },
      showModal() { this.open = true; },
      close() { this.open = false; this.dispatch('close'); },
      requestSubmit() { this.dispatch('submit'); },
    };
    if (id) byId.set(id, node);
    return node;
  };
  const body = makeEl('body');
  const doc = {
    body, activeElement: body,
    createElement: (tag) => makeEl(tag),
    createTextNode: (s) => ({ textContent: String(s) }),
    getElementById: (id) => byId.get(id) || null,
    querySelector: (sel) => body.querySelector(sel),
    querySelectorAll: (sel) => body.querySelectorAll(sel),
    addEventListener() {},
  };
  return { doc, makeEl, byId };
}

function makeMemoryStorage() {
  const map = new Map();
  return {
    map,
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => { map.set(String(k), String(v)); },
    removeItem: (k) => { map.delete(String(k)); },
  };
}

function makeThrowingStorage() {
  const boom = () => { throw new Error('storage blocked'); };
  return { getItem: boom, setItem: boom, removeItem: boom };
}

async function withGlobals(overrides, fn) {
  const saved = new Map();
  for (const [k, v] of Object.entries(overrides)) {
    saved.set(k, Object.getOwnPropertyDescriptor(globalThis, k));
    Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
  }
  try {
    return await fn();
  } finally {
    for (const [k, desc] of saved.entries()) {
      if (desc) Object.defineProperty(globalThis, k, desc);
      else delete globalThis[k];
    }
  }
}

async function loadComposerModule(apiStub = {}) {
  const stubUrl = dataUrl(`
    export const getCsrfToken = () => 'tok';
    export const uploadFilesBase64 = async () => ({ ingested: [], failed: [] });
    export const getReasoningEffort = () => '';
    export const getActiveSubagent = () => null;
    ${apiStub.extra || ''}
  `);
  const src = readAsset('composer.js')
    .replace("'/assets/api.js'", JSON.stringify(stubUrl))
    .replace("'/assets/effort_picker.js'", JSON.stringify(stubUrl))
    .replace("'/assets/subagents.js'", JSON.stringify(stubUrl));
  return import(dataUrl(src));
}

async function loadConnectModule(apiStubCode) {
  const stubUrl = dataUrl(apiStubCode);
  const src = readAsset('connect.js').replace("'/assets/api.js'", JSON.stringify(stubUrl));
  return import(dataUrl(src));
}

async function loadSolveSetupFields() {
  const rel = (name) => JSON.stringify(pathToFileURL(path.join(assetsDir, name)).href);
  const pickerStub = dataUrl('export const pickerCalls = []; export function createThreeStepModelPicker(host, opts) { pickerCalls.push(opts); host.dataset.allowCli = String(Boolean(opts.allowCli)); }');
  const richStub = dataUrl('export function renderRichBlock() {}');
  const src = readAsset('solve_setup_fields.js')
    .replace("'./math_katex.js'", rel('math_katex.js'))
    .replace("'./math_scan.js'", rel('math_scan.js'))
    .replace("'./model_picker_3step.js'", JSON.stringify(pickerStub))
    .replace("'./rich_render.js'", JSON.stringify(richStub))
    .replace("'./solve_state.js'", rel('solve_state.js'))
    .replace("'./solve_state_roles.js'", rel('solve_state_roles.js'));
  return { mod: await import(dataUrl(src)), pickerStub };
}

test('zero .innerHTML assignments across all 16 Wave 3 UI modules', () => {
  assert.equal(WAVE3_MODULES.length, 16);
  for (const name of WAVE3_MODULES) {
    const src = readAsset(name);
    const hits = src.match(/\.innerHTML\s*=/g) || [];
    assert.equal(hits.length, 0, `${name} must not assign .innerHTML (found ${hits.length})`);
  }
});

test('solve limits disclosure wraps solve-stage-caps and formatLimitsSummary formats modes', async () => {
  assert.equal(formatLimitsSummary({ workTogether: true }, 1, 3), 'Limits · 1 call');
  assert.equal(formatLimitsSummary({ workTogether: true }, 12, 4), 'Limits · 12 calls');
  assert.equal(formatLimitsSummary({ workTogether: true }, 0, 1), 'Limits · 24 calls');
  assert.equal(formatLimitsSummary({ workTogether: false, review: 'final_only' }, 24, 1), 'Limits & review · 24 calls · Final review');
  assert.equal(formatLimitsSummary({ workTogether: false, review: 'prose_only' }, 16, 2), 'Limits & review · 16 calls · Prose review ×2');
  assert.equal(formatLimitsSummary({ workTogether: false, review: 'every_step' }, 8, 3), 'Limits & review · 8 calls · Step review ×3');
  assert.equal(formatLimitsSummary({ workTogether: false, review: 'none' }, 10, 1), 'Limits & review · 10 calls · No review');

  const { doc, makeEl } = makeFakeDom();
  const { mod } = await loadSolveSetupFields();
  await withGlobals({ document: doc }, () => {
    const card = makeEl('div');
    const state = { taskKind: 'calculate', phase: 'drafting', review: 'final_only', budgets: { max_model_calls: 20, review_count: 2 } };
    mod.renderStageAndReviewControls(card, state, () => {});
    const details = card.querySelector('[data-testid="solve-limits-disclosure"]');
    assert.ok(details, 'limits disclosure should render');
    assert.equal(details.tagName, 'DETAILS');
    assert.ok(details.classList.contains('solve-limits-disclosure'));
    assert.equal(details.open, false, 'disclosure should start collapsed outside revising');
    const summary = details.querySelector('[data-testid="solve-limits-summary"]');
    assert.equal(summary.textContent, 'Limits & review · 20 calls · Final review ×2');
    const caps = details.querySelector('[data-testid="solve-stage-caps"]');
    assert.ok(caps, 'solve-stage-caps must be wrapped inside solve-limits-disclosure');
    const fullCap = caps.querySelector('[data-testid="solve-full-cap"]');
    fullCap.value = '30';
    fullCap.dispatch('input');
    assert.equal(summary.textContent, 'Limits & review · 30 calls · Final review ×2');

    const wtCard = makeEl('div');
    mod.renderStageAndReviewControls(wtCard, { workTogether: true, phase: 'revising', budgets: { max_model_calls: 15 } }, () => {});
    const wtDetails = wtCard.querySelector('[data-testid="solve-limits-disclosure"]');
    assert.equal(wtDetails.open, true, 'disclosure opens during revising');
    assert.equal(wtDetails.querySelector('[data-testid="solve-limits-summary"]').textContent, 'Limits · 15 calls');
  });
});

test('Work together enables allowCli and codex-cli is recognized across UI modules', async () => {
  const { doc, makeEl } = makeFakeDom();
  const { mod, pickerStub } = await loadSolveSetupFields();
  const pickerMod = await import(pickerStub);
  pickerMod.pickerCalls.length = 0;
  await withGlobals({ document: doc }, () => {
    const card = makeEl('div');
    mod.renderModelsSection(card, {
      workTogether: true, modelsLoaded: true, modelConnected: true,
      connectedModels: [], solver: {}, verifier: {}, budgets: {},
    }, () => {}, () => {});
  });
  assert.equal(pickerMod.pickerCalls.length, 2, 'solver and second-opinion pickers should render');
  for (const call of pickerMod.pickerCalls) assert.equal(call.allowCli, true);

  assert.equal(canonicalProviderFamily('codex-cli'), 'openai');
  assert.equal(canonicalProviderFamily('codex'), 'openai');

  const codexFiles = [
    'composer.js', 'model_picker.js', 'model_picker_3step.js',
    'model_catalog_client.js', 'subagents.js', 'solve_state_roles.js', 'investigation.js',
  ];
  for (const name of codexFiles) {
    assert.match(readAsset(name), /['"]codex-cli['"]/, `${name} must recognize 'codex-cli'`);
  }
});

test('CSS and HTML minimalism rules: headings, rail folders, toast, stream padding, conventions popover', () => {
  const invCss = readAsset('investigation.css');
  assert.match(invCss, /#investigation-v4-entry:not\(\[hidden\]\)\s*\+\s*\.investigation-setup\s*>\s*h2\s*\{\s*display:\s*none;\s*\}/);

  const ideaCss = readAsset('idea.css');
  const srBlock = ideaCss.match(/h2\.idea-card-title\s*\{([^}]*)\}/)?.[1] || '';
  assert.match(srBlock, /position:\s*absolute/);
  assert.match(srBlock, /width:\s*1px/);
  assert.match(srBlock, /overflow:\s*hidden/);
  assert.match(srBlock, /clip-path:\s*inset\(50%\)/);

  const indexHtml = readAsset('index.html');
  const railSearchBlock = indexHtml.match(/<div class="rail-search-wrap">([\s\S]*?)<\/div>/)?.[1] || '';
  assert.match(railSearchBlock, /id="manage-session-folders"/, '#manage-session-folders must sit inline inside .rail-search-wrap');
  assert.match(indexHtml, /id="conventions-popover"[\s\S]*?Solve and Explore inherit pinned conventions unless overridden per session\./);

  const layoutCss = readAsset('layout.css');
  assert.match(layoutCss, /\.rail-folders:not\(\.has-folders\)\s*\{\s*display:\s*none;\s*\}/);
  const streamBlock = layoutCss.match(/#message-stream\s*\{([^}]*)\}/)?.[1] || '';
  assert.match(streamBlock, /padding:[^;]*\b32px\s*;/);

  const workbenchCss = readAsset('workbench.css');
  assert.match(workbenchCss, /\.toast-stack\s*\{[^}]*top:\s*calc\(var\(--topbar-height/);
  const popBlock = workbenchCss.match(/#conventions-popover\s*\{([^}]*)\}/)?.[1] || '';
  assert.match(popBlock, /max-height:\s*min\(52vh,\s*360px\)/);
  assert.match(popBlock, /overflow-y:\s*auto/);
});

test('library segmented pane tabs, widened search input, and disambiguated Sources subtitles', () => {
  const libCss = readAsset('project_library.css');
  assert.match(libCss, /\.library-pane-tabs\s*\{/);
  assert.match(libCss, /\.library-filter-form\s+\.library-filter-q\s*\{[^}]*min-width:\s*220px/);
  assert.match(readAsset('library.js'), /segmented-group\s+library-pane-tabs/);

  const sessionSourcesHtml = readAsset('index_sources.html');
  assert.match(sessionSourcesHtml, /class="sources-subtitle"[^>]*>[\s\S]*cited session papers[\s\S]*arXiv/);
  assert.match(SOURCES_SUBTITLE, /Watched local folders/i);
  assert.match(SOURCES_SUBTITLE, /BibTeX/);
  assert.match(SOURCES_SUBTITLE, /Zotero/);
  assert.notEqual(SOURCES_SUBTITLE, 'Search cited session papers & online databases (arXiv, INSPIRE, Crossref, S2)');
});

test('composer sets OS-aware #workspace-path-input placeholder for Linux, macOS, and Windows', async () => {
  const cases = [
    [{ platform: 'Linux x86_64', userAgent: 'Mozilla/5.0 X11; Linux x86_64' }, '/home/you/paper'],
    [{ platform: 'MacIntel', userAgent: 'Mozilla/5.0 Macintosh; Intel Mac OS X' }, '/Users/you/paper'],
    [{ platform: 'Win32', userAgent: 'Mozilla/5.0 Windows NT 10.0' }, 'C:\\Users\\you\\paper'],
  ];
  for (const [nav, expected] of cases) {
    const { doc, makeEl } = makeFakeDom();
    doc.body.append(makeEl('input', 'workspace-path-input'));
    const mod = await loadComposerModule();
    await withGlobals({ document: doc, navigator: nav, localStorage: makeMemoryStorage() }, () => {
      mod.initComposer();
      assert.equal(doc.getElementById('workspace-path-input').placeholder, expected);
    });
  }
});

test('connect.js always renders 4 base URL inputs and wires engines/MCP panel to settings endpoints', async () => {
  const calls = [];
  const apiStub = `
    export const getCsrfToken = () => 'csrf-123';
    export const getProviderSettings = async () => ({ base_urls: { ollama: { default: 'http://127.0.0.1:11434/v1', source: 'default' } }, pinned_conventions: '', auto_approve_tools: true });
    export const updateProviderSettings = async (p) => p;
    export const getConnections = async () => ({ connections: [] });
  `;
  const fakeFetch = async (url, init = {}) => {
    calls.push({ method: init.method || 'GET', url, body: init.body ? JSON.parse(init.body) : null });
    if (url === '/api/settings/engines') {
      return { ok: true, status: 200, text: async () => JSON.stringify({ engines: [{ id: 'julia', name: 'Julia', available: true, version: '1.10' }], lean: { available: false }, latex: { available: true, compilers: [{ binary: 'pdflatex', available: true }] } }) };
    }
    if (url === '/api/settings/mcp' && (!init.method || init.method === 'GET')) {
      return { ok: true, status: 200, text: async () => JSON.stringify({ servers: [{ id: 'sym', command: 'python3', args: ['-u', 'srv.py'], env_allowlist: ['PATH'] }] }) };
    }
    if (url === '/api/settings/mcp' && init.method === 'POST') {
      return { ok: true, status: 200, text: async () => JSON.stringify({ servers: JSON.parse(init.body).servers }) };
    }
    return { ok: true, status: 200, text: async () => '{}' };
  };

  const { doc, makeEl } = makeFakeDom();
  const baseUrls = makeEl('div', 'advanced-base-urls');
  const host = makeEl('div', 'engines-mcp-settings-host');
  const advTab = makeEl('button', 'settings-tab-advanced');
  advTab.setAttribute('data-settings-tab', 'advanced');
  const advPanel = makeEl('div', 'settings-panel-advanced');
  advPanel.setAttribute('data-settings-panel', 'advanced');
  doc.body.append(makeEl('dialog', 'settings-dialog'), makeEl('div', 'settings-status'), makeEl('div', 'connect-list'), advTab, advPanel, baseUrls, host, makeEl('textarea', 'set-conventions'));

  const mod = await loadConnectModule(apiStub);
  await withGlobals({ document: doc, fetch: fakeFetch }, async () => {
    mod.initConnect({ fetchImpl: fakeFetch, loadOcrModule: async () => ({ createOcrSettingsPanel: () => ({ element: makeEl('div'), setBusy() {}, update() {}, setFeedback() {} }), getOcrSettings: async () => ({}) }) });
    mod.switchSettingsTab('advanced');
    await new Promise((r) => setTimeout(r, 20));
    await mod.openConnect('advanced');
    await new Promise((r) => setTimeout(r, 20));

    const inputs = baseUrls.querySelectorAll('input[data-provider]');
    assert.deepEqual(inputs.map((i) => i.dataset.provider), ['ollama', 'openai', 'anthropic', 'gemini']);
    assert.ok(calls.some((c) => c.method === 'GET' && c.url === '/api/settings/engines'));
    assert.ok(calls.some((c) => c.method === 'GET' && c.url === '/api/settings/mcp'));
    assert.match(host.textContent, /Scientific Compute & External MCP/);
    assert.match(host.textContent, /Julia/);

    const saveBtn = host.querySelectorAll('button').find((b) => b.textContent === 'Save MCP servers');
    assert.ok(saveBtn, 'Save MCP servers button must exist');
    saveBtn.dispatch('click');
    await new Promise((r) => setTimeout(r, 20));
    const post = calls.find((c) => c.method === 'POST' && c.url === '/api/settings/mcp');
    assert.ok(post, 'POST /api/settings/mcp must be called on save');
    assert.deepEqual(post.body.servers, [{ id: 'sym', command: 'python3', args: ['-u', 'srv.py'], env_allowlist: ['PATH'] }]);
  });
});

test('localStorage draft persistence helpers enforce 16 KiB cap, discard/clear, and throwing-storage safety', async () => {
  const ls = makeMemoryStorage();
  await withGlobals({ localStorage: ls }, () => {
    assert.equal(saveDraft('unit', { text: 'hello' }), true);
    assert.equal(ls.getItem('re-search.drafts.unit'), '{"text":"hello"}');
    assert.deepEqual(loadDraft('unit'), { text: 'hello' });

    const tooBig = 'x'.repeat(16 * 1024);
    assert.equal(saveDraft('big', { text: tooBig }), false);
    assert.equal(ls.getItem('re-search.drafts.big'), null);
    ls.setItem('re-search.drafts.oversize', JSON.stringify({ text: tooBig }));
    assert.equal(loadDraft('oversize'), null);

    // Multi-byte UTF-8 near the 16 KiB byte boundary.
    const utf8Over = 'λ'.repeat(8500);
    assert.equal(saveDraft('utf8', { text: utf8Over }), false);

    assert.equal(saveExploreDraft({ text: 'idea', queries: new Set(['q1', 'q2']) }), true);
    assert.ok(ls.getItem('re-search.drafts.explore'));
    const exp = loadExploreDraft();
    assert.ok(exp.queries instanceof Set);
    assert.deepEqual([...exp.queries], ['q1', 'q2']);
    saveExploreDraft(null);
    assert.equal(ls.getItem('re-search.drafts.explore'), null);

    saveDraft('unit', null);
    assert.equal(ls.getItem('re-search.drafts.unit'), null);
    saveDraft('clear-me', { a: 1 });
    clearDraft('clear-me');
    assert.equal(ls.getItem('re-search.drafts.clear-me'), null);
  });

  await withGlobals({ localStorage: makeThrowingStorage() }, () => {
    assert.equal(saveDraft('safe', { a: 1 }), false);
    assert.equal(loadDraft('safe'), null);
    assert.doesNotThrow(() => clearDraft('safe'));
  });

  // Composer draft persistence + discard + throwing storage safety.
  const compLs = makeMemoryStorage();
  const { doc, makeEl } = makeFakeDom();
  const input = makeEl('textarea', 'composer-input');
  doc.body.append(makeEl('form', 'composer-pill'), input);
  const comp = await loadComposerModule();
  await withGlobals({ document: doc, localStorage: compLs, navigator: { platform: 'Linux' } }, () => {
    comp.initComposer();
    comp.setComposerSession('s1');
    input.value = 'derive Euler-Lagrange';
    input.dispatch('input');
    assert.equal(compLs.getItem('re-search.drafts.composer.s1'), 'derive Euler-Lagrange');
    input.value = 'z'.repeat(16 * 1024 + 10);
    input.dispatch('input');
    assert.equal(compLs.getItem('re-search.drafts.composer.s1'), 'derive Euler-Lagrange', 'oversized composer draft ignored');
    comp.discardComposerDraft('s1');
    assert.equal(compLs.getItem('re-search.drafts.composer.s1'), null);
  });
  await withGlobals({ document: doc, localStorage: makeThrowingStorage(), navigator: { platform: 'Linux' } }, () => {
    assert.doesNotThrow(() => {
      comp.setComposerSession('s2');
      input.value = 'still works';
      input.dispatch('input');
      comp.discardComposerDraft('s2');
    });
  });

  // Verify mode_stages.js and solve_guidance.js draft keys and discardDraft clearing.
  const stagesSrc = readAsset('mode_stages.js');
  assert.match(stagesSrc, /clearDraft\('explore'\)/);
  assert.match(stagesSrc, /saveExploreDraft\(/);
  assert.match(stagesSrc, /discardDraft\(id\)[\s\S]*clearDraft\(`solve\.\$\{id\}`\)[\s\S]*clearDraft\(`guidance\.\$\{id\}`\)/);
  const guidanceSrc = readAsset('solve_guidance.js');
  assert.match(guidanceSrc, /const draftKey = id \? `guidance\.\$\{id\}` : null;/);
  assert.match(guidanceSrc, /loadDraft\(draftKey\)/);
  assert.match(guidanceSrc, /saveDraft\(draftKey,/);
  assert.match(guidanceSrc, /clearDraft\(draftKey\)/);
});

test('guide.js documents Codex CLI, OS sandboxes, explore_approaches, lean_verify, external CAS, and stdio MCP', async () => {
  const { doc, makeEl } = makeFakeDom();
  const host = makeEl('div', 'settings-guide-content');
  doc.body.append(host);
  await withGlobals({ document: doc }, () => {
    renderGuide();
  });
  const text = host.textContent;
  for (const term of [
    'Codex CLI', 'bubblewrap', 'sandbox-exec', 'AppContainer',
    'explore_approaches', 'lean_verify', '#print axioms',
    'SageMath', 'PARI/GP', 'Cadabra2', 'FORM', 'Julia', 'Maxima',
    'mcp_servers.json', 'env_allowlist', 'stdio MCP',
  ]) {
    assert.ok(text.includes(term), `guide.js must mention ${term}`);
  }
});

test('connect.js parseMcpArgs and formatMcpArgs preserve commas and handle legacy CSV', async () => {
  const apiStub = `
    export const getCsrfToken = () => 'csrf-123';
    export const getProviderSettings = async () => ({});
    export const updateProviderSettings = async (p) => p;
    export const getConnections = async () => ({ connections: [] });
  `;
  const mod = await loadConnectModule(apiStub);
  assert.deepEqual(mod.parseMcpArgs('-u, srv.py'), ['-u', 'srv.py']);
  assert.deepEqual(mod.parseMcpArgs('-u,srv.py'), ['-u', 'srv.py']);
  assert.deepEqual(mod.parseMcpArgs('--filter=a,b srv.py'), ['--filter=a,b', 'srv.py']);
  assert.deepEqual(mod.parseMcpArgs('"--filter=a,b", "hello, world"'), ['--filter=a,b', 'hello, world']);
  assert.deepEqual(mod.parseMcpArgs('["-u","--flag=1,2"]'), ['-u', '--flag=1,2']);
  const orig = ['-u', '--filter=a,b', 'hello, world', 'srv.py'];
  assert.deepEqual(mod.parseMcpArgs(mod.formatMcpArgs(orig)), orig);
  assert.equal(mod.formatMcpArgs(['-u', 'srv.py']), '-u, srv.py');
});

test('HTML templates remove inline styles, deduplicate controls, and expose Guide and project memory panel', async () => {
  for (const name of ['index.html', 'index_sources.html', 'index_source_reader.html', 'index_dag_top.html', 'index_dialogs.html']) {
    assert.doesNotMatch(readAsset(name), /\bstyle="/i, `${name} must not contain inline style attributes`);
  }
  const indexHtml = readAsset('index.html');
  assert.match(indexHtml, /<div id="review-agent-options"[^>]*\bhidden\b/);
  assert.match(indexHtml, /<section id="project-question-panel"[\s\S]*id="project-memory-host"[\s\S]*<\/section>/);
  assert.match(indexHtml, /<details id="research-options">[\s\S]*id="pause-explore-chip"[\s\S]*<\/details>/);
  assert.match(indexHtml, /<div class="rail-footer">[\s\S]*id="rail-guide-btn"[\s\S]*>Guide<\/button>/);
  assert.match(indexHtml, /id="settings-btn"[^>]*title="Settings"/);
  assert.match(indexHtml, /<h2 id="settings-title">reSearch Settings<\/h2>/);

  const apiStub = `
    export const getCsrfToken = () => 't';
    export const getProviderSettings = async () => ({});
    export const updateProviderSettings = async (p) => p;
    export const getConnections = async () => ({ connections: [] });
  `;
  const { doc, makeEl } = makeFakeDom();
  const guideBtn = makeEl('button', 'rail-guide-btn');
  const guideTab = makeEl('button', 'settings-tab-guide'); guideTab.setAttribute('data-settings-tab', 'guide');
  const guidePanel = makeEl('div', 'settings-panel-guide'); guidePanel.setAttribute('data-settings-panel', 'guide');
  doc.body.append(makeEl('dialog', 'settings-dialog'), makeEl('div', 'settings-status'), guideBtn, guideTab, guidePanel);
  const mod = await loadConnectModule(apiStub);
  await withGlobals({ document: doc, fetch: async () => ({ ok: true, status: 200, text: async () => '{}' }) }, async () => {
    mod.initConnect({ fetchImpl: async () => ({ ok: true, status: 200, text: async () => '{}' }) });
    guideBtn.dispatch('click');
    await new Promise((r) => setTimeout(r, 15));
    assert.equal(guideTab.getAttribute('aria-selected'), 'true');
  });

  const tabsSrc = readAsset('projects_tabs.js');
  const tabsMod = await import(dataUrl(tabsSrc
    .replace("import * as api from '/assets/api.js';", `const api = {};`)
    .replace("import { wireTabKeys } from '/assets/connect.js';", 'const wireTabKeys = () => {};')
    .replace("import { renderMathTextInto, renderRichInto } from '/assets/math.js';", 'const renderMathTextInto = (el, t) => { el.textContent = t; }; const renderRichInto = (el, t) => { el.textContent = t; };')));
  const dom2 = makeFakeDom();
  const host = dom2.makeEl('div', 'project-memory-host');
  let consolidated = 0;
  await withGlobals({ document: dom2.doc }, async () => {
    await tabsMod.refreshProjectMemoryPanel(host, { id: 'p1' }, {
      getProjectMemory: async () => ({ memory_snapshot: null }),
      consolidateProjectMemory: async () => {
        consolidated += 1;
        return { memory_snapshot: { sessions_scanned: ['s1'], accepted_claims: [{ status: 'verified', summary: 'Parity holds' }], passed_checks: [], swarm_board: [], notebook_results: [], notebook_failed: [], notebook_open: [] } };
      },
    });
    assert.match(host.textContent, /Cross-session memory/);
    assert.match(host.textContent, /No consolidated session memory yet\./);
    host.querySelectorAll('button').find((b) => b.id === 'project-memory-consolidate-btn').dispatch('click');
    await new Promise((r) => setTimeout(r, 15));
    assert.equal(consolidated, 1);
    assert.match(host.textContent, /Parity holds/);
  });
});

