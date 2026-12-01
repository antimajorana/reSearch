// Package 5 Slice A regression tests: failing-before checks for shell simplification & polish.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

import {
  activateCanvasTab,
  isExplicitWorkspace,
  isPipelineAllowedForMode,
  markExplicitWorkspace,
  syncModeChrome,
  wirePostMessageBridge,
} from '../assets/app_topbar.js';
import { createModeStagesController } from '../assets/mode_stages.js';
import { MODE_MENU_ENTRIES, renderNewMenu } from '../assets/new_menu.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(here, '..');
const assetsDir = path.join(crateRoot, 'assets');
const dataUrl = (code) => `data:text/javascript;base64,${Buffer.from(code, 'utf8').toString('base64')}`;

function setupSimpleDom(t) {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const byId = new Map();
  const docListeners = new Map();

  const makeEl = (tag = 'div', id = '') => {
    let idVal = id;
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const node = {
      tagName: String(tag).toUpperCase(),
      get id() { return idVal; },
      set id(v) {
        if (idVal && byId.get(idVal) === node) byId.delete(idVal);
        idVal = String(v || '');
        if (idVal) byId.set(idVal, node);
      },
      parentElement: null,
      children: [],
      options: [],
      dataset: {},
      style: {},
      hidden: false,
      disabled: false,
      open: false,
      inert: false,
      tabIndex: 0,
      title: '',
      value: '',
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
        toggle: (c, f) => {
          const on = f === undefined ? !classes.has(c) : Boolean(f);
          if (on) classes.add(c); else classes.delete(c);
          return on;
        },
      },
      get textContent() {
        return node.children.length ? node.children.map((c) => c.textContent ?? '').join('') : text;
      },
      set textContent(v) { node.children = []; text = String(v ?? ''); },
      setAttribute(k, v) {
        attrs.set(k, String(v));
        if (k === 'id') { node.id = String(v); byId.set(String(v), node); }
      },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      removeAttribute(k) { attrs.delete(k); },
      append(...nodes) {
        for (const n of nodes) {
          if (n && typeof n === 'object') n.parentElement = node;
          node.children.push(n);
        }
      },
      appendChild(n) { node.append(n); return n; },
      replaceChildren(...nodes) { node.children = []; text = ''; node.append(...nodes); },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      dispatch(type, ev = {}) {
        const event = {
          prevented: false,
          preventDefault() { this.prevented = true; },
          stopPropagation() {},
          target: node,
          ...ev,
        };
        for (const fn of listeners.get(type) || []) fn(event);
        return event;
      },
      querySelector(sel) { return node.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const walk = (n) => {
          for (const c of n.children || []) {
            if ((sel.startsWith('#') && c.id === sel.slice(1)) || (!sel.startsWith('#') && c.tagName === sel.toUpperCase())) {
              out.push(c);
            }
            walk(c);
          }
        };
        walk(node);
        return out;
      },
      focus() { doc.activeElement = node; },
      click() { node.dispatch('click'); },
    };
    if (id) byId.set(id, node);
    return node;
  };

  const doc = {
    activeElement: null,
    createElement: (tag) => makeEl(tag),
    createTextNode: (t) => ({ nodeType: 3, textContent: String(t ?? '') }),
    getElementById: (id) => byId.get(id) || null,
    querySelector: () => null,
    querySelectorAll: () => [],
    addEventListener(t, fn) {
      if (!docListeners.has(t)) docListeners.set(t, []);
      docListeners.get(t).push(fn);
    },
  };
  const winListeners = new Map();
  globalThis.document = doc;
  globalThis.window = {
    innerWidth: 1440,
    location: { origin: 'http://127.0.0.1:9000' },
    addEventListener(t, fn) {
      if (!winListeners.has(t)) winListeners.set(t, []);
      winListeners.get(t).push(fn);
    },
    localStorage: {
      _map: new Map(),
      getItem(k) { return this._map.get(k) ?? null; },
      setItem(k, v) { this._map.set(k, String(v)); },
      removeItem(k) { this._map.delete(k); },
    },
  };
  t.after(() => {
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
  });
  return { doc, makeEl, byId, winListeners, docListeners };
}

test('pkg5-a #1 & #2: Canvas and status chrome hide completely outside Research, and postMessage select-tab is a no-op outside Research', (t) => {
  const { makeEl, winListeners } = setupSimpleDom(t);
  const shell = makeEl('div', 'app-shell');
  const canvasToggle = makeEl('button', 'canvas-toggle');
  const canvasDrawer = makeEl('aside', 'canvas-drawer');
  const canvasResizer = makeEl('div', 'canvas-resizer');
  const pipelineBar = makeEl('div', 'pipeline-bar');
  const statusPill = makeEl('span', 'stream-status-pill');
  const tabLatex = makeEl('button', 'tab-latex');
  const panelLatex = makeEl('section', 'panel-latex');
  const tabDag = makeEl('button', 'tab-dag');
  const panelDag = makeEl('section', 'panel-dag');
  const tabSources = makeEl('button', 'tab-sources');
  const panelSources = makeEl('section', 'panel-sources');

  assert.equal(isPipelineAllowedForMode('explore'), false, 'Explore must hide #pipeline-bar & #stream-status-pill');
  for (const mode of ['solve', 'investigate', 'explore']) {
    let closedCount = 0;
    syncModeChrome(mode, {
      shell,
      setDrawerOpen: (drawer, open) => {
        if (drawer === 'canvas' && open === false) closedCount += 1;
      },
    });
    assert.equal(canvasToggle.hidden, true, `${mode}: #canvas-toggle must be hidden`);
    assert.equal(canvasDrawer.hidden, true, `${mode}: #canvas-drawer must be hidden`);
    assert.equal(canvasResizer.hidden, true, `${mode}: #canvas-resizer must be hidden`);
    assert.equal(pipelineBar.hidden, true, `${mode}: #pipeline-bar must be hidden`);
    assert.equal(statusPill.hidden, true, `${mode}: #stream-status-pill must be hidden`);
    assert.ok(closedCount >= 1, `${mode}: switching to non-Research must close canvas drawer`);
  }

  // Switching back to Research restores canvas toggle visibility (while keeping drawer closed until opened).
  syncModeChrome('research', { shell });
  assert.equal(canvasToggle.hidden, false);
  assert.equal(canvasDrawer.hidden, false);
  assert.equal(statusPill.hidden, false);

  // postMessage select-tab is ignored outside Research.
  let selectCalls = 0;
  wirePostMessageBridge({ onSelectTab: () => { selectCalls += 1; } });
  const msgFn = winListeners.get('message')[0];
  shell.setAttribute('data-session-mode', 'solve');
  msgFn({ origin: 'http://127.0.0.1:9000', data: { type: 're-search:select-tab', tab: 'tab-sources' } });
  assert.equal(selectCalls, 0, 're-search:select-tab must be a no-op outside Research');

  // activateCanvasTab also refuses to open drawer outside Research.
  let openedDrawer = false;
  assert.equal(activateCanvasTab('tab-sources', {
    shell,
    setDrawerOpen: (_d, open) => { if (open) openedDrawer = true; },
  }), null);
  assert.equal(openedDrawer, false);

  shell.setAttribute('data-session-mode', 'research');
  msgFn({ origin: 'http://127.0.0.1:9000', data: { type: 're-search:select-tab', tab: 'tab-sources' } });
  assert.equal(selectCalls, 1);
  assert.ok(tabLatex && panelLatex && tabDag && panelDag && tabSources && panelSources);
});

test('pkg5-a #3, #5, #7, #8: index.html removes dead clutter/effort-popover/#home-explore-card/not-built-yet & collapses #connect-advanced', () => {
  const indexHtml = fs.readFileSync(path.join(assetsDir, 'index.html'), 'utf8');
  const sourcesHtml = fs.readFileSync(path.join(assetsDir, 'index_sources.html'), 'utf8');
  const layoutCss = fs.readFileSync(path.join(assetsDir, 'layout.css'), 'utf8');
  const componentsCss = fs.readFileSync(path.join(assetsDir, 'components.css'), 'utf8');

  assert.doesNotMatch(indexHtml, /not built yet/i, '#new-explore-btn must not contain static "not built yet"');
  assert.doesNotMatch(indexHtml, /id="home-explore-card"/, '#home-explore-card must be removed');
  assert.doesNotMatch(indexHtml, /id="composer-effort-btn"/, '#composer-effort-btn must be deleted');
  assert.doesNotMatch(indexHtml, /id="effort-popover"/, '#effort-popover must be deleted');
  assert.doesNotMatch(indexHtml, /id="project-tab-(question|open-questions|validation)"/, 'legacy project-tab placeholders must be removed');
  assert.match(indexHtml, /<details id="connect-advanced" class="connect-advanced">/, '#connect-advanced must not default to open');
  assert.match(indexHtml, /id="manage-session-folders"[^>]*(title="Manage folders"[^>]*aria-label="Manage folders"|aria-label="Manage folders"[^>]*title="Manage folders")/, '#manage-session-folders must use "Manage folders" tooltip & aria-label');
  assert.match(sourcesHtml, /<details class="dag-detail-card formal-library"[^>]*\bhidden\b/, 'Physlib disclosure must start hidden in index_sources.html');
  assert.match(layoutCss, /\[data-session-mode="explore"\]/, 'layout.css must gate explore mode chrome');
  assert.match(componentsCss, /\.project-shortcut\s*\+\s*\.project-shortcut|\.investigation-shortcut\s*\{[^}]*margin-right/s, 'hero shortcuts must have spacing between them');
});

test('pkg5-a #3: rail footer button says "Lessons" with full phrase tooltip & Explore setup opens cleanly in #explore-session-stage', async (t) => {
  const dom = makeStageDom();
  try {
    const expBtnEntry = MODE_MENU_ENTRIES.find((e) => e.id === 'explore');
    assert.equal(expBtnEntry.built, true, 'Explore must be enabled in MODE_MENU_ENTRIES');
    assert.doesNotMatch(expBtnEntry.title, /not built yet/i);

    const mount = dom.makeEl('div');
    let selected = null;
    renderNewMenu(mount, { onSelect: (mode) => { selected = mode; } });
    const expBtn = mount.querySelector('#new-explore-btn');
    assert.equal(expBtn.disabled, false);
    assert.doesNotMatch(expBtn.textContent, /not built yet/i);
    expBtn.dispatch('click');
    assert.equal(selected, 'explore');

    const stages = createModeStagesController({
      isModelConnected: () => false,
      fetchJson: async () => ({}),
    });
    const prevWin = globalThis.window;
    globalThis.window = { localStorage: { getItem: () => null, setItem() {}, removeItem() {} } };
    t.after(() => { globalThis.window = prevWin; });
    stages.openNewExploreSetup();
    assert.equal(dom.exploreStage.hidden, false);
    assert.equal(dom.shell.getAttribute('data-mode-stage'), 'explore');
    assert.ok(dom.exploreStage.querySelector('#idea-setup-text'));
  } finally {
    dom.restore();
  }

  const lessonsMod = await import(`../assets/lessons.js`);
  const { makeEl, doc } = setupSimpleDom(t);
  const footer = makeEl('div');
  const navBtn = lessonsMod.mountLessonsNavButton(footer, { document: doc, onOpen: () => {} });
  assert.equal(navBtn.textContent, 'Lessons');
  assert.match(navBtn.title, /What I have learnt/i);
});

test('pkg5-a #4: #active-workspace-pill shows basename with long path in title and hides outside Research unless explicitly attached', async (t) => {
  setupSimpleDom(t);
  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
  const railSrc = fs.readFileSync(path.join(assetsDir, 'session_rail.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/rich_render.js'", richUrl);
  const { normalizeWorkspacePath, updateWorkspaceBadges } = await import(dataUrl(railSrc));

  const pill = { hidden: true, textContent: '', title: '', _attrs: {}, setAttribute(k, v) { this._attrs[k] = v; } };
  const btn = { textContent: '', title: '', _attrs: {}, setAttribute(k, v) { this._attrs[k] = v; } };
  updateWorkspaceBadges(pill, btn, 'C:\\Users\\alice\\Documents\\GaugePaper', { mode: 'research', explicit: false });
  assert.equal(pill.hidden, false);
  assert.equal(pill.textContent, 'GaugePaper');
  assert.match(pill.title, /C:\\Users\\alice\\Documents\\GaugePaper/);

  updateWorkspaceBadges(pill, btn, 'C:\\Users\\alice\\Documents\\GaugePaper', { mode: 'solve', explicit: false });
  assert.equal(pill.hidden, true, 'Non-Research mode without explicit attach must hide workspace pill');

  updateWorkspaceBadges(pill, btn, 'C:\\Users\\alice\\Documents\\GaugePaper', { mode: 'solve', explicit: true });
  assert.equal(pill.hidden, false, 'Non-Research mode with explicit attach shows basename');
  assert.equal(pill.textContent, 'GaugePaper');

  assert.equal(normalizeWorkspacePath('\\\\?\\C:\\Papers\\'), 'C:\\Papers');
  assert.equal(normalizeWorkspacePath('\\\\?\\UNC\\srv\\share\\dir\\'), '\\\\srv\\share\\dir');
  for (const mode of ['investigate', 'explore', 'solve']) {
    updateWorkspaceBadges(pill, btn, '\\\\?\\C:\\Papers\\', { mode, explicit: false });
    assert.equal(pill.hidden, true, `${mode} without explicit must hide pill`);
    updateWorkspaceBadges(pill, btn, '\\\\?\\C:\\Papers\\', { mode, explicit: true });
    assert.equal(pill.hidden, false);
    assert.equal(pill.textContent, 'Papers');
  }
  assert.equal(isExplicitWorkspace('s1', '/tmp/ws'), false);
  markExplicitWorkspace('s1', '/tmp/ws');
  assert.equal(isExplicitWorkspace('s1', '/tmp/ws'), true);
  assert.equal(isExplicitWorkspace('s1', '/tmp/other'), false);
});

test('pkg5-a #6: subagents.js shows Orchestrator, Verifier, Strategist up front and collapses remaining workers under "Advanced worker overrides"', async (t) => {
  const { makeEl, byId } = setupSimpleDom(t);
  globalThis.Option = function Option(label, value) {
    const o = makeEl('option');
    o.textContent = label;
    o.value = value;
    return o;
  };
  const builtinBox = makeEl('div', 'builtin-agents-list');
  const customBox = makeEl('div', 'custom-subagents-list');
  globalThis.__pkg5aSubTest = {
    async listSubagents() {
      return {
        builtin: [
          { role_key: 'orchestrator', name: 'Orchestrator', category: 'research', role: 'Lead', summary: 'Main', when: 'Always' },
          { role_key: 'full_verifier', name: 'Full Solution Verifier', category: 'research', role: 'Verifier', summary: 'Checks', when: 'Verified+' },
          { role_key: 'strategist', name: 'Research Strategist', category: 'research', role: 'Advisor', summary: 'Plans', when: 'Deep' },
          { role_key: 'compute_worker', name: 'Compute Worker', category: 'worker', role: 'SymPy', summary: 'Math', when: 'Calc' },
          { role_key: 'literature_worker', name: 'Literature Worker', category: 'worker', role: 'Sources', summary: 'Lit', when: 'Search' },
        ],
        custom: [],
      };
    },
    async getProviderSettings() { return { agent_models: {}, model_picker: {} }; },
    async getModels() { return { providers: [] }; },
    async updateProviderSettings(b) { return b; },
  };
  const apiUrl = dataUrl(`
    export const listSubagents = (...a) => globalThis.__pkg5aSubTest.listSubagents(...a);
    export const getProviderSettings = (...a) => globalThis.__pkg5aSubTest.getProviderSettings(...a);
    export const getModels = (...a) => globalThis.__pkg5aSubTest.getModels(...a);
    export const updateProviderSettings = (...a) => globalThis.__pkg5aSubTest.updateProviderSettings(...a);
  `);
  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const catalogUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'model_catalog_client.js')).href);
  const src = fs.readFileSync(path.join(assetsDir, 'subagents.js'), 'utf8')
    .replace("'/assets/api.js'", JSON.stringify(apiUrl))
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/model_catalog_client.js'", catalogUrl);
  t.after(() => { delete globalThis.__pkg5aSubTest; delete globalThis.Option; });
  const mod = await import(dataUrl(src));
  mod.initSubagents({});
  await mod.loadSubagents();

  assert.ok(byId.get('agent-model-orchestrator'));
  assert.ok(byId.get('agent-model-full_verifier'));
  assert.ok(byId.get('agent-model-strategist'));
  const adv = builtinBox.querySelector('details');
  assert.ok(adv, 'Advanced worker overrides disclosure must exist');
  assert.equal(adv.open, false, 'Advanced worker overrides must start collapsed');
  assert.match(adv.textContent, /Advanced worker overrides/);
  assert.ok(adv.querySelector('#agent-model-compute_worker'), 'Worker selects must live inside Advanced worker overrides');
  assert.ok(!customBox.hidden);
});

test('pkg5-a #2 & #5: Research #pipeline-bar hides when not running, Ctrl+\\ ignores non-Research, effort persistence works without #effort-popover', async (t) => {
  const { makeEl, docListeners } = setupSimpleDom(t);
  const shell = makeEl('div', 'app-shell');
  const canvasToggle = makeEl('button', 'canvas-toggle');
  let toggleClicks = 0;
  canvasToggle.addEventListener('click', () => { toggleClicks += 1; });
  const pipelineBar = makeEl('div', 'pipeline-bar');
  pipelineBar.hidden = true;
  makeEl('span', 'pipeline-round-badge');
  makeEl('span', 'pipeline-timer');
  const apiUrl = dataUrl('export {};');
  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const canvasUtilUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'workbench_canvas.js')).href);
  const wbSrc = fs.readFileSync(path.join(assetsDir, 'workbench.js'), 'utf8')
    .replace("'/assets/api.js'", JSON.stringify(apiUrl))
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/workbench_canvas.js'", canvasUtilUrl);
  const wbMod = await import(dataUrl(wbSrc));
  wbMod.initWorkbench();

  wbMod.startLivePipeline({});
  assert.equal(pipelineBar.hidden, false, 'startLivePipeline must show #pipeline-bar during a running turn');
  wbMod.finishLivePipeline('ok', { proof_entries: 2 });
  assert.equal(pipelineBar.hidden, true, 'finishLivePipeline must hide #pipeline-bar after turn finishes');
  wbMod.applySessionTelemetry({ proof_entries: 3 }, true);
  assert.equal(pipelineBar.hidden, true, 'applySessionTelemetry must keep #pipeline-bar hidden outside active run');

  shell.setAttribute('data-session-mode', 'solve');
  wbMod.setDrawerOpen('canvas', true);
  assert.equal(shell.getAttribute('data-canvas-open'), 'false');
  shell.setAttribute('data-session-mode', 'research');
  shell.setAttribute('data-mode-stage', 'explore');
  wbMod.setDrawerOpen('canvas', true);
  assert.equal(shell.getAttribute('data-canvas-open'), 'false');
  shell.removeAttribute('data-mode-stage');
  wbMod.setDrawerOpen('canvas', true);
  assert.equal(shell.getAttribute('data-canvas-open'), 'true');
  syncModeChrome('solve', { shell, setDrawerOpen: wbMod.setDrawerOpen });
  syncModeChrome('research', { shell, setDrawerOpen: wbMod.setDrawerOpen });
  assert.equal(shell.getAttribute('data-canvas-open'), 'false');

  const keydownFn = docListeners.get('keydown')[1];
  shell.setAttribute('data-session-mode', 'solve');
  keydownFn({ ctrlKey: true, key: '\\', defaultPrevented: false, preventDefault() {} });
  assert.equal(toggleClicks, 0, 'Ctrl+\\ must be a no-op outside Research');
  shell.setAttribute('data-session-mode', 'research');
  keydownFn({ ctrlKey: true, key: '\\', defaultPrevented: false, preventDefault() {} });
  assert.equal(toggleClicks, 1, 'Ctrl+\\ toggles Canvas in Research');

  // Effort persistence without #composer-effort-btn or #effort-popover
  const effMod = await import('../assets/effort_picker.js');
  let synced = null;
  effMod.initEffortPicker({ onEffortChanged: (e) => { synced = e; } });
  effMod.applySessionEffort('sess-a', null);
  effMod.setReasoningEffort('high');
  effMod.applySessionEffort('sess-b', null);
  effMod.setReasoningEffort('low');
  effMod.applySessionEffort('sess-a', { meta: { reasoning_effort: 'low' } });
  assert.equal(effMod.getReasoningEffort(), 'high');
  assert.equal(synced, 'high');

  const histEl = makeEl('details', 'session-literature');
  histEl.append(makeEl('summary'), makeEl('div', 'session-literature-list'));
  const srcLinks = fs.readFileSync(path.join(assetsDir, 'source_links.js'), 'utf8').replace("'/assets/math.js'", mathUrl);
  const linkUrl = JSON.stringify(dataUrl(srcLinks));
  const litSrc = fs.readFileSync(path.join(assetsDir, 'canvas_sources_search.js'), 'utf8')
    .replace("'/assets/api.js'", JSON.stringify(apiUrl))
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/source_links.js'", linkUrl);
  const { createLiteratureController } = await import(dataUrl(litSrc));
  const lit = createLiteratureController({
    getSessionId: () => 's1', getSessionRevision: () => 1,
    onAfterSearch: async () => {}, onOpenSource: () => {}, onWireProjectLibrary: () => {}, onNotify: () => {},
  });
  histEl.hidden = false; histEl.open = true;
  lit.renderSearchHistory([], 's1');
  assert.equal(histEl.hidden, true);
  assert.equal(histEl.open, false);
  lit.renderSearchHistory([{ title: 'Paper A', id: '2401.00001' }], 's1');
  assert.equal(histEl.hidden, false);
});
