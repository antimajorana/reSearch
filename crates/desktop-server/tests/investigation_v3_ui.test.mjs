import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { createGraphView } from '../assets/graph_view.js';
import {
  buildOutlineTree,
  createQualityBanner,
  formatReadMinutes,
  renderInvestigationOutline,
} from '../assets/investigation_outline.js';
import {
  PHYSICS_EMPTY_NOTE,
  filterResultNodes,
  renderInvestigationResults,
} from '../assets/investigation_results.js';
import {
  NODE_NO_MODEL_TEXT,
  collectNodeRelations,
  renderInvestigationNodeCard,
} from '../assets/investigation_node.js';
import { renderReadingPlanStrip } from '../assets/investigation_skip.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(here, '../assets');

function makeFakeDom() {
  let innerHtmlWrites = 0;
  const makeEl = (tag = 'div', ns = null) => {
    let text = '';
    let html = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const el = {
      tagName: String(tag).toUpperCase(),
      namespaceURI: ns,
      children: [],
      dataset: {},
      style: {},
      type: '',
      value: '',
      title: '',
      hidden: false,
      disabled: false,
      tabIndex: 0,
      clientWidth: 800,
      clientHeight: 500,
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
        toggle: (c, force) => {
          const next = force === undefined ? !classes.has(c) : Boolean(force);
          if (next) classes.add(c); else classes.delete(c);
          return next;
        },
      },
      get textContent() {
        return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text;
      },
      set textContent(v) { this.children = []; text = String(v ?? ''); html = ''; },
      get innerHTML() { return html; },
      set innerHTML(v) { innerHtmlWrites += 1; this.children = []; html = String(v ?? ''); },
      attributes: attrs,
      setAttribute(k, v) { attrs.set(k, String(v)); if (k === 'class') this.className = v; },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      removeAttribute(k) { attrs.delete(k); },
      append(...nodes) { this.children.push(...nodes); },
      appendChild(node) { this.children.push(node); return node; },
      replaceChildren(...nodes) { this.children = [...nodes]; text = ''; html = ''; },
      addEventListener(type, fn) { (listeners.has(type) ? listeners : listeners.set(type, [])).get(type).push(fn); },
      dispatch(type, event = {}) {
        const ev = { preventDefault() {}, stopPropagation() {}, target: this, ...event };
        for (const fn of listeners.get(type) || []) fn(ev);
      },
      click() { if (!this.disabled) this.dispatch('click'); },
      getBoundingClientRect() { return { left: 0, top: 0, width: this.clientWidth, height: this.clientHeight }; },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const m = /^\[([^=\]]+)(?:="([^"]*)")?\]$/.exec(sel);
          if (m) return m[2] === undefined ? n.attributes.has(m[1]) : n.getAttribute(m[1]) === m[2];
          return n.tagName.toLowerCase() === sel.toLowerCase();
        };
        const walk = (n) => {
          for (const c of n.children || []) {
            if (match(c)) out.push(c);
            walk(c);
          }
        };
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
    },
    makeEl,
    get innerHtmlWrites() { return innerHtmlWrites; },
  };
}

function collectAllStrings(el, out = []) {
  if (!el) return out;
  if (el.textContent) out.push(el.textContent);
  if (el.innerHTML) out.push(el.innerHTML);
  if (el.title) out.push(el.title);
  for (const [, v] of el.attributes || []) out.push(v);
  for (const c of el.children || []) collectAllStrings(c, out);
  return out;
}

function sampleMapview() {
  return {
    etag: 'head-abc',
    skeleton_seq: 3,
    skeleton_blob: 'blob-123',
    source_id: 'paper-1',
    paper_key: 'arxiv:2601.00001',
    version: 'v1',
    builder: 'tex-1',
    quality: 'full',
    quality_reason: null,
    quality_line: 'Structure read from TeX source, v1',
    nodes: [
      {
        id: 'n-sec0000001', kind: 'section', label: 'Section 1: Setup', group: 'Section 1: Setup',
        parent: null, grade: 'code', badges: [{ text: 'By code', icon: 'code', tone: 'ok' }],
        flags: [], stale: false, dim: false, order: 0, number: '1', title: 'Setup',
        spans: [{ path: 'main.tex', start_line: 10, end_line: 35 }], head_cites: [], cites: [],
        words: 180, eq_count: 1, read_minutes: 1.25,
      },
      {
        id: 'n-def0000002', kind: 'definition', label: 'Definition 1.1: Weighted Laplacian',
        group: 'Section 1: Setup', parent: 'n-sec0000001', grade: 'code',
        badges: [{ text: 'By code', icon: 'code', tone: 'ok' }], flags: [], stale: false, dim: false,
        order: 1, number: '1.1', title: 'Weighted Laplacian',
        spans: [{ path: 'main.tex', start_line: 12, end_line: 18 }], head_cites: [], cites: [],
        words: 45, eq_count: 0, read_minutes: 0.25,
      },
      {
        id: 'n-lem0000003', kind: 'lemma', label: 'Lemma 1.2: Dirichlet identity',
        group: 'Section 1: Setup', parent: 'n-sec0000001', grade: 'code',
        badges: [{ text: 'By code', icon: 'code', tone: 'ok' }],
        flags: ['cites [keller2020] in its heading'], stale: false, dim: false,
        order: 2, number: '1.2', title: 'Dirichlet identity',
        spans: [{ path: 'main.tex', start_line: 20, end_line: 26 }],
        proof_tag: 'n-prf0000004', head_cites: ['keller2020'],
        cites: [{ key: 'keller2020', role: 'statement', rule: 'head_cite' }],
        words: 36, eq_count: 1, read_minutes: 0.45,
      },
      {
        id: 'n-prf0000004', kind: 'proof', label: 'Proof',
        group: 'Section 1: Setup', parent: 'n-sec0000001', grade: 'code',
        badges: [{ text: 'By code', icon: 'code', tone: 'ok' }], flags: [], stale: false, dim: false,
        order: 3, number: null, title: null, proof_of: 'n-lem0000003',
        spans: [{ path: 'main.tex', start_line: 27, end_line: 30 }], head_cites: [], cites: [],
        words: 20, eq_count: 0, read_minutes: 0.11,
      },
      {
        id: 'n-thm0000005', kind: 'theorem', label: 'Theorem 1.3: Maximum principle',
        group: 'Section 1: Setup', parent: 'n-sec0000001', grade: 'code',
        badges: [{ text: 'By code', icon: 'code', tone: 'ok' }], flags: [], stale: false, dim: false,
        order: 4, number: '1.3', title: 'Maximum principle',
        spans: [{ path: 'main.tex', start_line: 31, end_line: 35 }], head_cites: [], cites: [],
        words: 40, eq_count: 0, read_minutes: 0.22,
      },
    ],
    edges: [
      { src: 'n-def0000002', dst: 'n-lem0000003', kind: 'uses', role: 'statement', basis: 'code', rule: 'ref' },
      { src: 'n-def0000002', dst: 'n-thm0000005', kind: 'uses', role: 'statement', basis: 'code', rule: 'ref' },
      { src: 'n-lem0000003', dst: 'n-thm0000005', kind: 'uses', role: 'proof', basis: 'model', rule: 'text_mention' },
      { src: 'n-prf0000004', dst: 'n-lem0000003', kind: 'proves', role: 'proof', basis: 'code', rule: 'proof_adjacent' },
    ],
    legend: [
      { label: 'By code (skeleton)', icon: 'code', tone: 'ok', dashed: false },
      { label: 'Heuristic reference (not checked by code)', icon: 'model', tone: 'muted', dashed: true },
    ],
    stats: [
      { section_tag: 'n-sec0000001', words: 180, read_minutes: 1.25, counts: { definition: 1, lemma: 1, proof: 1, theorem: 1 } },
    ],
    bib: [
      {
        key: 'keller2020',
        raw: 'M. Keller, Discrete Laplacians, 2020.',
        arxiv_id: '2001.01234',
        doi: null,
        title: 'Discrete Laplacians',
        cited_at: [{ path: 'main.tex', start_line: 20, end_line: 20 }],
        locators: [{ site: { path: 'main.tex', start_line: 20, end_line: 20 }, text: 'Proposition 2.1' }],
      },
    ],
    macros: [],
  };
}

test('V3 outline, results, node card, and GraphView render cleanly without verified word', () => {
  const dom = makeFakeDom();
  globalThis.document = dom.document;
  globalThis.window = {};
  const mv = sampleMapview();

  // Outline
  assert.equal(formatReadMinutes(1.25), '1 min');
  assert.equal(formatReadMinutes(0.2), '< 1 min');
  const tree = buildOutlineTree(mv);
  assert.equal(tree.length, 1);
  assert.equal(tree[0].result_count, 2);

  const outlineHost = dom.makeEl('div');
  let selected = null;
  const outlineCtrl = renderInvestigationOutline(outlineHost, mv, {
    onSelectNode: (id) => { selected = id; },
  });
  assert.ok(outlineHost.textContent.includes('Structure read from TeX source, v1'));
  const secBtn = outlineHost.querySelector('.inv-outline-btn');
  assert.ok(secBtn);
  secBtn.click();
  assert.equal(selected, 'n-sec0000001');
  outlineCtrl.setSelected('n-sec0000001');
  assert.equal(outlineCtrl.getSelected(), 'n-sec0000001');

  // Results list
  assert.equal(filterResultNodes(mv.nodes, 'results').length, 2);
  assert.equal(filterResultNodes(mv.nodes, 'definitions').length, 1);
  const resHost = dom.makeEl('div');
  const resCtrl = renderInvestigationResults(resHost, mv, {
    nodeTexts: { 'n-lem0000003': { text: 'For all $f,g$, $\\langle f, L g \\rangle \\ge 0$.' } },
    onSelectNode: (id) => { selected = id; },
  });
  assert.ok(resHost.textContent.includes('Lemma 1.2'));
  assert.ok(resHost.textContent.includes('cites [keller2020] in its heading'));
  assert.ok(resHost.textContent.includes('Statement uses: 1'));
  resCtrl.destroy();

  // Node card Block A on F6 shell
  const rel = collectNodeRelations(mv, 'n-thm0000005');
  assert.equal(rel.statementUses.length, 1);
  assert.equal(rel.statementUses[0].dashed, false);
  assert.equal(rel.proofUses.length, 1);
  assert.equal(rel.proofUses[0].dashed, true);

  const nodeHost = dom.makeEl('div');
  let clickedAction = null;
  let clickedCite = null;
  const cardCtrl = renderInvestigationNodeCard(nodeHost, mv, 'n-lem0000003', {
    nodeText: 'Dirichlet identity holds.',
    proofText: 'Swap $u$ and $v$.',
    hasPdf: false,
    modelConnected: false,
    onSelectNode: (id) => { selected = id; },
    onSelectCitation: (c) => { clickedCite = c.key; },
    onAction: (act) => { clickedAction = act; },
  });
  assert.ok(cardCtrl.card.querySelector('[data-block="code"]'));
  assert.ok(cardCtrl.card.querySelector('[data-block="model"]'));
  assert.ok(nodeHost.textContent.includes(NODE_NO_MODEL_TEXT));
  assert.ok(nodeHost.textContent.includes('keller2020'));
  assert.ok(nodeHost.textContent.includes('Proposition 2.1'));
  const citeBtn = nodeHost.querySelector('.inv-chip--cite');
  assert.ok(citeBtn);
  citeBtn.click();
  assert.equal(clickedCite, 'keller2020');
  const srcBtn = nodeHost.querySelectorAll('.inv-node-action-btn').find((b) => b.textContent.includes('Source lines'));
  assert.ok(srcBtn);
  srcBtn.click();
  assert.equal(clickedAction, 'source_lines');
  assert.equal(nodeHost.querySelector('.inv-node-actions').querySelector('[data-action="derive_solve"]'), null);
  assert.ok(nodeHost.querySelector('[data-handoff-action="derive_solve"]'));

  // Shared F6 GraphView mounts the V3 mapview directly
  const graphHost = dom.makeEl('div');
  createGraphView(graphHost, mv);
  assert.ok(graphHost.querySelector('svg'));

  // Strictly no "verified" anywhere on screen in Investigate mode.
  for (const host of [outlineHost, resHost, nodeHost, graphHost]) {
    const allText = collectAllStrings(host).join('\n').toLowerCase();
    assert.equal(allText.includes('verified'), false, `forbidden word "verified" found in UI output`);
  }
  assert.equal(dom.innerHtmlWrites, 0, 'no innerHTML writes without KaTeX');
});

test('V3 physics fallback and XSS payload escaping', () => {
  const dom = makeFakeDom();
  globalThis.document = dom.document;
  globalThis.window = {};

  const xss = '<img src=x onerror=alert(1)><script>alert(2)</script>';
  const physMv = {
    quality: 'partial',
    quality_line: `Structure read from TeX source (partial) — ${xss}`,
    nodes: [
      {
        id: 'n-sec1111111', kind: 'section', label: `Section 1: ${xss}`, group: 'Section 1',
        parent: null, grade: 'code', badges: [{ text: 'By code', icon: 'code', tone: 'ok' }],
        flags: [xss], stale: false, dim: false, order: 0, number: '1', title: xss,
        spans: [{ path: 'main.tex', start_line: 1, end_line: 10 }], head_cites: [], cites: [],
        words: 80, eq_count: 1, read_minutes: 0.7,
      },
      {
        id: 'n-eq11111111', kind: 'equation', label: 'Eq. (1)', group: 'Section 1',
        parent: 'n-sec1111111', grade: 'code', badges: [{ text: 'By code', icon: 'code', tone: 'ok' }],
        flags: [], stale: false, dim: false, order: 1, number: '1', title: null,
        spans: [{ path: 'main.tex', start_line: 5, end_line: 7 }], head_cites: [], cites: [],
        words: 10, eq_count: 0, read_minutes: 0.3,
      },
    ],
    edges: [],
    stats: [{ section_tag: 'n-sec1111111', words: 80, read_minutes: 0.7, counts: { equation: 1 } }],
    bib: [],
  };

  const banner = createQualityBanner(physMv);
  assert.ok(banner.textContent.includes(xss));
  assert.equal(banner.querySelectorAll('script').length, 0);
  assert.equal(banner.querySelectorAll('img').length, 0);

  const resHost = dom.makeEl('div');
  renderInvestigationResults(resHost, physMv, {
    nodeTexts: { 'n-eq11111111': { text: xss } },
  });
  assert.ok(resHost.textContent.includes(PHYSICS_EMPTY_NOTE));
  assert.ok(resHost.textContent.includes('Equation 1') || resHost.textContent.includes('Eq. (1)'));
  assert.equal(resHost.querySelectorAll('script').length, 0);
  assert.equal(resHost.querySelectorAll('img').length, 0);
  assert.equal(dom.innerHtmlWrites, 0);
});

test('#3-#6 Investigate CSS container queries, whole-map layout, word-wrapping, control rules, and reading-plan separators', () => {
  const invCss = fs.readFileSync(path.join(assetsDir, 'investigation.css'), 'utf8');
  const shellCss = fs.readFileSync(path.join(assetsDir, 'investigation_shell.css'), 'utf8');
  const wholeCss = fs.readFileSync(path.join(assetsDir, 'investigation_wholemap.css'), 'utf8');

  // #3: V3 lifts 790px cap; panel uses container queries instead of @media 900px; min 280px column tracks.
  assert.match(invCss, /#app-shell\[data-investigation-v3="true"\]\s+\.investigation-inner\s*\{[^}]*max-width:\s*1680px/);
  assert.match(shellCss, /#investigation-panel\s*\{[^}]*container:\s*inv-panel\s*\/\s*inline-size/);
  assert.doesNotMatch(shellCss, /@media\s*\(max-width:\s*900px\)/);
  assert.match(shellCss, /@container\s+inv-panel\s*\(max-width:\s*1000px\)/);
  assert.match(shellCss, /minmax\(280px,\s*300px\)\s+minmax\(380px,\s*1fr\)\s+minmax\(280px,\s*340px\)/);
  assert.match(shellCss, /\.inv-col\s*\{[^}]*min-width:\s*0/);
  assert.match(shellCss, /\.inv-node-action-btn\s*\{[^}]*white-space:\s*nowrap/);

  // #4: Whole paper graph spans full width without overlapping banner and enlarges viewport.
  assert.match(shellCss, /\.inv-shell:has\(\.inv-wm-root\[data-mode="whole"\]\)\s+\.inv-col--center/);
  assert.match(wholeCss, /\.inv-wm-root\[data-mode="whole"\]\s+\.gv-viewport\s*\{[^}]*height:\s*min\(72vh,\s*760px\)/);

  // #5: No mid-word break anywhere on .investigation-inner or node statement/proof bodies.
  const innerRule = invCss.match(/\.investigation-inner\s*\{[^}]*\}/)?.[0] || '';
  assert.doesNotMatch(innerRule, /overflow-wrap:\s*anywhere/);
  assert.match(innerRule, /overflow-wrap:\s*break-word/);
  assert.match(invCss, /\.investigation-anchor\s+pre\s*\{[^}]*overflow-wrap:\s*anywhere/);
  assert.doesNotMatch(shellCss, /word-break:\s*break-word/);
  assert.match(shellCss, /\.inv-node-statement[\s\S]*?overflow-wrap:\s*break-word;\s*word-break:\s*normal/);
  assert.match(shellCss, /\.inv-node-proof-body[\s\S]*?overflow-wrap:\s*break-word;\s*word-break:\s*normal/);

  // #6: Missing CSS rules for controls & reading-plan separators in JS.
  for (const sel of ['.inv-skip-times', '.inv-symbol-input', '.inv-v10-notes-form', '.inv-v10-notes-input', '.inv-v10-notes-header', '.inv-v10-notes-controls', '.ui-run-bar', '.ui-run-bar .ui-run-bar-btn']) {
    assert.ok(shellCss.includes(sel), `investigation_shell.css must define ${sel}`);
  }
  const dom = makeFakeDom();
  globalThis.document = {
    ...dom.document,
    createTextNode: (v) => ({ tagName: '#TEXT', textContent: String(v ?? ''), classList: { contains: () => false }, attributes: new Map(), children: [] }),
  };
  const stripHost = dom.makeEl('div');
  renderReadingPlanStrip(stripHost, {
    empty: false,
    basis: 'explicit',
    statement_minutes: 58,
    proof_minutes: 58,
    unreferenced_minutes: 119,
    sections: [],
  });
  assert.match(stripHost.querySelector('.inv-skip-times').textContent, /Main statements: 58 min\s*·\s*Full proofs: 58 min\s*·\s*Unreferenced: 119 min/);
});

test('#2 investigation_v3_shell ask action dispatches bubbling input event after setting #composer-input value', async (t) => {
  const dom = makeFakeDom();
  const byId = new Map();
  const composerInput = dom.makeEl('textarea');
  composerInput.id = 'composer-input';
  const dispatched = [];
  composerInput.dispatchEvent = (ev) => { dispatched.push(ev); return true; };
  const shellHost = dom.makeEl('div');
  shellHost.id = 'investigation-v3-shell';
  byId.set('composer-input', composerInput);
  byId.set('investigation-v3-shell', shellHost);

  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  t.after(() => {
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
  });
  globalThis.document = {
    ...dom.document,
    getElementById: (id) => byId.get(id) || null,
  };
  globalThis.window = { addEventListener() {}, removeEventListener() {} };

  const shellSrc = fs.readFileSync(path.join(assetsDir, 'investigation_v3_shell.js'), 'utf8')
    .replace(/(['"])\/assets\/([^'"]+)\1/g, (_, _q, file) => JSON.stringify(new URL(`../assets/${file}`, import.meta.url).href));
  const { createInvestigationV3Controller } = await import(`data:text/javascript;base64,${Buffer.from(shellSrc, 'utf8').toString('base64')}`);
  const ctrl = createInvestigationV3Controller({
    api: {
      getInvestigationMapview: async () => ({
        etag: 'h1',
        skeleton_seq: 1,
        source_id: 's1',
        nodes: [{ id: 'n-thm1', kind: 'theorem', label: 'Theorem 1', spans: [] }],
        edges: [],
        bib: [],
      }),
      getInvestigationNodeText: async () => ({ text: 'Body' }),
    },
  });
  await ctrl.syncSession('sess-ask', {
    mode: 'investigation',
    investigation: { source_id: 's1', skeleton_seq: 1 },
    sources: [{ source_id: 's1', format: 'tex' }],
    events: [{ seq: 1 }],
  }, {});
  shellHost.querySelector('[data-action="ask"]').click();
  assert.match(composerInput.value, /Theorem 1/);
  assert.equal(dispatched.length, 1);
  assert.equal(dispatched[0].type, 'input');
  assert.equal(dispatched[0].bubbles, true);
});

test('#3/#5/#6 outline subsection stacking, results filter pills, and wholemap focus grid stay responsive without @media (max-width: 900px)', () => {
  const shellCss = fs.readFileSync(path.join(assetsDir, 'investigation_shell.css'), 'utf8');
  const wholemapCss = fs.readFileSync(path.join(assetsDir, 'investigation_wholemap.css'), 'utf8');
  assert.match(shellCss, /\.inv-outline-item\s*\{[^}]*flex-direction:\s*column/);
  assert.match(shellCss, /\.inv-outline-btn\.is-selected/);
  assert.match(shellCss, /\.inv-results-filter-pill\.is-active/);
  assert.doesNotMatch(wholemapCss, /@media\s*\(max-width:\s*900px\)/);
  assert.match(wholemapCss, /\.inv-wm-focus-grid\s*\{[^}]*auto-fit,\s*minmax\(min\(100%,\s*175px\),\s*1fr\)/);
});
