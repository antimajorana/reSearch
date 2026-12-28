// WP5-A regression tests: App Shell, Top Bar, Rail, Composer, Mode Deduplication & asset registration.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

import {
  activateCanvasTab,
  initTopbarSessionMenu,
  syncModeChrome,
  syncTopbarSessionMenu,
  topbarMenuEls,
} from '../assets/app_topbar.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(here, '..');
const assetsDir = path.join(crateRoot, 'assets');

function makeFakeDom() {
  const byId = new Map();
  const docListeners = new Map();

  const makeEl = (tag = 'div', id = '') => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const node = {
      tagName: String(tag).toUpperCase(),
      id,
      parentElement: null,
      children: [],
      options: [],
      dataset: {},
      style: {},
      hidden: false,
      disabled: false,
      open: false,
      tabIndex: 0,
      title: '',
      value: '',
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
        toggle: (c, force) => {
          const next = force === undefined ? !classes.has(c) : Boolean(force);
          if (next) classes.add(c);
          else classes.delete(c);
          return next;
        },
      },
      get textContent() { return text; },
      set textContent(v) { text = String(v ?? ''); },
      setAttribute(k, v) { attrs.set(k, String(v)); },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      removeAttribute(k) { attrs.delete(k); },
      append(...nodes) {
        for (const n of nodes) {
          if (n && typeof n === 'object') n.parentElement = this;
          this.children.push(n);
        }
      },
      replaceChildren(...nodes) {
        this.children = [];
        text = '';
        this.append(...nodes);
      },
      contains(target) {
        if (target === this) return true;
        return this.children.some((c) => c.contains?.(target));
      },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      dispatch(type, ev = {}) {
        const event = {
          prevented: false,
          stopped: false,
          preventDefault() { this.prevented = true; },
          stopPropagation() { this.stopped = true; },
          target: this,
          ...ev,
        };
        for (const fn of listeners.get(type) || []) fn(event);
        return event;
      },
      focus() { doc.activeElement = this; },
    };
    if (id) byId.set(id, node);
    return node;
  };

  const doc = {
    activeElement: null,
    getElementById: (id) => byId.get(id) || null,
    querySelectorAll: () => [],
    addEventListener(type, fn) {
      if (!docListeners.has(type)) docListeners.set(type, []);
      docListeners.get(type).push(fn);
    },
    dispatchDoc(type, ev = {}) {
      for (const fn of docListeners.get(type) || []) fn(ev);
    },
  };

  return { doc, makeEl, byId };
}

async function importSessionRail() {
  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
  const src = fs
    .readFileSync(path.join(assetsDir, 'session_rail.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/rich_render.js'", richUrl);
  return import(`data:text/javascript;base64,${Buffer.from(src).toString('base64')}`);
}

test('index.html & assets.rs: WP5-A removals, session overflow menu, and split module registration', () => {
  const indexHtml = fs.readFileSync(path.join(assetsDir, 'index.html'), 'utf8');
  const assetsRs = fs.readFileSync(path.join(crateRoot, 'src', 'assets.rs'), 'utf8');
  const appJs = fs.readFileSync(path.join(assetsDir, 'app.js'), 'utf8');
  const topbarJs = fs.readFileSync(path.join(assetsDir, 'app_topbar.js'), 'utf8');
  const sseJs = fs.readFileSync(path.join(assetsDir, 'app_sse.js'), 'utf8');

  // Removed clutter elements including #home-explore-card
  assert.doesNotMatch(indexHtml, /id="composer-connect"/, '#composer-connect must be removed');
  assert.doesNotMatch(indexHtml, /id="home-explore-card"/, '#home-explore-card must be removed');
  assert.doesNotMatch(indexHtml, /id="topbar-stop-btn"/, 'redundant #topbar-stop-btn must be removed');

  // Top-bar overflow menu groups Archive + Delete; single rename control lives beside title
  const menuMatch = indexHtml.match(/<details id="topbar-session-menu"[\s\S]*?<\/details>/);
  assert.ok(menuMatch, '#topbar-session-menu disclosure must exist');
  assert.match(menuMatch[0], /id="topbar-session-menu-btn"[\s\S]*?>⋯</);
  assert.doesNotMatch(indexHtml, /id="topbar-rename-btn"/, 'duplicate #topbar-rename-btn must be removed');
  assert.match(indexHtml, /id="topbar-title-rename-btn"/, 'single #topbar-title-rename-btn must remain');
  assert.match(menuMatch[0], /id="topbar-archive-btn"/);
  assert.match(menuMatch[0], /id="topbar-delete-btn"/);

  // Rail folder filter hidden by default with compact manage action
  assert.match(indexHtml, /<select id="session-folder-filter"[^>]*\bhidden\b/);
  assert.match(indexHtml, /id="manage-session-folders"/);

  // Grants pill starts hidden
  assert.match(indexHtml, /<button id="session-grants-pill"[^>]*\bhidden\b/);

  // Compact research-options disclosure remains
  assert.match(indexHtml, /<details id="research-options">/);

  // Split app.js modules registered in assets.rs and within line limits
  assert.match(assetsRs, /"\/assets\/app_topbar\.js"/);
  assert.match(assetsRs, /"\/assets\/app_sse\.js"/);
  assert.ok(appJs.split(/\r?\n/).length <= 550, `app.js must be <= 550 lines, got ${appJs.split(/\r?\n/).length}`);
  assert.ok(topbarJs.split(/\r?\n/).length <= 550, 'app_topbar.js must be <= 550 lines');
  assert.ok(sseJs.split(/\r?\n/).length <= 550, 'app_sse.js must be <= 550 lines');
  assert.doesNotMatch(appJs, /\.innerHTML\s*=/, 'app.js must not write innerHTML');
  assert.doesNotMatch(topbarJs, /\.innerHTML\s*=/, 'app_topbar.js must not write innerHTML');

  // Zero raw internal IDs in user-facing labels
  for (const forbidden of ['max_turns', 'final_different_model_review', 'solve.done', 'proof.entry']) {
    assert.ok(!indexHtml.includes(forbidden), `index.html must not expose raw internal ID ${forbidden}`);
  }
});

test('syncModeChrome hides Canvas, #tab-dag, #pipeline-bar & #stream-status-pill outside Research and keeps them in Research', (t) => {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const { doc, makeEl } = makeFakeDom();
  globalThis.document = doc;
  globalThis.window = { innerWidth: 1400 };
  t.after(() => {
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
  });

  const shell = makeEl('div', 'app-shell');
  const canvasToggle = makeEl('button', 'canvas-toggle');
  const canvasDrawer = makeEl('aside', 'canvas-drawer');
  const canvasResizer = makeEl('div', 'canvas-resizer');
  const tabLatex = makeEl('button', 'tab-latex');
  const panelLatex = makeEl('section', 'panel-latex');
  const tabDag = makeEl('button', 'tab-dag');
  const panelDag = makeEl('section', 'panel-dag');
  const tabSources = makeEl('button', 'tab-sources');
  const panelSources = makeEl('section', 'panel-sources');
  const tabExplain = makeEl('button', 'tab-sidetalk');
  const panelExplain = makeEl('section', 'panel-sidetalk');
  const pipelineBar = makeEl('div', 'pipeline-bar');
  const statusPill = makeEl('span', 'stream-status-pill');

  // Research session: DAG tab active & visible, Canvas & pipeline/status allowed
  activateCanvasTab('tab-dag', { shell });
  pipelineBar.hidden = false;
  syncModeChrome('research', { shell });
  assert.equal(canvasToggle.hidden, false);
  assert.equal(canvasDrawer.hidden, false);
  assert.equal(canvasResizer.hidden, false);
  assert.equal(tabDag.hidden, false);
  assert.equal(tabDag.classList.contains('is-active'), true);
  assert.equal(panelDag.classList.contains('is-active'), true);
  assert.equal(pipelineBar.hidden, false);
  assert.equal(statusPill.hidden, false);

  // Switch into Solve, Investigate, and Explore: Canvas closes & hides, active tab resets away from DAG, activateCanvasTab returns null
  for (const [mode, expectedMode] of [['solve', 'solve'], ['investigation', 'investigate'], ['explore', 'explore']]) {
    syncModeChrome('research', { shell });
    activateCanvasTab('tab-dag', { shell });
    pipelineBar.hidden = false;
    const drawerCalls = [];
    syncModeChrome(mode, { shell, setDrawerOpen: (drawer, open) => drawerCalls.push([drawer, open]) });
    assert.equal(shell.getAttribute('data-session-mode'), expectedMode);
    assert.deepEqual(drawerCalls, [['canvas', false]]);
    assert.equal(canvasToggle.hidden, true);
    assert.equal(canvasDrawer.hidden, true);
    assert.equal(canvasResizer.hidden, true);
    assert.equal(tabDag.hidden, true);
    assert.equal(tabDag.classList.contains('is-active'), false);
    assert.equal(panelDag.classList.contains('is-active'), false);
    assert.equal(tabLatex.classList.contains('is-active'), true);
    assert.equal(panelLatex.classList.contains('is-active'), true);
    assert.equal(activateCanvasTab('tab-dag', { shell }), null);
    assert.equal(tabSources.classList.contains('is-active'), false);
    assert.equal(tabExplain.classList.contains('is-active'), false);
    assert.equal(panelSources.classList.contains('is-active'), false);
    assert.equal(panelExplain.classList.contains('is-active'), false);
    assert.equal(pipelineBar.hidden, true);
    assert.equal(statusPill.hidden, true);
  }
});

test('#7 layout.css and app.js keep Canvas closed by default and hide it in Solve, Investigate, and Explore', () => {
  const layoutCss = fs.readFileSync(path.join(assetsDir, 'layout.css'), 'utf8');
  const appJs = fs.readFileSync(path.join(assetsDir, 'app.js'), 'utf8');
  assert.match(layoutCss, /#app-shell:is\([^)]*\[data-session-mode="solve"\][^)]*\[data-session-mode="investigate"\][^)]*\[data-session-mode="explore"\][^)]*\)\s+:is\(#canvas-toggle,\s*#canvas-drawer,\s*#canvas-resizer/);
  assert.match(appJs, /if\s*\(!canvasManuallySet\)\s*setDrawerOpen\('canvas',\s*false\)/);
  assert.match(appJs, /if\s*\(next\s*!==\s*'research'\)\s*canvasManuallySet\s*=\s*false;/);
});

test('topbar ⋯ session menu groups Archive & Delete with single rename control and Escape/focus support', (t) => {
  const prevDoc = globalThis.document;
  const { doc, makeEl } = makeFakeDom();
  globalThis.document = doc;
  t.after(() => { globalThis.document = prevDoc; });

  const menuEl = makeEl('details', 'topbar-session-menu');
  const triggerEl = makeEl('summary', 'topbar-session-menu-btn');
  const titleRenameBtn = makeEl('button', 'topbar-title-rename-btn');
  const archiveBtn = makeEl('button', 'topbar-archive-btn');
  const deleteBtn = makeEl('button', 'topbar-delete-btn');
  const outsideBtn = makeEl('button', 'outside-btn');
  menuEl.append(triggerEl, archiveBtn, deleteBtn);

  const wiredEls = topbarMenuEls({
    topbarSessionMenu: menuEl, topbarSessionMenuBtn: triggerEl,
    topbarTitleRenameBtn: titleRenameBtn, topbarArchiveBtn: archiveBtn, topbarDeleteBtn: deleteBtn,
  });
  assert.equal('renameBtn' in wiredEls, false, 'topbarMenuEls must expose only titleRenameBtn');
  assert.equal(wiredEls.titleRenameBtn, titleRenameBtn);

  let archived = 0;
  let deleted = 0;
  initTopbarSessionMenu({
    menuEl, triggerEl, archiveBtn, deleteBtn,
    onArchive: () => { archived += 1; },
    onDelete: () => { deleted += 1; },
  });

  // Blank state hides menu and title rename button
  syncTopbarSessionMenu(wiredEls, null);
  assert.equal(menuEl.hidden, true);
  assert.equal(titleRenameBtn.hidden, true);

  // Active session shows menu with Archive/Delete items and single title rename button
  syncTopbarSessionMenu(wiredEls, { id: 's1', archived: false });
  assert.equal(menuEl.hidden, false);
  assert.equal(titleRenameBtn.hidden, false);
  assert.equal(archiveBtn.textContent, 'Archive chat');

  // #19: toggle syncs aria-expanded on trigger
  menuEl.open = true;
  menuEl.dispatch('toggle');
  assert.equal(triggerEl.getAttribute('aria-expanded'), 'true');
  menuEl.open = false;
  menuEl.dispatch('toggle');
  assert.equal(triggerEl.getAttribute('aria-expanded'), 'false');

  // Escape closes open menu and returns focus to trigger
  menuEl.open = true;
  archiveBtn.focus();
  const esc = menuEl.dispatch('keydown', { key: 'Escape' });
  assert.equal(esc.prevented, true);
  assert.equal(esc.stopped, true);
  assert.equal(menuEl.open, false);
  assert.equal(doc.activeElement, triggerEl);

  // #16: inside pointerdown keeps open; outside focusin and synthetic click without pointerdown close menu
  menuEl.open = true;
  doc.dispatchDoc('pointerdown', { target: archiveBtn });
  assert.equal(menuEl.open, true);
  doc.dispatchDoc('focusin', { target: outsideBtn });
  assert.equal(menuEl.open, false);

  menuEl.open = true;
  doc.dispatchDoc('click', { target: outsideBtn });
  assert.equal(menuEl.open, false);

  // Clicking Archive/Delete closes menu and invokes handlers
  menuEl.open = true;
  archiveBtn.dispatch('click');
  assert.equal(menuEl.open, false);
  assert.equal(archived, 1);

  menuEl.open = true;
  deleteBtn.dispatch('click');
  assert.equal(menuEl.open, false);
  assert.equal(deleted, 1);

  // Archived session shows Restore label
  syncTopbarSessionMenu(wiredEls, { id: 's1', archived: true });
  assert.equal(archiveBtn.textContent, 'Restore chat');
});

test('opening the session actions before a delayed refresh preserves the menu and focus', async (t) => {
  const previous = globalThis.document;
  const { doc, makeEl } = makeFakeDom();
  globalThis.document = doc;
  t.after(() => { globalThis.document = previous; });

  const menuEl = makeEl('details');
  const triggerEl = makeEl('summary');
  const archiveBtn = makeEl('button');
  menuEl.append(triggerEl, archiveBtn);
  const els = { menuEl, triggerEl, archiveBtn, skipTitle: true };
  initTopbarSessionMenu(els);

  syncTopbarSessionMenu(els, { id: 'previous' });
  menuEl.open = true;
  syncTopbarSessionMenu(els, { id: 'selected' });
  assert.equal(menuEl.open, false);

  let finishRefresh;
  const refreshed = new Promise((resolve) => { finishRefresh = resolve; })
    .then((session) => syncTopbarSessionMenu(els, session));
  menuEl.open = true;
  menuEl.dispatch('toggle');
  archiveBtn.focus();

  finishRefresh({ id: 'selected', archived: true });
  await refreshed;
  assert.equal(archiveBtn.textContent, 'Restore chat');
  assert.equal(menuEl.open, true);
  assert.equal(triggerEl.getAttribute('aria-expanded'), 'true');
  assert.equal(doc.activeElement, archiveBtn);
});

test('#session-grants-pill hidden when 0 grants and #session-folder-filter hidden when 0 folders', async (t) => {
  const rail = await importSessionRail();
  const prevDoc = globalThis.document;
  const { doc, makeEl } = makeFakeDom();
  globalThis.document = doc;
  t.after(() => { globalThis.document = prevDoc; });

  const grantsPill = makeEl('button', 'session-grants-pill');
  rail.renderSessionGrantsPill(grantsPill, []);
  assert.equal(grantsPill.hidden, true);
  assert.equal(grantsPill.textContent, '');

  rail.renderSessionGrantsPill(grantsPill, ['execute-code']);
  assert.equal(grantsPill.hidden, false);
  assert.match(grantsPill.textContent, /SymPy/);

  rail.renderSessionGrantsPill(grantsPill, null);
  assert.equal(grantsPill.hidden, true);

  const wrap = makeEl('div');
  const folderSelect = makeEl('select', 'session-folder-filter');
  wrap.append(folderSelect);
  folderSelect.options = [{ value: '*' }, { value: '' }];
  assert.equal(rail.syncFolderFilterVisibility(folderSelect), false);
  assert.equal(folderSelect.hidden, true);
  assert.equal(wrap.classList.contains('has-folders'), false);

  folderSelect.options = [{ value: '*' }, { value: '' }, { value: 'fld-1' }];
  assert.equal(rail.syncFolderFilterVisibility(folderSelect), true);
  assert.equal(folderSelect.hidden, false);
  assert.equal(wrap.classList.contains('has-folders'), true);
});

test('V3 investigation hides #investigation-map / #investigation-legacy and suppresses redundant #investigation-status when Orient RunBar is active', async (t) => {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const prevOption = globalThis.Option;
  const { doc, makeEl, byId } = makeFakeDom();
  const ids = [
    'app-shell', 'investigation-map', 'investigation-legacy', 'investigation-conventions', 'new-investigation-btn',
    'show-paper-map', 'show-investigation-chat', 'investigation-file', 'investigation-existing',
    'investigation-original', 'investigation-setup', 'investigation-pages', 'investigation-panel',
    'investigation-nav', 'investigation-status', 'investigation-origin', 'investigation-question',
    'investigation-page-start', 'investigation-page-end', 'investigation-existing-wrap',
    'investigation-v3-shell', 'composer-model',
  ];
  for (const id of ids) makeEl('div', id);
  byId.get('investigation-conventions').append(makeEl('summary'));
  byId.get('investigation-file').files = [];
  byId.get('investigation-existing').options = [];
  byId.get('investigation-existing').add = (opt) => byId.get('investigation-existing').options.push(opt);
  byId.get('investigation-existing').replaceChildren = (...nodes) => { byId.get('investigation-existing').options = [...nodes]; };
  byId.get('investigation-origin').replaceChildren = () => {};
  byId.get('investigation-status').replaceChildren = () => { byId.get('investigation-status').textContent = ''; };
  byId.get('investigation-status').after = () => {};
  byId.get('investigation-setup').reset = () => {};
  byId.get('investigation-setup').querySelector = () => makeEl('button');
  byId.get('composer-model').value = '0:0';

  globalThis.document = {
    ...doc,
    createElement: (tag) => makeEl(tag),
    createTextNode: (v) => ({ textContent: String(v ?? ''), children: [] }),
  };
  globalThis.window = {};
  globalThis.Option = function Option(label, value) { return { label, value }; };
  let capturedHooks = null;
  const prevV3 = globalThis.__reSearchInvestigationV3;
  globalThis.__reSearchInvestigationV3 = {
    syncSession(_id, _data, hooks) { capturedHooks = hooks || null; },
  };
  t.after(() => {
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
    globalThis.Option = prevOption;
    globalThis.__reSearchInvestigationV3 = prevV3;
  });

  const dataUrl = (code) => `data:text/javascript;base64,${Buffer.from(code, 'utf8').toString('base64')}`;
  const mathUrl = pathToFileURL(path.join(assetsDir, 'math.js')).href;
  const stateUrl = pathToFileURL(path.join(assetsDir, 'investigation_state.js')).href;
  const scopeUrl = pathToFileURL(path.join(assetsDir, 'investigation_scope.js')).href;
  let invSrc = fs.readFileSync(path.join(assetsDir, 'investigation.js'), 'utf8')
    .replace("'/assets/math.js'", JSON.stringify(mathUrl))
    .replace("'/assets/investigation_state.js'", JSON.stringify(stateUrl))
    .replace("'/assets/investigation_scope.js'", JSON.stringify(scopeUrl));
  const stubs = {
    'api.js': 'export const getSession = async () => ({}); export const findInvestigationConventions = async () => {};',
    'composer.js': 'export const arrayBufferToBase64 = () => ""; export const setComposerPlaceholder = () => {};',
    'investigation_map.js': 'export const DEFAULT_PAPER_REQUEST = "Identify"; export const createPaperMap = () => ({ reset() {}, update() {}, updateSummary() {}, renderAnchors() {}, openNode: () => true });',
    'pdf_preview.js': 'export const openOriginalPdf = () => {};',
    'investigation_conventions.js': 'export const createConventionCatalog = () => ({ reset() {}, update() {} });',
    'investigation_answer.js': 'export const createAnswerCard = () => ({ reset() {}, update() {} });',
    'source_links.js': 'export const citedPaperLinks = () => [];',
  };
  for (const [name, stub] of Object.entries(stubs)) {
    invSrc = invSrc.replace(`'/assets/${name}'`, JSON.stringify(dataUrl(stub)));
  }
  const mod = await import(dataUrl(invSrc));
  mod.initInvestigation({ create: async () => {}, open: async () => {}, useQuestion: () => {}, requestOptions: () => ({}), send: async () => {}, openSource: () => {} });
  mod.showInvestigationSession('s-v3', {
    mode: 'investigation',
    running: true,
    pending_approvals: [],
    sources: [{ source_id: 'src-1', format: 'tex', primary_path: 'paper.tex' }],
    events: [{ seq: 2, ts_ms: Date.now() - 2000, kind: 'investigation.mapping_requested', payload: {} }],
    investigation: { source_id: 'src-1', skeleton_seq: 1, mapping_requested: true, answers: [] },
  });
  t.after(() => mod.showInvestigationSession(null, null));

  // Model connection check works without #composer-connect present
  assert.equal(capturedHooks.isModelConnected(), true);
  byId.get('composer-model').classList.add('is-empty');
  assert.equal(capturedHooks.isModelConnected(), false);

  // When Orient RunBar reports active, redundant #investigation-status hides cleanly
  capturedHooks.onOrientRunBarChange(true);
  assert.equal(byId.get('investigation-status').hidden, true);
  assert.equal(byId.get('investigation-status').textContent, '');
});

test('#14 topbar rawTitle survives KaTeX rendering, skipTitle respects revisions, and rename modal re-wires fresh dialogs', async (t) => {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const mkNode = () => {
    const attrs = new Map();
    const listeners = new Map();
    return {
      dataset: {},
      children: [],
      hidden: false,
      disabled: false,
      open: false,
      value: '',
      textContent: '',
      title: '',
      setAttribute(k, v) { attrs.set(k, String(v)); },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      addEventListener(type, fn) { if (!listeners.has(type)) listeners.set(type, []); listeners.get(type).push(fn); },
      dispatchEvent(ev) { for (const fn of listeners.get(ev.type) || []) fn(ev); },
      focus() {},
      select() {},
      replaceChildren(...nodes) { this.children = nodes; },
      append(...nodes) { this.children.push(...nodes); },
      showModal() { this.open = true; },
      close() { this.open = false; },
    };
  };
  let dom = new Map();
  const setupDom = () => {
    dom = new Map([
      ['topbar-session-menu', mkNode()],
      ['topbar-session-menu-btn', mkNode()],
      ['active-session-title', mkNode()],
      ['rename-session-dialog', mkNode()],
      ['rename-session-form', mkNode()],
      ['rename-session-input', mkNode()],
      ['rename-dialog-status', mkNode()],
      ['rename-save-btn', mkNode()],
      ['rename-close-btn', mkNode()],
      ['rename-cancel-btn', mkNode()],
    ]);
    dom.get('topbar-session-menu').open = true;
    dom.get('topbar-session-menu-btn').setAttribute('aria-expanded', 'true');
  };
  setupDom();
  globalThis.document = {
    getElementById: (id) => dom.get(id) || null,
    createElement: () => mkNode(),
    createTextNode: (txt) => ({ nodeType: 3, textContent: String(txt ?? '') }),
  };
  globalThis.window = { katex: { renderToString: (tex) => `<span class="katex">${tex}</span>` } };
  t.after(() => { globalThis.document = prevDoc; globalThis.window = prevWin; });

  const { renderTopbarSessionTitle, syncTopbarSessionMenu, runRenameSessionAction } = await import(
    pathToFileURL(path.join(assetsDir, 'app_topbar.js')).href
  );
  const { renderSessionTitleSafe } = await import(
    pathToFileURL(path.join(assetsDir, 'solve_handoff_seed.js')).href
  );

  const titleEl = dom.get('active-session-title');
  renderSessionTitleSafe(titleEl, 'Compute $H(\\mathbf{k})$');
  assert.equal(titleEl.dataset.rawTitle, 'Compute $H(\\mathbf{k})$');
  // Simulate KaTeX MathML/HTML textContent without delimiters + stale sess object
  titleEl.textContent = 'Compute H(k)H(k)';
  const staleSess = { id: 's-1', title: 'Research Session' };
  syncTopbarSessionMenu({
    menuEl: dom.get('topbar-session-menu'),
    triggerEl: dom.get('topbar-session-menu-btn'),
    titleEl,
    skipTitle: true,
  }, staleSess);
  assert.equal(titleEl.dataset.rawTitle, 'Compute $H(\\mathbf{k})$');

  let savedTo = null;
  runRenameSessionAction({
    api: { renameSession: async (_id, next) => ({ title: next }) },
    sess: staleSess,
    titleEl,
    bumpTitleRevision: () => {},
    renderMathTextInto: (el, txt) => { savedTo = txt; el.textContent = txt; },
    refreshSessionList: async () => {},
    showToast: () => {},
  });
  assert.equal(dom.get('rename-session-menu')?.open, undefined);
  assert.equal(dom.get('topbar-session-menu').open, false);
  assert.equal(dom.get('topbar-session-menu-btn').getAttribute('aria-expanded'), 'false');
  assert.equal(dom.get('rename-session-input').value, 'Compute $H(\\mathbf{k})$');
  dom.get('rename-session-input').value = 'Compute $H(\\mathbf{k}) + \\Delta$';
  dom.get('rename-session-form').dispatchEvent({ type: 'submit', preventDefault() {} });
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(savedTo, 'Compute $H(\\mathbf{k}) + \\Delta$');

  // Fresh second dialog DOM must ALSO wire submit handler via WeakSet!
  setupDom();
  const titleEl2 = dom.get('active-session-title');
  renderTopbarSessionTitle(titleEl2, 'Second $x^2$');
  let savedSecond = null;
  runRenameSessionAction({
    api: { renameSession: async (_id, next) => ({ title: next }) },
    sess: { id: 's-2', title: 'Second $x^2$' },
    titleEl: titleEl2,
    renderMathTextInto: (_el, txt) => { savedSecond = txt; },
  });
  dom.get('rename-session-input').value = 'Renamed second';
  dom.get('rename-session-form').dispatchEvent({ type: 'submit', preventDefault() {} });
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(savedSecond, 'Renamed second');
});

test('N20 Settings tabs use distinct Model list / Agents labels and zero stale Agents & Models strings remain', () => {
  const indexHtml = fs.readFileSync(path.join(assetsDir, 'index.html'), 'utf8');
  const tabMatches = [...indexHtml.matchAll(/<button\b[^>]*data-settings-tab="([^"]+)"[^>]*>([^<]+)<\/button>/g)];
  assert.ok(tabMatches.length >= 5, 'expected Settings tabs in index.html');
  const labels = tabMatches.map((m) => m[2].replace(/&amp;/g, '&').trim());
  assert.equal(new Set(labels).size, labels.length, `Settings tab labels must be unique: ${labels.join(', ')}`);
  const modelLabels = labels.filter((l) => /model/i.test(l));
  assert.ok(modelLabels.length <= 1, `at most one Settings tab may mention Model, got: ${modelLabels.join(', ')}`);
  const byTab = Object.fromEntries(tabMatches.map((m) => [m[1], m[2].trim()]));
  assert.equal(byTab.models, 'Model list');
  assert.equal(byTab.subagents, 'Agents');

  const scanDir = (dir) => {
    for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, ent.name);
      if (ent.isDirectory()) scanDir(full);
      else if (/\.(js|mjs|html|css|rs)$/.test(ent.name)) {
        const text = fs.readFileSync(full, 'utf8');
        assert.doesNotMatch(text, /Agents\s*&(?:amp;)?\s*Models/, `stale "Agents & Models" in ${full}`);
      }
    }
  };
  scanDir(assetsDir);
  scanDir(path.join(crateRoot, 'src'));
});
