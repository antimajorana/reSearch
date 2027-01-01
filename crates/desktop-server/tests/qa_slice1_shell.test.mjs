// Regression tests for qa-fix-1-shell (QA-01..04, 06, 08..18, 22, 52, 53 + QA-07/63 hooks).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

import {
  openRenameSessionModal,
  wirePostMessageBridge,
  wireSecondaryShellControls,
} from '../assets/app_topbar.js';
import { renderGuide } from '../assets/guide.js';
import { renderModelSettings } from '../assets/model_settings.js';
import { bindNewMenu, buildModeMenuEntries } from '../assets/new_menu.js';
import { createOcrSettingsPanel } from '../assets/ocr_settings.js';
import { renderUsagePanel } from '../assets/usage_tracker.js';
import { wireCanvasResizerAndViews } from '../assets/workbench_canvas.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(here, '..');
const assetsDir = path.join(crateRoot, 'assets');
const dataUrl = (code) => `data:text/javascript;base64,${Buffer.from(code, 'utf8').toString('base64')}`;

function makeFakeDom() {
  const byId = new Map(), winListeners = new Map();
  const makeEl = (tag = 'div', id = '') => {
    let text = '';
    const attrs = new Map(), classes = new Set(), listeners = new Map(), props = new Map();
    const node = {
      tagName: String(tag).toUpperCase(), id, parentNode: null, parentElement: null, children: [], dataset: {},
      style: { setProperty: (k, v) => props.set(k, String(v)), getPropertyValue: (k) => props.get(k) || '' },
      hidden: false, disabled: false, open: false, checked: false, title: '', value: '', type: '', name: '', placeholder: '',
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
      setAttribute(k, v) { attrs.set(k, String(v)); if (k === 'id') { this.id = String(v); byId.set(this.id, this); } if (k === 'class') this.className = v; },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      removeAttribute(k) { attrs.delete(k); },
      append(...nodes) { for (const n of nodes) { if (n && typeof n === 'object') { n.parentNode = this; n.parentElement = this; } this.children.push(n); } },
      appendChild(n) { this.append(n); return n; },
      replaceChildren(...nodes) { for (const c of this.children) if (c && typeof c === 'object') { c.parentNode = null; c.parentElement = null; } this.children = []; text = ''; this.append(...nodes); },
      contains(target) { return target === this || this.children.some((c) => c.contains?.(target)); },
      closest(sel) { let cur = this; while (cur) { if (sel === 'details:not([open])' && cur.tagName === 'DETAILS' && !cur.open) return cur; cur = cur.parentNode || cur.parentElement; } return null; },
      addEventListener(type, fn) { if (!listeners.has(type)) listeners.set(type, []); listeners.get(type).push(fn); },
      dispatch(type, ev = {}) { const e = { target: this, preventDefault() {}, stopPropagation() {}, ...ev }; for (const fn of [...(listeners.get(type) || [])]) fn(e); return e; },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
          if (sel.startsWith('#')) return n.id === sel.slice(1);
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const m = sel.match(/^\[([^=\]]+)="([^"]*)"\]$/);
          return m ? n.getAttribute(m[1]) === m[2] : n.tagName === sel.toUpperCase();
        };
        const walk = (n) => { for (const c of n.children || []) { if (match(c)) out.push(c); walk(c); } };
        walk(this);
        return out;
      },
      focus() { doc.activeElement = this; }, select() {}, showModal() { this.open = true; },
      close() { this.open = false; this.dispatch('close'); },
    };
    if (id) byId.set(id, node);
    return node;
  };

  const body = makeEl('body');
  const doc = {
    body,
    activeElement: body,
    createElement: (tag) => makeEl(tag),
    createElementNS: (_ns, tag) => makeEl(tag),
    getElementById: (id) => byId.get(id) || null,
    querySelector: (sel) => body.querySelector(sel),
    querySelectorAll: (sel) => body.querySelectorAll(sel),
    addEventListener() {},
    dispatchEvent() {},
  };
  const win = {
    innerWidth: 1440,
    location: { origin: 'http://127.0.0.1:8080' },
    localStorage: { getItem: () => null, setItem() {} },
    addEventListener(type, fn) {
      if (!winListeners.has(type)) winListeners.set(type, []);
      winListeners.get(type).push(fn);
    },
    dispatch(type, ev = {}) {
      for (const fn of [...(winListeners.get(type) || [])]) fn(ev);
    },
  };
  return { doc, win, makeEl, byId };
}

test('QA-01, QA-02, QA-08: postMessage guard, narrow rail focus, and rename modal focus restoration', (t) => {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const { doc, win, makeEl } = makeFakeDom();
  globalThis.document = doc;
  globalThis.window = win;
  t.after(() => { globalThis.document = prevDoc; globalThis.window = prevWin; });

  // QA-01: postMessage select-tab blocked behind Projects overview and non-Research mode stages
  const shell = makeEl('div', 'app-shell');
  shell.setAttribute('data-session-mode', 'research');
  shell.setAttribute('data-rail-open', 'false');
  const selectedTabs = [];
  wirePostMessageBridge({ onSelectTab: (tab) => selectedTabs.push(tab) });

  shell.setAttribute('data-project-overview', 'true');
  win.dispatch('message', { origin: win.location.origin, data: { type: 're-search:select-tab', tab: 'tab-sources' } });
  assert.deepEqual(selectedTabs, []);

  shell.removeAttribute('data-project-overview');
  shell.setAttribute('data-mode-stage', 'explore');
  win.dispatch('message', { origin: win.location.origin, data: { type: 're-search:select-tab', tab: 'tab-sources' } });
  assert.deepEqual(selectedTabs, []);

  shell.removeAttribute('data-mode-stage');
  win.dispatch('message', { origin: win.location.origin, data: { type: 're-search:select-tab', tab: 'tab-sources' } });
  assert.deepEqual(selectedTabs, ['tab-sources']);

  // QA-02: narrow rail open focuses visible #new-investigation-btn (never hidden #new-research-btn)
  win.innerWidth = 720;
  const railToggle = makeEl('button', 'rail-toggle');
  const railClose = makeEl('button', 'rail-close-btn');
  const invBtn = makeEl('button', 'new-investigation-btn');
  const moreMenu = makeEl('details', 'rail-more-menu');
  const newResBtn = makeEl('button', 'new-research-btn');
  moreMenu.append(newResBtn);
  doc.body.append(railToggle, railClose, invBtn, moreMenu);
  wireSecondaryShellControls({
    el: { shell, railToggle, railClose, newBtn: newResBtn },
    state: { theme: 'light' },
    setDrawerOpen: (d, o) => shell.setAttribute(`data-${d}-open`, String(o)),
  });
  railToggle.dispatch('click');
  assert.equal(doc.activeElement, invBtn);

  // If #new-investigation-btn is hidden, falls back to #rail-close-btn (never #new-research-btn)
  shell.setAttribute('data-rail-open', 'false');
  invBtn.hidden = true;
  railToggle.dispatch('click');
  assert.equal(doc.activeElement, railClose);

  // QA-08: rename modal resolves menu item opener to #topbar-session-menu-btn and restores focus on close
  const menu = makeEl('details', 'topbar-session-menu');
  const menuBtn = makeEl('summary', 'topbar-session-menu-btn');
  const archiveItem = makeEl('button', 'topbar-archive-btn');
  const titleRenameBtn = makeEl('button', 'topbar-title-rename-btn');
  menu.open = true;
  menu.append(menuBtn, archiveItem);
  const dlg = makeEl('dialog', 'rename-session-dialog');
  makeEl('form', 'rename-session-form');
  makeEl('input', 'rename-session-input');
  makeEl('p', 'rename-dialog-status');
  makeEl('button', 'rename-save-btn');
  const closeBtn = makeEl('button', 'rename-close-btn');
  makeEl('button', 'rename-cancel-btn');

  archiveItem.focus();
  openRenameSessionModal({ currentTitle: 'Alpha', onSave: async () => {} });
  assert.equal(menu.open, false);
  assert.equal(dlg.open, true);
  closeBtn.dispatch('click');
  assert.equal(dlg.open, false);
  assert.equal(doc.activeElement, menuBtn);

  titleRenameBtn.focus();
  openRenameSessionModal({ currentTitle: 'Alpha', onSave: async () => {} });
  dlg.close();
  assert.equal(doc.activeElement, titleRenameBtn);
});

test('QA-03, QA-18, QA-22, QA-53: app_sse 401 probe, effort persist:false, in-flight stop guard, Explore SSE forwarding', async (t) => {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const prevEventSource = globalThis.EventSource;
  const prevStages = globalThis.__reSearchModeStages;
  const { doc, win } = makeFakeDom();
  globalThis.document = doc;
  globalThis.window = win;
  globalThis.EventSource = { CLOSED: 2, CONNECTING: 0, OPEN: 1 };

  const statusCalls = [];
  const toasts = [];
  const stopCalls = [];
  const effortCalls = [];
  const exploreEvents = [];
  let onModelSelectedCb = null;
  let sseHandlers = null;
  let sseSource = { readyState: 2, close() {} };

  globalThis.__reSearchModeStages = {
    getExploreController: () => ({ handleSseEvent: (ev) => exploreEvents.push(ev) }),
  };

  t.after(() => {
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
    globalThis.EventSource = prevEventSource;
    globalThis.__reSearchModeStages = prevStages;
  });

  globalThis.__qaSseStub = {
    statusCalls, toasts, stopCalls, effortCalls,
    setModelSelected: (fn) => { onModelSelectedCb = fn; },
    openEvents: (_id, h) => { sseHandlers = h; return sseSource; },
  };
  t.after(() => { delete globalThis.__qaSseStub; });

  const stubMap = {
    '/assets/api.js': 'export const getCsrfToken = () => "tok-x"; export const stopTurn = async (id) => { globalThis.__qaSseStub.stopCalls.push(id); }; export const openSessionEvents = (id, h) => globalThis.__qaSseStub.openEvents(id, h); export const getSession = async () => ({});',
    '/assets/investigation.js': 'export const initInvestigation = () => {}; export const showInvestigationSession = () => {}; export const refreshInvestigation = () => {};',
    '/assets/math.js': 'export const renderMathTextInto = () => {};',
    '/assets/stream.js': 'export const appendAssistantMessage = () => {}; export const appendWarningLine = () => {}; export const finalizeLiveAssistant = () => {}; export const finalizeLiveOnError = () => {}; export const finalizeLiveThinking = () => {}; export const handleRoundReset = () => {}; export const handleTextDelta = () => {}; export const handleThinkingDelta = () => {}; export const handleToolTrace = () => {}; export const refreshEmptyHeroIfVisible = () => {}; export const renderApprovalCard = () => null; export const renderSessionStream = () => {}; export const resetLiveTurnState = () => {}; export const resolveApprovalCard = () => {}; export const setStreamStatus = (m, t) => globalThis.__qaSseStub.statusCalls.push([m, t]);',
    '/assets/composer.js': 'export const getComposerOptions = () => ({}); export const reuseComposerPrompt = () => {}; export const setComposerBusy = () => {}; export const setComposerPrompt = () => {}; export const setComposerRoute = () => {};',
    '/assets/model_picker.js': 'export const applySession = () => {}; export const getModelChoice = () => null; export const initModelPicker = (o) => { globalThis.__qaSseStub.setModelSelected(o.onModelSelected); }; export const loadModels = async () => {}; export const noModelReason = () => ""; export const setComposerEffort = () => {};',
    '/assets/connect.js': 'export const initConnect = () => {}; export const openConnect = () => {};',
    '/assets/effort_picker.js': 'export const initEffortPicker = () => {}; export const setAllowedEfforts = () => {}; export const setReasoningEffort = (e, o) => globalThis.__qaSseStub.effortCalls.push([e, o]);',
    '/assets/guide.js': 'export const renderGuide = () => {};',
    '/assets/subagents.js': 'export const initSubagents = () => {}; export const loadSubagents = () => {};',
    '/assets/canvas_latex.js': 'export const initLatexCanvas = () => {}; export const refreshWorkspaceFiles = async () => {};',
    '/assets/canvas_dag.js': 'export const initDagCanvas = () => {}; export const refreshDag = async () => {};',
    '/assets/canvas_sources.js': 'export const askInExplain = () => {}; export const initSourcesAndSidetalk = () => {}; export const loadSessionSources = async () => {}; export const openSessionSource = () => {};',
    '/assets/projects.js': 'export const promoteProjectStep = () => {};',
    '/assets/project_library.js': 'export const addSessionSourceToLibrary = () => {};',
    '/assets/hitl.js': 'export const appendSteerBadge = () => {}; export const renderCheckpointCard = () => {}; export const resolveCheckpointCard = () => {};',
    '/assets/workbench.js': 'export const finishLivePipeline = () => {}; export const refreshConnectionBadge = async () => {}; export const refreshConventionsState = async () => {}; export const setDrawerOpen = () => {}; export const setRigorPreset = () => {}; export const updateCanvasTabCounts = () => {}; export const updatePipelineFromEvent = () => {};',
    '/assets/session_rail.js': 'export const formatBuiltinToolWarning = () => ""; export const renderSessionGrantsPill = () => {}; export const showToast = (m) => globalThis.__qaSseStub.toasts.push(m);',
  };
  let src = fs.readFileSync(path.join(assetsDir, 'app_sse.js'), 'utf8');
  for (const [k, v] of Object.entries(stubMap)) src = src.replaceAll(`'${k}'`, JSON.stringify(dataUrl(v)));
  const mod = await import(dataUrl(src));

  // QA-18: onModelSelected does NOT persist effort
  mod.initAuxPanels({ state: { tabCounts: {} } });
  onModelSelectedCb({ efforts: [{ id: 'high' }], effort: 'high' });
  assert.deepEqual(effortCalls[effortCalls.length - 1], ['high', { silent: true, persist: false }]);

  // QA-22: stop during in-flight sendMessage defers without calling api.stopTurn
  let stopDeferred = 0;
  const okDeferred = await mod.handleStopTurnAction({
    getActiveSessionId: () => 's-22',
    isSendingTurn: (id) => id === 's-22',
    requestStopDuringSend: () => { stopDeferred += 1; },
    getSelection: () => 1,
    getTurnRevision: () => 1,
  });
  assert.equal(okDeferred, true);
  assert.equal(stopDeferred, 1);
  assert.deepEqual(stopCalls, []);

  // QA-03 + QA-53: CLOSED EventSource probes 401; idea.*/evidence.* forwarded to Explore controller
  let activeSource = null;
  const ctx = {
    el: { grantsPill: null, sessionTitle: null },
    closeSse() {},
    getSelection: () => 1,
    getActiveSessionId: () => 's-exp',
    getEventSource: () => activeSource,
    setEventSource: (s) => { activeSource = s; },
    getTurnRevision: () => 1,
    bumpTurnRevision() {},
    getTitleRevision: () => 1,
    bumpTitleRevision() {},
    getSessions: () => [],
    renderSessionList() {},
    refreshSessionList: async () => {},
    isPipelineAllowed: () => false,
    fetch: async () => ({ status: 401 }),
  };
  mod.connectSessionSse(ctx, 's-exp');
  sseHandlers.session_event({ kind: 'idea.search.done', data: { count: 4 } });
  sseHandlers.session_event({ kind: 'evidence.recorded', payload: { paper: 'arxiv:2401.00001' } });
  assert.deepEqual(exploreEvents, [
    { kind: 'idea.search.done', payload: { count: 4 } },
    { kind: 'evidence.recorded', payload: { paper: 'arxiv:2401.00001' } },
  ]);

  sseSource.readyState = 2;
  sseHandlers.error();
  await new Promise((r) => setTimeout(r, 15));
  assert.ok(toasts.some((m) => m.includes('Session token expired — reopen from re-search desktop')));
  assert.ok(statusCalls.some(([m, tone]) => m === 'Session token expired — reopen from re-search desktop' && tone === 'err'));
});

test('QA-06, QA-09, QA-10, QA-11, QA-12, QA-13: menu disabled state, canvas wide disable, projects CSS, guide, focus preserve, plain usage copy', (t) => {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const prevGetComp = globalThis.getComputedStyle;
  const { doc, win, makeEl } = makeFakeDom();
  globalThis.document = doc;
  globalThis.window = win;
  globalThis.getComputedStyle = (node) => node.style;
  t.after(() => {
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
    globalThis.getComputedStyle = prevGetComp;
  });

  // QA-06: bindNewMenu sets title & mode-disabled on unbuilt entry
  const menuWrap = makeEl('div');
  const solveBtn = makeEl('button', 'new-solve-btn');
  menuWrap.append(solveBtn);
  bindNewMenu(menuWrap, { entries: buildModeMenuEntries({ solveBuilt: false }) });
  assert.equal(solveBtn.disabled, true);
  assert.equal(solveBtn.classList.contains('mode-disabled'), true);
  assert.match(solveBtn.title, /not built yet/i);

  // QA-09: #canvas-wide-btn disabled with tooltip when maxCanvas <= 520, enabled when wider
  const shell = makeEl('div', 'app-shell');
  shell.setAttribute('data-rail-open', 'true');
  const wideBtn = makeEl('button', 'canvas-wide-btn');
  win.innerWidth = 1100; // 1100 - 264 - 460 = 376 -> maxCanvas = 460 <= 520
  wireCanvasResizerAndViews({});
  assert.equal(wideBtn.disabled, true);
  assert.match(wideBtn.title, /unavailable/i);
  win.innerWidth = 1440;
  win.dispatch('resize');
  assert.equal(wideBtn.disabled, false);

  // QA-10: projects.css hides rename button & session usage line
  const projCss = fs.readFileSync(path.join(assetsDir, 'projects.css'), 'utf8');
  assert.match(projCss, /#app-shell\[data-project-overview="true"\]\s+#topbar-title-rename-btn/);
  assert.match(projCss, /#app-shell\[data-project-overview="true"\]\s+#session-usage-line/);

  // QA-11: guide.js updated copy (DOM nodes, zero innerHTML)
  const guideHost = makeEl('div', 'settings-guide-content');
  const collectText = (n) => (n ? `${n.textContent || ''}${(n.children || []).map(collectText).join('')}` : '');
  renderGuide();
  const guideText = collectText(guideHost);
  assert.match(guideText, /Choose provider, model, and reasoning effort beside Send\./);
  assert.doesNotMatch(guideText, /Adjust its reasoning effort under/);

  // QA-12: model_settings preserves active focus across re-renders (both id and data-model-key)
  const modelsHost = makeEl('div', 'settings-models-content');
  const snap = {
    providers: [{
      id: 'openai', short_label: 'OpenAI', source: 'live',
      catalog: [{ id: 'gpt-6', base_id: 'gpt-6', label: 'GPT-6', is_latest: true, efforts: [] }],
    }],
    pickerSettings: { show_older: false, enabled: {} },
  };
  renderModelSettings(modelsHost, snap, {});
  modelsHost.querySelector('#models-show-older-toggle').focus();
  renderModelSettings(modelsHost, snap, {});
  assert.equal(doc.activeElement.id, 'models-show-older-toggle');

  const modelCb = modelsHost.querySelector('[data-model-key="openai::gpt-6"]');
  modelCb.focus();
  renderModelSettings(modelsHost, snap, {});
  assert.equal(doc.activeElement.getAttribute('data-model-key'), 'openai::gpt-6');

  // QA-13: usage_tracker plain language intro
  const usageHost = makeEl('div');
  renderUsagePanel(usageHost, { totals: {}, by_provider_model: [], by_day: [], by_session: [] });
  assert.doesNotMatch(usageHost.textContent, /model\.attempt/);
});

test('QA-04, QA-07/63, QA-52: app.js hooks, index.html 6 tabs + OCR + Library dialog lifecycle, getSessionTitle, ocr_settings', async () => {
  const appJs = fs.readFileSync(path.join(assetsDir, 'app.js'), 'utf8');
  assert.match(appJs, /syncTopbarSessionMenu\s*\(\s*topbarMenuEls\(el\)/);
  assert.match(appJs, /fileAndRefresh\s*:/);
  assert.match(appJs, /selectById\s*:/);
  assert.match(appJs, /stopRequestedDuringSend/);

  const html = fs.readFileSync(path.join(assetsDir, 'index.html'), 'utf8');
  const settingsTabs = html.match(/id="settings-tab-[a-z]+"/g) || [];
  assert.equal(settingsTabs.length, 6, `expected exact 6 settings tabs, got ${settingsTabs.length}`);
  assert.match(html, /id="ocr-settings-host"/);
  assert.match(html, /id="open-library-btn"/);
  assert.match(html, /<dialog id="library-dialog"/);
  assert.match(html, /src="\/assets\/library_dialog\.js"/);

  const assetsTable = fs.readFileSync(path.join(crateRoot, 'src', 'assets_table.rs'), 'utf8');
  assert.match(assetsTable, /"\/assets\/library_dialog\.js"/);

  const libDlgSrc = fs.readFileSync(path.join(assetsDir, 'library_dialog.js'), 'utf8');
  assert.ok(libDlgSrc.split(/\r?\n/).length <= 200, 'library_dialog.js must be <= 200 lines');
  assert.doesNotMatch(libDlgSrc, /\.innerHTML\b|\.outerHTML\b|insertAdjacentHTML\b/);

  const prevDoc = globalThis.document;
  const { doc, makeEl } = makeFakeDom();
  globalThis.document = doc;
  try {
    const panel = createOcrSettingsPanel({ initial: { available: false } });
    for (const field of ['tesseract_path', 'tessdata_dir', 'langs']) {
      const inp = panel.element.querySelector(`[data-ocr-field="${field}"]`);
      assert.ok(inp.classList.contains('text-input'), `${field} must have .text-input`);
      assert.ok(inp.getAttribute('aria-label'), `${field} must have aria-label`);
    }
    assert.ok(panel.element.querySelector('[data-ocr-action="refresh"]').classList.contains('pill-btn'));
    assert.ok(panel.element.querySelector('[data-ocr-action="save"]').classList.contains('pill-btn'));

    // Behavioral test of library_dialog.js & mountLibraryPane getSessionTitle
    const { initLibraryDialog } = await import(pathToFileURL(path.join(assetsDir, 'library_dialog.js')).href);
    const { mountLibraryPane } = await import(pathToFileURL(path.join(assetsDir, 'library.js')).href);
    const more = makeEl('details', 'rail-more-menu'), summary = makeEl('summary'), openLibBtn = makeEl('button', 'open-library-btn');
    more.open = true; more.append(summary, openLibBtn);
    const libDlg = makeEl('dialog', 'library-dialog'), libClose = makeEl('button', 'library-close-btn');
    const libHost = makeEl('div', 'library-dialog-host'), titleEl = makeEl('h1', 'active-session-title');
    libDlg.append(libClose, libHost); doc.body.append(more, libDlg, titleEl);

    let mountedOpts = null; const selected = [];
    initLibraryDialog({
      document: doc, mountLibraryPane: (_h, o) => { mountedOpts = o; return { loadPapers: async () => [] }; },
      getRail: () => ({
        getSessionTitle: (sid) => (sid === 's-1' ? 'Gauge Study' : ''), getActiveSessionId: () => 's-1',
        getActiveSessionMode: () => 'research', selectById: (sid) => { selected.push(sid); titleEl.focus(); },
      }),
    });
    openLibBtn.focus(); openLibBtn.dispatch('click');
    assert.equal(more.open, false); assert.equal(libDlg.open, true); assert.equal(doc.activeElement, libClose);
    assert.equal(mountedOpts.getSessionTitle('s-1'), 'Gauge Study');
    libClose.dispatch('click');
    assert.equal(libDlg.open, false); assert.equal(doc.activeElement, summary);
    // Browsers fire 'close' in a later task, and Playwright can read activeElement before it runs:
    // Escape ('cancel') must return focus to the More summary synchronously, and only once.
    libDlg.close = function close() { this.open = false; setTimeout(() => this.dispatch('close'), 0); };
    openLibBtn.focus(); openLibBtn.dispatch('click'); assert.equal(doc.activeElement, libClose);
    libDlg.dispatch('cancel');
    assert.equal(libDlg.open, false); assert.equal(doc.activeElement, summary, 'Escape restores focus before the close event');

    openLibBtn.focus(); openLibBtn.dispatch('click'); mountedOpts.onOpenSession('s-1');
    assert.deepEqual(selected, ['s-1']); assert.equal(doc.activeElement, titleEl);

    const detail = {
      paper: { key: 'arxiv:2401.00001', title: 'Test Paper', authors: ['Ada'], year: 2024 },
      source_items: [], fulltext: [], findings: [{ role: 'read', session_id: 's-1', quote: 'Q' }],
      seen: [{ session_id: 's-1', role: 'read' }],
    };
    const hostNamed = makeEl('div');
    const paneNamed = mountLibraryPane(hostNamed, {
      autoLoad: false, requestJson: async () => detail, listProjects: async () => ({ projects: [] }),
      getSessionTitle: (sid) => (sid === 's-1' ? 'Gauge Study' : ''),
    });
    await paneNamed.openPaperDetail('arxiv:2401.00001');
    assert.match(hostNamed.textContent, /Gauge Study \(read\)/);
  } finally {
    globalThis.document = prevDoc;
  }
});
