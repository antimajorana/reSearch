import assert from 'node:assert/strict';
import fs from 'node:fs';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import test from 'node:test';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

import { renderInvestigationNodeCard } from '../assets/investigation_node.js';
import { renderInvestigationNodeModel } from '../assets/investigation_node_model.js';
import { createInvestigationContextDrawer, CITED_STATUSES } from '../assets/investigation_context.js';
import { renderContextCardsSection } from '../assets/investigation_context_cards.js';
import { mountLegacyPanel } from '../assets/investigation_legacy.js';
import { renderInvestigationEntry } from '../assets/investigation_entry.js';
import { createEntryCardHost } from '../assets/investigation_v3_entry.js';
import { renderSymbolPopover } from '../assets/investigation_skip.js';
import { createInvestigateWholeMap, VIEW_MODES } from '../assets/investigation_wholemap.js';
import { mountOrientControls } from '../assets/investigation_orient_ui.js';
import { createNodeCardShell } from '../assets/ui_badge.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(here, '../assets');
const require = createRequire(import.meta.url);
const katex = require(path.resolve(here, '../vendor/katex/katex.min.js'));

function makeFakeDom() {
  let innerHtmlWrites = 0;
  const byId = new Map();
  const docListeners = new Map();
  const winListeners = new Map();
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
      remove() {},
      addEventListener(type, fn) { (listeners.has(type) ? listeners : listeners.set(type, [])).get(type).push(fn); },
      removeEventListener(type, fn) { const l = listeners.get(type); if (l) listeners.set(type, l.filter((f) => f !== fn)); },
      dispatch(type, event = {}) {
        const ev = { preventDefault() { this._prevented = true; }, stopPropagation() {}, target: this, ...event };
        for (const fn of [...(listeners.get(type) || [])]) fn(ev);
        return ev;
      },
      dispatchEvent(ev) { return this.dispatch(ev.type, ev); },
      click() { if (!this.disabled) this.dispatch('click'); },
      focus() { doc.activeElement = this; this._focused = true; },
      getBoundingClientRect() { return { left: 0, top: 0, width: this.clientWidth, height: this.clientHeight }; },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => sel.startsWith('.') ? n.classList.contains(sel.slice(1))
          : (sel.startsWith('#') ? n.id === sel.slice(1)
            : (/^\[([^=\]]+)(?:="([^"]*)")?\]$/.test(sel)
              ? (() => { const m = /^\[([^=\]]+)(?:="([^"]*)")?\]$/.exec(sel); return m[2] === undefined ? n.attributes.has(m[1]) : n.getAttribute(m[1]) === m[2]; })()
              : n.tagName.toLowerCase() === sel.toLowerCase()));
        const walk = (n) => { for (const c of n.children || []) { if (match(c)) out.push(c); walk(c); } };
        walk(this);
        return out;
      },
    };
    return el;
  };
  const addL = (map, type, fn) => (map.has(type) ? map : map.set(type, [])).get(type).push(fn);
  const remL = (map, type, fn) => { const l = map.get(type); if (l) map.set(type, l.filter((f) => f !== fn)); };
  const fireL = (map, type, ev = {}) => {
    const e = { type, preventDefault() {}, stopPropagation() {}, ...ev };
    for (const fn of [...(map.get(type) || [])]) fn(e);
    return e;
  };
  const doc = {
    activeElement: null,
    createElement: (t) => makeEl(t, null),
    createElementNS: (ns, t) => makeEl(t, ns),
    createTextNode: (t) => ({ tagName: '#TEXT', textContent: String(t ?? ''), children: [], classList: { contains: () => false }, attributes: new Map(), getAttribute: () => null }),
    getElementById: (id) => byId.get(id) || null,
    body: makeEl('body'),
    addEventListener: (t, fn) => addL(docListeners, t, fn),
    removeEventListener: (t, fn) => remL(docListeners, t, fn),
    dispatchEvent: (ev) => fireL(docListeners, ev.type, ev),
    dispatch: (t, ev) => fireL(docListeners, t, ev),
  };
  const win = {
    addEventListener: (t, fn) => addL(winListeners, t, fn),
    removeEventListener: (t, fn) => remL(winListeners, t, fn),
    dispatch: (t, ev) => fireL(winListeners, t, ev),
  };
  return { document: doc, window: win, makeEl, byId, get innerHtmlWrites() { return innerHtmlWrites; } };
}

async function loadAssetWithRewrite(name) {
  const src = await readFile(path.join(assetsDir, name), 'utf8');
  const rewritten = src.replace(/(['"])\/assets\/([^'"]+)\1/g, (_, _q, file) =>
    JSON.stringify(new URL(`../assets/${file}`, import.meta.url).href));
  return import(`data:text/javascript;base64,${Buffer.from(rewritten, 'utf8').toString('base64')}`);
}

test('QA-25, QA-33, QA-34 CSS rules: approval banner not hidden, .ui-badge wraps, .pdf-toolbar input >= 24px', () => {
  const invCss = fs.readFileSync(path.join(assetsDir, 'investigation.css'), 'utf8');
  assert.match(invCss, /#investigation-status:not\(\[data-approval="true"\]\)/);
  const shellCss = fs.readFileSync(path.join(assetsDir, 'investigation_shell.css'), 'utf8');
  const badgeBlock = shellCss.slice(shellCss.indexOf('.ui-badge {'), shellCss.indexOf('.ui-badge {') + 500);
  assert.match(badgeBlock, /max-width:\s*100%/);
  assert.match(badgeBlock, /min-width:\s*0/);
  assert.match(badgeBlock, /overflow-wrap:\s*anywhere/);
  const pdfCss = fs.readFileSync(path.join(assetsDir, 'pdf_preview.css'), 'utf8');
  assert.match(pdfCss, /min-height:\s*28px/);
  const pdfJs = fs.readFileSync(path.join(assetsDir, 'pdf_preview.js'), 'utf8');
  assert.match(pdfJs, /text-input/);
  assert.match(pdfJs, /Number\.isInteger\(page\)/);
});

test('QA-26, QA-30 (entry), QA-35, QA-40: Entry card unwraps PaperSummary, live model update, drag-drop, and input id', async () => {
  const dom = makeFakeDom();
  globalThis.document = dom.document;
  globalThis.window = dom.window;

  const entryHost = dom.makeEl('div');
  entryHost.id = 'investigation-v4-entry';
  const setupEl = dom.makeEl('form');
  setupEl.id = 'investigation-setup';
  const uploaded = [];
  const opened = [];

  const ctrl = renderInvestigationEntry(entryHost, {
    modelConnected: false,
    onSubmit: () => {},
    onPickLibraryPaper: (p) => opened.push(p),
    onUploadFile: (f) => uploaded.push(f),
  });
  assert.equal(entryHost.querySelector('#investigation-v4-entry-input')?.tagName, 'INPUT');
  assert.equal(entryHost.querySelector('.inv-entry-no-model')?.hidden, false);

  ctrl.setModelConnected(true);
  assert.equal(entryHost.querySelector('.inv-entry-no-model')?.hidden, true);

  const card = entryHost.querySelector('.inv-entry-card');
  const dragEv = card.dispatch('dragover', {});
  assert.equal(dragEv._prevented, true);
  card.dispatch('drop', { dataTransfer: { files: [{ name: 'paper.pdf', size: 120 }] } });
  assert.equal(uploaded.length, 1);
  assert.equal(uploaded[0].name, 'paper.pdf');

  ctrl.setSnapshot({ status: 'needs_file', step: 'needs_file', history: ['queued', 'needs_file'], needs_file_reason: 'Paywalled' });
  const nf = entryHost.querySelector('.inv-progress-needs-file');
  nf.dispatch('drop', { dataTransfer: { files: [{ name: 'local.tex', size: 80 }] } });
  assert.equal(uploaded.length, 2);
  assert.equal(uploaded[1].name, 'local.tex');

  let connected = false;
  const setupParent = dom.makeEl('div');
  setupParent.insertBefore = (node) => { setupParent.children.unshift(node); };
  setupEl.parentNode = setupParent;
  const ensureEntry = createEntryCardHost({
    apiMod: {
      async listLibraryPapers() {
        return { papers: [{ paper: { key: 'arxiv:2501.00001', title: 'Spectral Gaps' }, session_count: 1 }] };
      },
    },
    getActiveSessionId: () => 's-entry',
  });
  ensureEntry('s-entry', true, { isModelConnected: () => connected });
  await new Promise((r) => setTimeout(r, 15));
  const mountedEntry = dom.document.getElementById('investigation-v4-entry');
  assert.ok(mountedEntry?.textContent.includes('Spectral Gaps'), 'PaperSummary.paper must be unwrapped');
  assert.equal(mountedEntry.querySelector('.inv-entry-no-model')?.hidden, false);
  connected = true;
  dom.document.dispatch('research:models-updated', {});
  assert.equal(mountedEntry.querySelector('.inv-entry-no-model')?.hidden, true);
});

test('QA-29, QA-30 (shell), QA-36, QA-37, QA-38, QA-41, QA-42: V3 shell trail, live model connect, focus aria-pressed, symbol Escape/excerpt, writeup persistence, skip dedupe, Ask, continue_from', async () => {
  const dom = makeFakeDom();
  globalThis.document = dom.document;
  globalThis.window = { ...dom.window, katex };

  const shellHost = dom.makeEl('div');
  shellHost.id = 'investigation-v3-shell';
  const composerInput = dom.makeEl('textarea');
  composerInput.id = 'composer-input';
  const mv = {
    etag: 'e1', source_id: 'src1', skeleton_seq: 3, builder: 'tex-1',
    skip_plan: { empty: false, basis: 'explicit', summary_line: 'Read 1 section', sections: [{ section_tag: 'n1', title: 'Intro', need: 'statement', read_minutes: 2 }] },
    nodes: [
      { id: 'n1', kind: 'theorem', number: '1', title: 'Spectral bound $\\lambda_1$', order: 0, fp: 'fp1', role: 'main_result', spans: [{ path: 'm.tex', start_line: 10, end_line: 15 }] },
      { id: 'n2', kind: 'lemma', number: '2', title: 'Key lemma $\\alpha$', order: 1, fp: 'fp2', spans: [{ path: 'm.tex', start_line: 20, end_line: 25 }] },
    ],
    edges: [{ src: 'n2', dst: 'n1', kind: 'uses', role: 'statement', basis: 'code' }],
    symbols: [{ symbol_tex: '\\alpha', norm: '\\alpha', how: 'newcommand', in_node: 'n1', span: { path: 'm.tex', start_line: 11 } }],
    tasks: [
      { request_seq: 9, task: 'orient', run_state: 'done', saved_items: 1, unresolved_rejected_items: 1, rejection_reason: 'missing quote cue' },
      { request_seq: 14, task: 'open', tags: ['n1'], run_state: 'paused', stored_status: 'partial', saved_items: 1, model_calls: { used: 4, cap: 4 } },
    ],
    bib: [],
  };
  const taskCalls = [];
  let connected = false;
  const { createInvestigationV3Controller } = await loadAssetWithRewrite('investigation_v3_shell.js');
  const ctrl = createInvestigationV3Controller({
    api: {
      async getInvestigationMapview() { return mv; },
      async getInvestigationNodeText(_sid, tag) {
        return tag === 'n1'
          ? { text: '\\begin{theorem}\nLet $\\alpha > 0$ be the spectral parameter.\n\\end{theorem}' }
          : { text: 'Lemma body for $\\alpha$.' };
      },
      async startInvestigationTask(id, body) { taskCalls.push({ id, body }); return {}; },
      async stopTurn() { return {}; },
    },
  });
  const hooks = { isModelConnected: () => connected, refresh: async () => {}, showStatus() {} };
  await ctrl.syncSession('s-shell', { mode: 'investigation', investigation: { source_id: 'src1', skeleton_seq: 3 }, events: [{ seq: 3 }] }, hooks);
  await new Promise((r) => setTimeout(r, 10));

  // QA-41: deduplicated skip bar (shell renders .inv-skip-strip; wholemap hides .inv-wm-skip-bar)
  assert.ok(shellHost.querySelector('.inv-skip-strip'), 'shell skip strip renders');
  assert.equal(shellHost.querySelector('.inv-wm-skip-bar')?.hidden, true, 'wholemap duplicate skip bar must be hidden');
  // QA-41: 1 reading singular + specific rejection cause
  assert.ok(shellHost.textContent.includes('Orient (1 reading)'), 'must singularize 1 reading');
  assert.ok(shellHost.textContent.includes('1 section not saved (missing quote cue)'), 'must show specific rejection cause');

  // QA-36: focusBtn aria-pressed flips false when switching to Results overview
  const resultsModeBtn = shellHost.querySelector('[data-wm-mode="results"]');
  resultsModeBtn.click();
  const toolbarBtns = shellHost.querySelector('[data-testid="inv-shell-toolbar"]').querySelectorAll('button');
  const focusBtn = toolbarBtns.find((b) => b.textContent === 'Focused argument');
  assert.equal(focusBtn.getAttribute('aria-pressed'), 'false', 'Focused argument must not stay aria-pressed=true in Results mode');
  shellHost.querySelector('[data-wm-mode="focused"]').click();
  assert.equal(focusBtn.getAttribute('aria-pressed'), 'true');

  // QA-38: writeupFormat & writeupInlineMarks persist across selectNode
  const fmtSel = shellHost.querySelector('[data-testid="writeup-format"]');
  const marksChk = shellHost.querySelector('[data-testid="writeup-inline-marks"]');
  fmtSel.value = 'md';
  fmtSel.dispatch('change');
  marksChk.checked = false;
  marksChk.dispatch('change');

  // QA-41: Ask replaces unedited "Regarding ...: " prefix on second node
  shellHost.querySelector('[data-action="ask"]').click();
  assert.match(composerInput.value, /^Regarding Theorem 1/);

  // QA-29: clicking neighbour preserves trail & Back button, and Back pops cleanly
  const relBtn = shellHost.querySelector('.inv-wm-rel-btn');
  assert.ok(relBtn, 'neighbour relation button must exist');
  relBtn.click();
  assert.equal(shellHost.querySelectorAll('.inv-wm-crumb-btn').length >= 3, true, 'Back + 2 crumbs + Whole must render');
  assert.ok(shellHost.querySelector('[data-wm-action="back"]'), 'Back button must stay visible after neighbour click');
  assert.equal(shellHost.querySelector('[data-testid="writeup-format"]').value, 'md', 'writeupFormat must persist across selectNode');
  assert.equal(shellHost.querySelector('[data-testid="writeup-inline-marks"]').checked, false, 'writeupInlineMarks must persist across selectNode');

  // QA-37: symbol lookup while on n2 finds definition in earlier n1, passes excerpt, and closes on Escape restoring trigger focus
  const symInput = shellHost.querySelector('.inv-symbol-input');
  symInput.value = '\\alpha';
  const symBtn = shellHost.querySelectorAll('button').find((b) => b.textContent === 'Define symbol');
  symBtn.click();
  const pop = shellHost.querySelector('.inv-symbol-popover');
  assert.ok(pop, 'symbol popover must open');
  assert.ok(pop.querySelector('.inv-symbol-excerpt')?.textContent.includes('\\alpha'), 'excerpt must be passed');
  dom.document.dispatch('keydown', { key: 'Escape' });
  assert.equal(shellHost.querySelector('.inv-symbol-popover'), null, 'Escape must close symbol popover');
  assert.equal(dom.document.activeElement, symBtn, 'Escape must restore trigger focus');

  // QA-41: Ask on second node replaces unedited prefix
  shellHost.querySelector('[data-action="ask"]').click();
  assert.match(composerInput.value, /^Regarding Lemma 2/);
  composerInput.value += 'custom user question';
  shellHost.querySelector('[data-wm-action="back"]').click();
  assert.equal(shellHost.querySelector('[data-wm-action="back"]'), null, 'Back must pop trail back to length 1');
  shellHost.querySelector('[data-action="ask"]').click();
  assert.ok(composerInput.value.includes('custom user question'), 'edited composer draft must not be overwritten');

  // QA-30: mid-session research:models-updated updates Context cards, Block B, and contextDrawer live
  assert.equal(shellHost.querySelector('[data-context-focus="prerequisites"]').disabled, true);
  connected = true;
  dom.document.dispatch('research:models-updated', {});
  assert.equal(shellHost.querySelector('[data-context-focus="prerequisites"]').disabled, false, 'Context cards must enable live');
  assert.equal(ctrl.getContextDrawer('s-shell').getState().modelConnected, true, 'contextDrawer must receive live modelConnected');

  // QA-42: onContinueTask forwards continue_from: _t.request_seq
  const openContinueBtn = shellHost.querySelector('.inv-v8-runbar-host')?.querySelector('[data-run-action="continue"]');
  assert.ok(openContinueBtn, 'Block B open-task Continue button must exist');
  openContinueBtn.click();
  assert.equal(taskCalls[0]?.body?.task, 'open');
  assert.equal(taskCalls[0]?.body?.continue_from, 14);
});

test('QA-32, QA-33, QA-39, QA-41: KaTeX rendering across surfaces honoring render_math === false, PDF toggle label, disabled Proof, no raw enum tokens', () => {
  const dom = makeFakeDom();
  globalThis.document = dom.document;
  globalThis.window = { ...dom.window, katex };

  // ui_badge title renders KaTeX unless renderMath === false
  const cardMath = createNodeCardShell({ title: 'Theorem 1: Bound on $E_0$' });
  assert.ok(cardMath.querySelector('.ui-node-card-title').innerHTML.includes('katex'));
  const cardOcr = createNodeCardShell({ title: 'OCR $E_0$', renderMath: false });
  assert.equal(cardOcr.querySelector('.ui-node-card-title').innerHTML, '');
  assert.equal(cardOcr.querySelector('.ui-node-card-title').textContent, 'OCR $E_0$');

  // investigation_node: PDF label "Show extracted text", TeX label "Show raw TeX", Proof disabled without proofText
  const mv = {
    nodes: [
      { id: 'n1', kind: 'theorem', title: 'Gap $\\lambda_1$', proof_tag: 'n-p1', gist: 'Gist $x^2$' },
      { id: 'n-p1', kind: 'proof', proof_of: 'n1' },
    ],
    edges: [],
    bib: [],
  };
  const hPdf = dom.makeEl('div');
  renderInvestigationNodeCard(hPdf, mv, 'n1', { nodeText: 'Bound $x > 0$.', proofText: '', hasPdf: true, katex });
  assert.equal(hPdf.querySelector('[data-action="toggle-raw-tex"]').textContent, 'Show extracted text');
  assert.equal(hPdf.querySelector('[data-action="proof"]').disabled, true, 'Proof must be disabled when !hasProofText');
  const hTex = dom.makeEl('div');
  renderInvestigationNodeCard(hTex, mv, 'n1', { nodeText: 'Bound $x > 0$.', proofText: 'Proof text.', hasPdf: false, katex });
  assert.equal(hTex.querySelector('[data-action="toggle-raw-tex"]').textContent, 'Show raw TeX');
  assert.equal(hTex.querySelector('[data-action="proof"]').disabled, false);

  // Block B model card renders KaTeX and honors render_math === false
  const hMod = dom.makeEl('div');
  renderInvestigationNodeModel(hMod, {
    mapview: { nodes: [{ id: 'n1', gist: 'Uses $\\alpha$', purpose: 'For $\\beta$', hypotheses: [{ text: 'Assume $\\gamma > 0$' }] }] },
    tag: 'n1', katex,
  });
  assert.ok(hMod.querySelector('.inv-v8-gist').innerHTML.includes('katex'));
  assert.ok(hMod.querySelector('.inv-v8-purpose').innerHTML.includes('katex'));
  assert.ok(hMod.querySelector('.inv-v8-hyp-text').innerHTML.includes('katex'));

  // Context cards render KaTeX
  const ctxSec = renderContextCardsSection({
    mv: { nodes: [{ id: 'n1', kind: 'theorem', title: 'Thm $\\Delta$', context_cards: [{ origin: 'paper', title: 'Norm $\\|u\\|$', body: 'Satisfies $\\lambda > 0$', hypotheses: [{ text: '$u \\in H^1$' }] }] }] },
    selectedTag: 'n1', katex,
  });
  assert.ok(ctxSec.querySelector('.inv-ctx-cards-node').innerHTML.includes('katex'));
  assert.ok(ctxSec.querySelector('.inv-ctx-card-title').innerHTML.includes('katex'));
  assert.ok(ctxSec.querySelector('.inv-ctx-card-body').innerHTML.includes('katex'));
  assert.ok(ctxSec.querySelector('.inv-ctx-card-hyp-text').innerHTML.includes('katex'));

  // Cited drawer strips \begin{theorem}...\end{theorem} and \label{...}, renders KaTeX, removes needs_file/empty_text_layer
  const hCtx = dom.makeEl('div');
  const drawer = createInvestigationContextDrawer(hCtx, { katex });
  const foundCard = drawer.renderResult({
    status: CITED_STATUSES.found, bib_key: 'k20', short_ref: 'Keller 20',
    statement: { tag: 'n1', text: '\\begin{theorem}[Main]\\label{thm:main} Let $\\lambda_1 > 0$. \\end{theorem}', ocr: false },
  });
  const stmtEl = foundCard.querySelector('.inv-cited-statement');
  assert.ok(stmtEl.innerHTML.includes('katex'));
  assert.equal(stmtEl.textContent.includes('\\begin{theorem}'), false);
  assert.equal(stmtEl.textContent.includes('\\label{'), false);

  const nfCard = drawer.renderResult({ status: CITED_STATUSES.no_tex, bib_key: 'p24', reason: 'needs_file', bib: { raw: 'See $\\alpha$-mixing.' } });
  assert.equal(nfCard.textContent.includes('needs_file'), false);
  assert.ok(nfCard.querySelector('.inv-cited-bib-raw').innerHTML.includes('katex'));
  const etCard = drawer.renderResult({ status: CITED_STATUSES.no_tex, bib_key: 's70', reason: 'empty_text_layer' });
  assert.equal(etCard.textContent.includes('empty_text_layer'), false);

  // Legacy answer history renders KaTeX and honors render_math === false
  const hLeg = dom.makeEl('div');
  mountLegacyPanel(hLeg, {
    has_legacy: true,
    answers: [{ question: 'What is $\\lambda_1$?', text: 'We get $\\lambda_1 \\ge 1$.' }],
    corrections: [{ text: 'Note $\\beta > 0$.' }],
  }, { katex });
  assert.ok(hLeg.querySelector('.inv-legacy-history-q').innerHTML.includes('katex'));
  assert.ok(hLeg.querySelector('.inv-legacy-history-a').innerHTML.includes('katex'));
  assert.ok(hLeg.querySelector('.inv-legacy-correction-text').innerHTML.includes('katex'));
});

test('QA-31 & QA-37 standalone: map strips hash prefix from anchor path; symbol popover Escape restores focus', () => {
  const mapSrc = fs.readFileSync(path.join(assetsDir, 'investigation_map.js'), 'utf8');
  assert.match(mapSrc, /\[0-9a-f\]\{16,\}\|\[0-9a-f\]\{64\}/);

  const dom = makeFakeDom();
  globalThis.document = dom.document;
  const host = dom.makeEl('div');
  const trigger = dom.makeEl('button');
  let closedCount = 0;
  renderSymbolPopover(host, { query: 'E', found: { how: 'newcommand', span: { path: 'm.tex', start_line: 3 } } }, {
    triggerEl: trigger,
    excerpt: '\\newcommand{\\E}{\\mathbb{E}}',
    onClose: () => { closedCount += 1; },
  });
  assert.ok(host.querySelector('.inv-symbol-excerpt'));
  dom.document.dispatch('keydown', { key: 'Escape' });
  assert.equal(closedCount, 1);
  assert.equal(dom.document.activeElement, trigger);

  // QA-29 standalone wholemap initialTrail + onTrailChange
  const wmHost = dom.makeEl('div');
  const trails = [];
  const wm = createInvestigateWholeMap(wmHost, {
    nodes: [{ id: 'n1', kind: 'theorem', label: 'Thm 1' }, { id: 'n2', kind: 'lemma', label: 'Lem 2' }],
    edges: [{ src: 'n2', dst: 'n1', kind: 'uses', role: 'statement', basis: 'code' }],
  }, { initialMode: VIEW_MODES.FOCUSED, selectedId: 'n2', initialTrail: ['n1', 'n2'], onTrailChange: (t) => trails.push(t) });
  assert.deepEqual(wm.getBreadcrumb(), ['n1', 'n2']);
  wm.stepBack();
  assert.deepEqual(trails.at(-1), ['n1']);
  wm.destroy();

  // QA-41 standalone orient UI: 1 reading singular
  const statusHost = dom.makeEl('div');
  mountOrientControls({
    statusHost,
    mv: { tasks: [{ task: 'orient', run_state: 'done', saved_items: 1 }] },
    hooks: { isModelConnected: () => false },
  });
  assert.ok(statusHost.textContent.includes('Orient (1 reading)'));
});
