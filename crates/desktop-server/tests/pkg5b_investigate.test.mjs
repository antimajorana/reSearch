import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { createRequire } from 'node:module';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { renderInvestigationBadges } from '../assets/investigation_badges.js';
import { renderInvestigationNodeCard } from '../assets/investigation_node.js';
import { renderInvestigationNodeModel } from '../assets/investigation_node_model.js';
import { renderInvestigationOutline } from '../assets/investigation_outline.js';
import { renderInvestigationResults } from '../assets/investigation_results.js';
import { mountInvestigationShare, syncInvestigationEntryShare } from '../assets/investigation_share_ui.js';
import { renderReadingPlanStrip } from '../assets/investigation_skip.js';
import { mountOrientControls } from '../assets/investigation_orient_ui.js';
import { renderContextCardsSection } from '../assets/investigation_context_cards.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(here, '../assets');
const require = createRequire(import.meta.url);
const katex = require(path.resolve(here, '../vendor/katex/katex.min.js'));

function makeFakeDom() {
  let innerHtmlWrites = 0;
  const byId = new Map();
  const makeEl = (tag = 'div', ns = null) => {
    let text = '';
    let html = '';
    let idVal = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const el = {
      tagName: String(tag).toUpperCase(),
      namespaceURI: ns,
      children: [],
      dataset: {},
      style: {},
      type: '', value: '', title: '', placeholder: '',
      hidden: false, disabled: false, checked: false, open: false,
      tabIndex: 0, clientWidth: 800, clientHeight: 500,
      get id() { return idVal; },
      set id(v) { if (idVal && byId.get(idVal) === el) byId.delete(idVal); idVal = String(v || ''); if (idVal) byId.set(idVal, el); },
      get className() { return [...classes].join(' '); },
      set className(v) { classes.clear(); for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c); },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
        toggle: (c, f) => { const n = f === undefined ? !classes.has(c) : Boolean(f); if (n) classes.add(c); else classes.delete(c); return n; },
      },
      get textContent() { return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text; },
      set textContent(v) { this.children = []; text = String(v ?? ''); html = ''; },
      get innerHTML() { return html; },
      set innerHTML(v) { innerHtmlWrites += 1; this.children = []; html = String(v ?? ''); text = html.replace(/<[^>]+>/g, ''); },
      attributes: attrs,
      setAttribute(k, v) { attrs.set(k, String(v)); if (k === 'class') this.className = v; if (k === 'id') this.id = v; },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      removeAttribute(k) { attrs.delete(k); },
      append(...nodes) { this.children.push(...nodes); },
      appendChild(node) { this.children.push(node); return node; },
      replaceChildren(...nodes) { this.children = [...nodes]; text = ''; html = ''; },
      insertBefore(node) { this.children.unshift(node); return node; },
      after(...nodes) { for (const n of nodes) if (n?.id) byId.set(n.id, n); },
      reset() {},
      remove() {},
      addEventListener(type, fn) { (listeners.has(type) ? listeners : listeners.set(type, [])).get(type).push(fn); },
      removeEventListener(type, fn) { const l = listeners.get(type); if (l) listeners.set(type, l.filter((f) => f !== fn)); },
      dispatch(type, event = {}) { const ev = { preventDefault() {}, stopPropagation() {}, target: this, ...event }; for (const fn of listeners.get(type) || []) fn(ev); },
      click() { if (!this.disabled) this.dispatch('click'); },
      focus() { this._focused = true; },
      getBoundingClientRect() { return { left: 0, top: 0, width: this.clientWidth, height: this.clientHeight }; },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => sel.startsWith('.') ? n.classList.contains(sel.slice(1))
          : (/^\[([^=\]]+)(?:="([^"]*)")?\]$/.test(sel)
            ? (() => { const m = /^\[([^=\]]+)(?:="([^"]*)")?\]$/.exec(sel); return m[2] === undefined ? n.attributes.has(m[1]) : n.getAttribute(m[1]) === m[2]; })()
            : n.tagName.toLowerCase() === sel.toLowerCase());
        const walk = (n) => { for (const c of n.children || []) { if (match(c)) out.push(c); walk(c); } };
        walk(this);
        return out;
      },
    };
    return el;
  };
  return {
    document: {
      createElement: (t) => makeEl(t, null),
      createElementNS: (ns, t) => makeEl(t, ns),
      createTextNode: (t) => ({ tagName: '#TEXT', textContent: String(t ?? ''), children: [], classList: { contains: () => false }, attributes: new Map() }),
      getElementById: (id) => byId.get(id) || null,
      body: makeEl('body'),
      addEventListener() {},
    },
    makeEl,
    byId,
    get innerHtmlWrites() { return innerHtmlWrites; },
  };
}

function collectVisibleStrings(el, out = []) {
  if (!el) return out;
  if (el.title) out.push(el.title);
  const ariaLabel = el.getAttribute?.('aria-label');
  if (ariaLabel) out.push(ariaLabel);
  if (!el.children?.length && el.textContent) out.push(el.textContent);
  for (const c of el.children || []) collectVisibleStrings(c, out);
  return out;
}

async function loadShellController() {
  const src = fs.readFileSync(path.join(assetsDir, 'investigation_v3_shell.js'), 'utf8')
    .replace(/(['"])\/assets\/([^'"]+)\1/g, (_, _q, file) => JSON.stringify(new URL(`../assets/${file}`, import.meta.url).href));
  return import(`data:text/javascript;base64,${Buffer.from(src, 'utf8').toString('base64')}`);
}

test('PKG5-B #1: internal n-... / m-... node ids are hidden everywhere in Investigate UI', async (t) => {
  const dom = makeFakeDom();
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  t.after(() => { globalThis.document = prevDoc; globalThis.window = prevWin; });
  globalThis.document = dom.document;
  globalThis.window = { addEventListener() {}, removeEventListener() {} };

  const mv = {
    etag: 'h-ids',
    skeleton_seq: 1,
    source_id: 'src-1',
    nodes: [
      { id: 'n-sec0000001', kind: 'section', label: '', number: '3', title: '', order: 0, spans: [] },
      { id: 'n-thm0000002', kind: 'theorem', label: 'Theorem 2', number: '2', order: 1, spans: [] },
      { id: 'n-eq00000003', kind: 'equation', label: '', number: '1', order: 2, spans: [] },
      { id: 'm-step000004', kind: 'step', model_node: true, attach_to: 'n-thm0000002', label: '', gist: 'Key bound', order: 3, spans: [] },
    ],
    edges: [
      { src: 'n-eq00000003', dst: 'n-thm0000002', kind: 'uses', role: 'statement', basis: 'code', rule: 'ref' },
      { src: 'n-missing999', dst: 'n-thm0000002', kind: 'uses', role: 'proof', basis: 'model', rule: 'text_mention' },
    ],
    bib: [],
    symbols: [],
  };

  const outlineHost = dom.makeEl('div');
  renderInvestigationOutline(outlineHost, mv);
  const resHost = dom.makeEl('div');
  renderInvestigationResults(resHost, mv, { filter: 'all' });
  const nodeHost = dom.makeEl('div');
  renderInvestigationNodeCard(nodeHost, mv, 'n-thm0000002', { nodeText: 'Bound holds.', modelConnected: true });
  const entryHost = dom.makeEl('div');
  const entryCard = dom.makeEl('section');
  entryCard.className = 'inv-entry-card';
  entryHost.appendChild(entryCard);
  syncInvestigationEntryShare(entryHost, {
    sessionId: 's-ro',
    sessionData: {
      events: [{
        kind: 'investigation.imported',
        payload: {
          source_match: false,
          read_only: true,
          preview: { title: 'Paper', gists: [{ tag: 'n-thm0000002', role: 'main_result', gist: 'Main bound' }] },
        },
      }],
    },
  });

  // Node card must not render .ui-node-card-tag with internal id; results list must not render .inv-result-tag.
  assert.equal(nodeHost.querySelector('.ui-node-card-tag'), null, 'node card header must hide internal id tag');
  assert.equal(resHost.querySelector('.inv-result-tag'), null, 'results list must hide internal id tag');

  for (const [name, host] of [['outline', outlineHost], ['results', resHost], ['node', nodeHost], ['readonly', entryHost]]) {
    const visible = collectVisibleStrings(host).join('\n');
    assert.doesNotMatch(visible, /\b[nm]-[A-Za-z0-9_-]{2,}\b/, `${name} leaked an internal node id:\n${visible}`);
  }
  assert.ok(outlineHost.textContent.includes('Section 3'));
  assert.ok(resHost.textContent.includes('Eq. (1)') || resHost.textContent.includes('Equation 1'));

  // Ask prefill with missing label must still never leak n-... id.
  const shellHost = dom.makeEl('div');
  shellHost.id = 'investigation-v3-shell';
  const composerInput = dom.makeEl('textarea');
  composerInput.id = 'composer-input';
  const { createInvestigationV3Controller } = await loadShellController();
  const ctrl = createInvestigationV3Controller({
    api: {
      getInvestigationMapview: async () => ({
        ...mv,
        nodes: [{ id: 'n-eq00000003', kind: 'equation', label: '', number: '1', spans: [] }],
      }),
      getInvestigationNodeText: async () => ({ text: 'x = 1' }),
    },
  });
  await ctrl.syncSession('s-ask', {
    mode: 'investigation',
    investigation: { source_id: 'src-1', skeleton_seq: 1 },
    sources: [{ source_id: 'src-1', format: 'tex' }],
    events: [{ seq: 1 }],
  }, {});
  shellHost.querySelector('[data-action="ask"]').click();
  assert.equal(composerInput.value, 'Regarding Eq. (1): ');
  assert.doesNotMatch(composerInput.value, /\bn-/);

  const { sanitizeVisibleLabel, humanNodeLabel } = await import(
    pathToFileURL(path.join(assetsDir, 'investigation_labels.js')).href
  );
  assert.equal(sanitizeVisibleLabel('proof step (m-abc123defg)'), 'proof step');
  assert.equal(sanitizeVisibleLabel('Theorem 2 (n-thm-1)'), 'Theorem 2');
  assert.equal(sanitizeVisibleLabel('Hilbert space (n-dimensional)'), 'Hilbert space (n-dimensional)');
  assert.equal(humanNodeLabel({ id: 'm-abc123defg', kind: 'proof_step', label: 'proof step (m-abc123defg)' }), 'proof step');
});

test('PKG5-B #2: upper node toolbar has no duplicate hand-off buttons; one clean Next steps row holds all three', (t) => {
  const dom = makeFakeDom();
  const prevDoc = globalThis.document;
  t.after(() => { globalThis.document = prevDoc; });
  globalThis.document = dom.document;

  const host = dom.makeEl('div');
  const mv = {
    session_id: 's-handoff',
    nodes: [{ id: 'n-thm1', kind: 'theorem', label: 'Theorem 1', spans: [] }],
    edges: [],
    tasks: [],
  };
  renderInvestigationNodeCard(host, mv, 'n-thm1', { nodeText: 'Statement.', handoff: { sessionId: 's-handoff', skipLiveFetch: true } });

  const upperActions = host.querySelector('.inv-node-actions');
  assert.ok(upperActions);
  assert.equal(upperActions.querySelector('[data-action="derive_solve"]'), null, 'upper bar must not duplicate Derive in Solve');
  assert.equal(upperActions.querySelector('[data-action="extend_explore"]'), null, 'upper bar must not duplicate Has this been extended?');

  const handoffSlot = host.querySelector('.inv-node-handoff-slot');
  assert.ok(handoffSlot);
  assert.match(handoffSlot.textContent, /Next steps/, 'handoff row must be labelled Next steps');
  const allDerive = host.querySelectorAll('button').filter((b) => b.textContent.trim() === 'Derive in Solve');
  const allExtend = host.querySelectorAll('button').filter((b) => b.textContent.trim() === 'Has this been extended?');
  const allWider = host.querySelectorAll('button').filter((b) => b.textContent.trim() === 'Search wider in Explore');
  assert.equal(allDerive.length, 1, 'Derive in Solve must appear exactly once');
  assert.equal(allExtend.length, 1, 'Has this been extended? must appear exactly once');
  assert.equal(allWider.length, 1, 'Search wider in Explore must appear exactly once');
});

test('PKG5-B #3: Explain this statement renders inline on node card and never opens #canvas-drawer or #tab-sidetalk', async (t) => {
  const dom = makeFakeDom();
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  t.after(() => { globalThis.document = prevDoc; globalThis.window = prevWin; });
  globalThis.document = dom.document;
  globalThis.window = { addEventListener() {}, removeEventListener() {} };

  const appShell = dom.makeEl('div');
  appShell.id = 'app-shell';
  appShell.setAttribute('data-canvas-open', 'false');
  const canvasDrawer = dom.makeEl('aside');
  canvasDrawer.id = 'canvas-drawer';
  canvasDrawer.hidden = true;
  const sidetalkTab = dom.makeEl('button');
  sidetalkTab.id = 'tab-sidetalk';
  sidetalkTab.setAttribute('aria-selected', 'false');
  const shellHost = dom.makeEl('div');
  shellHost.id = 'investigation-v3-shell';

  let openCalls = 0;
  const host = dom.makeEl('div');
  renderInvestigationNodeModel(host, {
    mapview: { nodes: [{ id: 'n-thm1', kind: 'theorem', label: 'Theorem 1' }], tasks: [] },
    tag: 'n-thm1',
    modelConnected: true,
    onOpenNode: async () => { openCalls += 1; throw new Error('Provider temporarily unavailable'); },
  });
  const explainBtn = host.querySelector('.inv-v8-open-btn');
  assert.ok(explainBtn);
  assert.equal(explainBtn.textContent, 'Explain this statement');
  assert.ok(explainBtn.classList.contains('pill-btn'), 'Explain button must use shared pill-btn styling');
  explainBtn.click();
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(openCalls, 1);
  const inlineErr = host.querySelector('.inv-v8-error');
  assert.ok(inlineErr, 'inline error state must render inside Block B when explanation fails');
  assert.match(inlineErr.textContent, /Provider temporarily unavailable/);
  assert.equal(appShell.getAttribute('data-canvas-open'), 'false');
  assert.equal(canvasDrawer.hidden, true);
  assert.equal(sidetalkTab.getAttribute('aria-selected'), 'false');
});

test('PKG5-B #4: Export ▾ and Orient options ▾ disclosures, persistence across node selection, and #investigation-status hidden with Orient RunBar', async (t) => {
  const dom = makeFakeDom();
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  t.after(() => { globalThis.document = prevDoc; globalThis.window = prevWin; });
  globalThis.document = dom.document;
  globalThis.window = { addEventListener() {}, removeEventListener() {} };

  // 1. mountInvestigationShare folds Export .rsmap, Export HTML, Import .rsmap, and Write up into one Export ▾ disclosure.
  const toolbar = dom.makeEl('div');
  const centerCol = dom.makeEl('div');
  const shareUi = mountInvestigationShare({
    toolbar,
    centerCol,
    sessionId: 's-exp',
    sessionData: { events: [] },
    apiMod: { getCsrfToken: () => 'tok', exportInvestigationFile: async () => ({}), importInvestigationMap: async () => ({}) },
    hooks: { showStatus: () => {} },
  });
  const exportMenu = toolbar.querySelector('[data-testid="inv-export-menu"]');
  assert.ok(exportMenu && exportMenu.tagName === 'DETAILS', 'Export controls must live in a <details> disclosure');
  assert.match(exportMenu.querySelector('summary').textContent, /Export/);
  assert.ok(exportMenu.querySelector('[data-action="export-rsmap"]'));
  assert.ok(exportMenu.querySelector('[data-action="export-html"]'));
  assert.ok(exportMenu.querySelector('[data-action="import-rsmap"]'));
  assert.ok(exportMenu.querySelector('[data-testid="writeup-btn-bar"]'), 'Write up box must be folded inside Export disclosure');
  assert.ok(shareUi.writeupCtrl);

  // 2. mountOrientControls tucks Auto-orient & Orient cap inside Orient options ▾ disclosure.
  const orientToolbar = dom.makeEl('div');
  mountOrientControls({
    toolbar: orientToolbar,
    statusHost: dom.makeEl('div'),
    orientBtn: dom.makeEl('button'),
    apiMod: { putInvestigateSettings: async () => ({}) },
    sessionId: 's-exp',
    mv: { orient_auto_start: false, orient_call_cap: 8, tasks: [] },
    st: {},
    hooks: { isModelConnected: () => false },
  });
  const orientMenu = orientToolbar.querySelector('[data-testid="inv-orient-options-menu"]');
  assert.ok(orientMenu && orientMenu.tagName === 'DETAILS', 'Orient options must live in a <details> disclosure');
  assert.match(orientMenu.querySelector('summary').textContent, /Orient options/);
  assert.ok(orientMenu.querySelector('[data-setting="orient_auto_start"]'));
  assert.ok(orientMenu.querySelector('[data-setting="orient_call_cap"]'));

  // 3. Export menu survives selecting a second node in investigation_v3_shell.
  const shellHost = dom.makeEl('div');
  shellHost.id = 'investigation-v3-shell';
  const { createInvestigationV3Controller } = await loadShellController();
  const ctrl = createInvestigationV3Controller({
    api: {
      getCsrfToken: () => 'tok',
      getInvestigationMapview: async () => ({
        etag: 'h-sel',
        skeleton_seq: 1,
        source_id: 'src-1',
        nodes: [
          { id: 'n-thm1', kind: 'theorem', label: 'Theorem 1', order: 0, spans: [] },
          { id: 'n-thm2', kind: 'theorem', label: 'Theorem 2', order: 1, spans: [] },
        ],
        edges: [],
        bib: [],
        tasks: [],
      }),
      getInvestigationNodeText: async () => ({ text: 'Statement.' }),
      putInvestigateSettings: async () => ({}),
    },
  });
  await ctrl.syncSession('s-sel', {
    mode: 'investigation',
    investigation: { source_id: 'src-1', skeleton_seq: 1 },
    sources: [{ source_id: 'src-1', format: 'tex' }],
    events: [{ seq: 1 }],
  }, {});
  assert.ok(shellHost.querySelector('[data-testid="inv-export-menu"]'), 'Export menu must mount on initial render');
  const secondItem = shellHost.querySelectorAll('.inv-result-item').find((el) => el.getAttribute('data-tag') === 'n-thm2');
  assert.ok(secondItem);
  secondItem.click();
  assert.ok(shellHost.querySelector('[data-testid="inv-export-menu"]'), 'Export menu must remain mounted after selecting another node');
  assert.ok(shellHost.querySelector('[data-testid="writeup-btn-bar"]'), 'Write up control must remain reachable after selecting another node');

  // 4. #investigation-status stays hidden when showStatus is called while Orient RunBar is visible.
  const ids = [
    'app-shell', 'investigation-map', 'investigation-conventions', 'new-investigation-btn',
    'show-paper-map', 'show-investigation-chat', 'investigation-file', 'investigation-existing',
    'investigation-original', 'investigation-setup', 'investigation-pages', 'investigation-panel',
    'investigation-nav', 'investigation-status', 'investigation-origin', 'investigation-question',
    'investigation-page-start', 'investigation-page-end', 'investigation-existing-wrap',
  ];
  for (const id of ids) { const node = dom.makeEl('div'); node.id = id; }
  dom.byId.get('investigation-conventions').append(dom.makeEl('summary'));
  dom.byId.get('investigation-file').files = [];
  dom.byId.get('investigation-existing').options = [];
  dom.byId.get('investigation-existing').add = (o) => dom.byId.get('investigation-existing').options.push(o);
  dom.byId.get('investigation-setup').append(dom.makeEl('button'));
  let capturedHooks = null;
  globalThis.__reSearchInvestigationV3 = { syncSession: async (_id, _d, h) => { capturedHooks = h; return true; } };
  globalThis.Option = function Option(l, v) { return { label: l, value: v }; };
  const dataUrl = (code) => `data:text/javascript;base64,${Buffer.from(code, 'utf8').toString('base64')}`;
  let invSrc = fs.readFileSync(path.join(assetsDir, 'investigation.js'), 'utf8')
    .replace("'/assets/investigation_state.js'", JSON.stringify(pathToFileURL(path.join(assetsDir, 'investigation_state.js')).href))
    .replace("'/assets/investigation_scope.js'", JSON.stringify(pathToFileURL(path.join(assetsDir, 'investigation_scope.js')).href));
  for (const [name, stub] of Object.entries({
    'api.js': 'export const getSession = async () => ({}); export const findInvestigationConventions = async () => {};',
    'composer.js': 'export const arrayBufferToBase64 = () => ""; export const setComposerPlaceholder = () => {};',
    'investigation_map.js': 'export const DEFAULT_PAPER_REQUEST = "Identify"; export const createPaperMap = () => ({ reset() {}, update() {}, updateSummary() {}, renderAnchors() {}, openNode: () => true });',
    'pdf_preview.js': 'export const openOriginalPdf = () => {};',
    'investigation_conventions.js': 'export const createConventionCatalog = () => ({ reset() {}, update() {} });',
    'investigation_answer.js': 'export const createAnswerCard = () => ({ reset() {}, update() {} });',
    'source_links.js': 'export const citedPaperLinks = () => [];',
  })) invSrc = invSrc.replace(`'/assets/${name}'`, JSON.stringify(dataUrl(stub)));
  const invMod = await import(dataUrl(invSrc));
  invMod.initInvestigation({ create: async () => {}, open: async () => {}, useQuestion: () => {}, requestOptions: () => ({}), send: async () => {}, openSource: () => {} });
  invMod.showInvestigationSession('s-status', {
    mode: 'investigation',
    running: false,
    pending_approvals: [],
    sources: [{ source_id: 'src-1', format: 'tex' }],
    events: [],
    investigation: { source_id: 'src-1', skeleton_seq: 1, answers: [] },
  });
  capturedHooks.onOrientRunBarChange(true);
  capturedHooks.showStatus('Background note');
  assert.equal(dom.byId.get('investigation-status').hidden, true, '#investigation-status must remain hidden whenever Orient RunBar is visible');
});

test('PKG5-B #5: every Investigate button uses shared token styling and section jump pills separate label from duration', (t) => {
  const dom = makeFakeDom();
  const prevDoc = globalThis.document;
  t.after(() => { globalThis.document = prevDoc; });
  globalThis.document = dom.document;

  const badgeHost = dom.makeEl('div');
  renderInvestigationBadges(badgeHost, { id: 'n-thm1', role: 'supporting' }, { onTogglePin: () => {} });
  assert.ok(badgeHost.querySelector('.inv-v7-pin-btn').classList.contains('pill-btn'), 'Pin as main result must use pill-btn');

  const skipHost = dom.makeEl('div');
  renderReadingPlanStrip(skipHost, {
    empty: false,
    basis: 'explicit',
    statement_minutes: 29,
    proof_minutes: 29,
    sections: [{ section_tag: 'n-s1', label: 'BOUNDS', need: 'statement', read_minutes: 29 }],
  });
  assert.ok(skipHost.querySelector('.inv-skip-dim-toggle').classList.contains('pill-btn'), 'Dim unreferenced sections must use pill-btn');
  const pillText = skipHost.querySelector('.inv-skip-section').textContent;
  assert.doesNotMatch(pillText, /BOUNDS29/, 'section label and duration must never run together without separator');
  assert.match(pillText, /BOUNDS.*29 min/);

  const ctxSection = renderContextCardsSection({
    mv: { nodes: [{ id: 'n-thm1', label: 'Theorem 1' }], tasks: [] },
    selectedTag: 'n-thm1',
    modelConnected: true,
    onStartContextTask: () => {},
  });
  for (const btn of ctxSection.querySelectorAll('.inv-ctx-run-btn')) {
    assert.ok(btn.classList.contains('pill-btn'), 'Context cards action buttons must use pill-btn');
  }

  const combinedCss = [
    fs.readFileSync(path.join(assetsDir, 'investigation.css'), 'utf8'),
    fs.readFileSync(path.join(assetsDir, 'investigation_shell.css'), 'utf8'),
  ].join('\n');
  for (const sel of ['.inv-v7-pin-btn', '.inv-skip-dim-toggle', '.inv-skip-section', '.inv-toolbar-menu', '.inv-symbol-popover', '.inv-node-raw-tex']) {
    assert.ok(combinedCss.includes(sel), `Investigate CSS must style ${sel}`);
  }
});

test('PKG5-B #6: theorem/definition/equation statements render through rich_render.js by default with Show raw TeX toggle', (t) => {
  const dom = makeFakeDom();
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  t.after(() => { globalThis.document = prevDoc; globalThis.window = prevWin; });
  globalThis.document = dom.document;
  globalThis.window = { katex };

  const rawTex = '\\begin{theorem}[Spectral gap]\\label{thm:gap}\nFor $u \\in H^1$, $E(u) \\ge \\lambda_1 \\|u\\|_2^2$.\n\\end{theorem}';
  const host = dom.makeEl('div');
  renderInvestigationNodeCard(host, {
    nodes: [{ id: 'n-thm1', kind: 'theorem', label: 'Theorem 1: Spectral gap', spans: [] }],
    edges: [],
    bib: [],
  }, 'n-thm1', { nodeText: rawTex, katex });

  const rendered = host.querySelector('.inv-node-statement');
  const rawPre = host.querySelector('.inv-node-raw-tex');
  const toggleBtn = host.querySelector('[data-action="toggle-raw-tex"]');
  assert.ok(rendered && !rendered.hidden, 'rendered statement must be visible by default');
  assert.ok(rawPre && rawPre.hidden, 'raw TeX container must be hidden by default');
  assert.ok(toggleBtn, 'Show raw TeX toggle button must be present');
  assert.equal(toggleBtn.textContent, 'Show raw TeX');
  assert.equal(toggleBtn.getAttribute('aria-pressed'), 'false');
  assert.equal(rendered.innerHTML.includes('\\begin{theorem}'), false, 'raw \\begin{theorem} must never appear by default');
  assert.equal(rendered.innerHTML.includes('\\end{theorem}'), false, 'raw \\end{theorem} must never appear by default');
  assert.ok(rendered.innerHTML.includes('katex'), 'math inside statement must render via KaTeX');

  toggleBtn.click();
  assert.equal(rawPre.hidden, false, 'clicking Show raw TeX must reveal raw source');
  assert.equal(rendered.hidden, true);
  assert.equal(toggleBtn.getAttribute('aria-pressed'), 'true');
  assert.equal(rawPre.textContent, rawTex);

  toggleBtn.click();
  assert.equal(rawPre.hidden, true);
  assert.equal(rendered.hidden, false);
  assert.equal(toggleBtn.getAttribute('aria-pressed'), 'false');
});
