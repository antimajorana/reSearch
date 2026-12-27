// WP6-Surfaces-2 multi-surface regression suite: runs the same tricky Markdown + LaTeX + XSS
// inputs across Chat stream, Investigate answer, Solve setup/steps/result sheet, Graph nodes,
// Session rail & topbar titles, Tool trace/verdict cards, and LaTeX manuscript preview.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { createRequire } from 'node:module';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { renderTopbarSessionTitle, syncTopbarSessionMenu } from '../assets/app_topbar.js';
import { createGraphView } from '../assets/graph_view.js';
import { renderLatexPreview, resetMathMacros } from '../assets/rich_render.js';
import { createSolveSetupView, renderSafeMathPreview } from '../assets/solve_setup.js';
import { createSolveWorkspace } from '../assets/solve_steps.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(__dirname, '..');
const assetsDir = path.join(crateRoot, 'assets');
const katex = createRequire(import.meta.url)(path.join(crateRoot, 'vendor', 'katex', 'katex.min.js'));

const NESTED_DELIMS = '$$\\sum_{i=1}^n x_i \\text{ for $x_i > 0$}$$';
const CURRENCY_TEXT = 'The sensor costs $5 while $E = mc^2$ holds for \\$100 setups.';
const SESSION_MATH_TITLE = 'Compute $\\int_0^1 x^2\\,dx$ for \\$5';
const STREAM_CHUNK_1 = 'Energy $E = m';
const STREAM_CHUNK_2 = 'c^2$ done';
const TABLE_FENCE_MATH = [
  '| Quantity | Formula |', '| :--- | :---: |', '| Energy | $E = mc^2$ |', '',
  '```', '$not_math$', '```', '',
  '\\[ \\nabla \\cdot \\mathbf{E} = \\rho / \\varepsilon_0 \\]', '',
  '\\begin{align}a &= b\\end{align}',
].join('\n');
const MALFORMED_TEX = 'Check $\\frac{1}{$ carefully.';
const COMBINED_XSS = '<img src=x onerror=alert(1)> <script>alert(1)</script> [x](javascript:alert(1))';

const countInline = (h) => (h.match(/class="katex"/g) || []).length - (h.match(/class="katex-display"/g) || []).length;
const countDisplay = (h) => (h.match(/class="math-display(?:\s|")/g) || []).length;
const countAnyKatex = (h) => (h.match(/class="katex"/g) || []).length;
const visibleText = (h) => String(h || '')
  .replace(/<pre\b[^>]*>[\s\S]*?<\/pre>/gi, '').replace(/<code\b[^>]*>[\s\S]*?<\/code>/gi, '')
  .replace(/<[^>]+>/g, '').replaceAll('&lt;', '<').replaceAll('&gt;', '>')
  .replaceAll('&quot;', '"').replaceAll('&#39;', "'").replaceAll('&amp;', '&');

function assertNoXss(html, label = 'surface') {
  const s = String(html || '');
  assert.doesNotMatch(s, /<script\b/i, `${label}: unescaped <script>`);
  assert.doesNotMatch(s, /<img\b/i, `${label}: unescaped <img>`);
  for (const tag of s.match(/<[^>]+>/g) || []) {
    const stripped = tag.replace(/="[^"]*"/g, '').replace(/='[^']*'/g, '');
    assert.doesNotMatch(stripped, /\bon[a-z]+\s*=/i, `${label}: event handler in ${tag}`);
    assert.doesNotMatch(tag, /href\s*=\s*["']\s*javascript:/i, `${label}: javascript: href in ${tag}`);
  }
}

function assertCurrencyRendered(html, label) {
  assert.ok(!html.includes('katex-error'), `${label}: katex-error`);
  assert.equal(countAnyKatex(html), 1, `${label}: expected 1 formula:\n${html}`);
  const vis = visibleText(html);
  assert.ok(vis.includes('The sensor costs $5 while '), `${label}: $5 mangled in "${vis}"`);
  assert.ok(vis.includes(' holds for $100 setups.'), `${label}: \\$100 mangled in "${vis}"`);
  assertNoXss(html, label);
}

function assertMalformedFallback(html, label) {
  assert.ok(html && html.length > 0, `${label}: empty fallback`);
  assert.ok(!html.includes('katex-error'), `${label}: emitted .katex-error`);
  assert.match(html, /class="math-source-fallback"/, `${label}: missing .math-source-fallback`);
  assert.ok(html.includes('\\frac{1}{'), `${label}: raw source lost`);
  assertNoXss(html, label);
}

function assertTableFenceDisplay(html, label) {
  assert.ok(!html.includes('katex-error') && !html.includes('math-source-fallback'), `${label}: error/fallback`);
  assert.match(html, /<table\b/, `${label}: missing table`);
  assert.match(html, /<pre><code\b[^>]*>\$not_math\$<\/code><\/pre>/, `${label}: fenced $not_math$ altered`);
  assert.equal(countInline(html), 1, `${label}: expected 1 inline formula`);
  assert.equal(countDisplay(html), 2, `${label}: expected 2 display formulas`);
  assertNoXss(html, label);
}

function makeRichFakeDom() {
  const byId = new Map();
  let doc = null;
  const makeNode = (tag = 'div', ns = null) => {
    let text = '', html = '';
    const attrs = new Map(), classes = new Set(), listeners = new Map();
    const node = {
      tagName: String(tag).toUpperCase(), namespaceURI: ns, ownerDocument: doc, parentNode: null,
      children: [], options: [], dataset: {}, style: {}, type: '', value: '', placeholder: '', title: '',
      hidden: false, disabled: false, checked: false, selected: false, open: false, rows: 0,
      tabIndex: 0, clientWidth: 720, clientHeight: 420, scrollHeight: 0, scrollTop: 0,
      get id() { return attrs.get('id') || ''; },
      set id(v) { const s = String(v || ''); attrs.set('id', s); if (s) byId.set(s, node); },
      get firstChild() { return node.children[0] || null; },
      get className() { return [...classes].join(' '); },
      set className(v) { classes.clear(); for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c); },
      classList: {
        add: (...cs) => cs.forEach((c) => c && classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
        toggle: (c, f) => { const on = f === undefined ? !classes.has(c) : Boolean(f); if (on) classes.add(c); else classes.delete(c); return on; },
      },
      get textContent() { return node.children.length ? node.children.map((c) => c.textContent ?? '').join('') : text; },
      set textContent(v) { node.children = []; text = String(v ?? ''); html = ''; },
      get innerHTML() { return html; },
      set innerHTML(v) { node.children = []; html = String(v ?? ''); text = visibleText(html); },
      setAttribute(k, v) { attrs.set(String(k), String(v)); if (k === 'id') byId.set(String(v), node); if (k === 'class') node.className = v; },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      removeAttribute(k) { attrs.delete(String(k)); },
      getAttributes: () => attrs,
      contains(target) { return Boolean(target && (target === node || node.children.some((c) => c?.contains?.(target)))); },
      focus() { if (doc) doc.activeElement = node; },
      append(...nodes) { for (const n of nodes) { if (!n) continue; if (typeof n === 'object') n.parentNode = node; node.children.push(n); } },
      appendChild(n) { node.append(n); return n; },
      removeChild(n) { const i = node.children.indexOf(n); if (i >= 0) { node.children.splice(i, 1); if (n && typeof n === 'object') n.parentNode = null; } return n; },
      remove() { node.parentNode?.removeChild?.(node); },
      replaceChildren(...nodes) { for (const c of node.children) if (c && typeof c === 'object') c.parentNode = null; node.children = []; text = ''; html = ''; node.append(...nodes); },
      addEventListener(type, fn) { if (!listeners.has(type)) listeners.set(type, []); listeners.get(type).push(fn); },
      removeEventListener(type, fn) { if (listeners.has(type)) listeners.set(type, listeners.get(type).filter((f) => f !== fn)); },
      dispatch(type, extra = {}) {
        const ev = { type, target: node, currentTarget: node, preventDefault() {}, stopPropagation() {}, ...extra };
        for (const fn of [...(listeners.get(type) || [])]) fn(ev);
        return ev;
      },
      querySelector(sel) { return node.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n?.tagName || n.tagName === '#TEXT') return false;
          if (sel === '.msg-row.assistant[data-live="true"]') return n.classList.contains('msg-row') && n.classList.contains('assistant') && n.dataset?.live === 'true';
          if (sel.startsWith('#')) return n.id === sel.slice(1);
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const attr = sel.match(/^([a-zA-Z0-9_-]+)?\[([^=\]]+)(?:="([^"]*)")?\]$/);
          if (attr) return (!attr[1] || n.tagName === attr[1].toUpperCase()) && (attr[3] === undefined ? n.getAttribute(attr[2]) !== null : n.getAttribute(attr[2]) === attr[3]);
          return n.tagName === sel.toUpperCase();
        };
        const visit = (n) => { for (const c of n.children || []) { if (match(c)) out.push(c); visit(c); } };
        visit(node);
        return out;
      },
    };
    return node;
  };
  const prevDoc = globalThis.document, prevWin = globalThis.window;
  doc = {
    activeElement: null,
    createElement: (tag) => makeNode(tag, null),
    createElementNS: (ns, tag) => makeNode(tag, ns),
    createTextNode: (t) => ({ tagName: '#TEXT', textContent: String(t ?? ''), appendData(d) { this.textContent += d; } }),
    getElementById: (id) => byId.get(id) || null,
  };
  globalThis.document = doc;
  globalThis.window = { katex };
  return {
    doc,
    makeEl: (tag = 'div', id = '') => { const n = makeNode(tag, null); if (id) n.id = id; return n; },
    restore() { globalThis.document = prevDoc; globalThis.window = prevWin; },
  };
}

const toDataUrl = (src) => `data:text/javascript;base64,${Buffer.from(src, 'utf8').toString('base64')}`;
const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);

function importRewritten(file, map) {
  let src = fs.readFileSync(path.join(assetsDir, file), 'utf8');
  for (const [k, v] of Object.entries(map)) src = src.replaceAll(k, v);
  return import(toDataUrl(src));
}

async function loadTraceCards() {
  const srcLinksUrl = JSON.stringify(toDataUrl(
    fs.readFileSync(path.join(assetsDir, 'source_links.js'), 'utf8').replaceAll("'/assets/math.js'", mathUrl),
  ));
  return importRewritten('trace_cards.js', { "'/assets/math.js'": mathUrl, "'/assets/rich_render.js'": richUrl, "'/assets/source_links.js'": srcLinksUrl });
}

const loadSessionRail = () => importRewritten('session_rail.js', { "'/assets/math.js'": mathUrl, "'/assets/rich_render.js'": richUrl });

async function loadStream() {
  const apiStub = JSON.stringify(toDataUrl('export const respondApproval = async () => ({});'));
  const traceStub = JSON.stringify(toDataUrl('export const buildHonestyNoticeCard = () => null; export const buildStructuredTraceCard = () => document.createElement("div"); export const buildVerificationVerdictCard = () => null;'));
  const stepCitesUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'step_cites.js')).href);
  const paperCitesUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'paper_cites.js')).href);
  const turnsUrl = JSON.stringify(toDataUrl(
    fs.readFileSync(path.join(assetsDir, 'stream_turns.js'), 'utf8')
      .replaceAll("'/assets/math.js'", mathUrl).replaceAll("'/assets/rich_render.js'", richUrl)
      .replaceAll("'/assets/step_cites.js'", stepCitesUrl).replaceAll("'/assets/paper_cites.js'", paperCitesUrl)
      .replaceAll("'/assets/trace_cards.js'", traceStub),
  ));
  return importRewritten('stream.js', {
    "'/assets/api.js'": apiStub, "'/assets/math.js'": mathUrl, "'/assets/rich_render.js'": richUrl,
    "'/assets/step_cites.js'": stepCitesUrl, "'/assets/paper_cites.js'": paperCitesUrl,
    "'/assets/trace_cards.js'": traceStub, "'/assets/stream_turns.js'": turnsUrl,
  });
}

const loadInvestigationAnswer = () => importRewritten('investigation_answer.js', {
  "'/assets/math.js'": mathUrl, "'/assets/rich_render.js'": richUrl,
  "'/assets/paper_cites.js'": JSON.stringify(toDataUrl('export const linkLineCitations = () => {};')),
});

test('Chat stream (stream.js) renders full tricky suite + mid-stream split upgrade cleanly', async () => {
  const dom = makeRichFakeDom();
  try {
    resetMathMacros();
    const stream = await loadStream();
    const streamRoot = dom.makeEl('div', 'message-stream');
    stream.initStream();

    stream.handleTextDelta({ delta: STREAM_CHUNK_1 });
    const liveBody = streamRoot.querySelector('.msg-assistant-body');
    assert.ok(liveBody && !liveBody.innerHTML.includes('katex-error'));
    assert.match(liveBody.innerHTML, /math-source-fallback/);
    assert.ok(liveBody.innerHTML.includes('$E = m'));

    stream.handleTextDelta({ delta: STREAM_CHUNK_2 });
    assert.ok(!liveBody.innerHTML.includes('katex-error') && !liveBody.innerHTML.includes('math-source-fallback'));
    assert.equal(countInline(liveBody.innerHTML), 1);

    stream.finalizeLiveAssistant(NESTED_DELIMS);
    assert.equal(countDisplay(liveBody.innerHTML), 1);
    assert.ok(!liveBody.innerHTML.includes('katex-error') && !visibleText(liveBody.innerHTML).includes('$'));

    for (const [label, payload, check] of [
      ['stream-currency', CURRENCY_TEXT, (h) => assertCurrencyRendered(h, 'stream-currency')],
      ['stream-table', TABLE_FENCE_MATH, (h) => assertTableFenceDisplay(h, 'stream-table')],
      ['stream-malformed', MALFORMED_TEX, (h) => assertMalformedFallback(h, 'stream-malformed')],
      ['stream-xss', COMBINED_XSS, (h) => { assertNoXss(h, 'stream-xss'); assert.ok(h.length > 0); }],
    ]) {
      stream.renderSessionStream('s-1', { messages: [{ role: 'assistant', text: payload }] });
      check(streamRoot.querySelector('.msg-assistant-body').innerHTML);
    }
  } finally { dom.restore(); }
});

test('Investigate answer (investigation_answer.js) renders full tricky suite cleanly', async () => {
  const dom = makeRichFakeDom();
  try {
    resetMathMacros();
    const { createAnswerCard } = await loadInvestigationAnswer();
    const host = dom.makeEl('section');
    const card = createAnswerCard(host);
    const runCase = (question, text) => {
      card.update([{ question, text, cites: [] }]);
      return {
        qHtml: host.querySelector('.investigation-answer-question')?.innerHTML || '',
        bodyHtml: host.querySelector('.investigation-answer-body')?.innerHTML || '',
      };
    };
    const nested = runCase(SESSION_MATH_TITLE, NESTED_DELIMS);
    assert.equal(countInline(nested.qHtml), 1);
    assert.equal(countDisplay(nested.bodyHtml), 1);
    assert.ok(!nested.bodyHtml.includes('katex-error') && !visibleText(nested.bodyHtml).includes('$'));
    assertCurrencyRendered(runCase(CURRENCY_TEXT, CURRENCY_TEXT).bodyHtml, 'investigate-currency');
    assertTableFenceDisplay(runCase('Q', TABLE_FENCE_MATH).bodyHtml, 'investigate-table');
    assertMalformedFallback(runCase('Q', MALFORMED_TEX).bodyHtml, 'investigate-malformed');
    const xssRes = runCase(COMBINED_XSS, COMBINED_XSS);
    assertNoXss(xssRes.qHtml, 'investigate-q-xss');
    assertNoXss(xssRes.bodyHtml, 'investigate-body-xss');
  } finally { dom.restore(); }
});

test('Solve live statement preview (solve_setup.js / solve_setup_fields.js) handles full tricky suite', () => {
  const dom = makeRichFakeDom();
  try {
    resetMathMacros();
    const host = dom.makeEl('div');
    createSolveSetupView(host, { katex, initial: { statement: NESTED_DELIMS } });
    const preview = host.querySelector('[data-testid="solve-katex-preview"]');
    assert.equal(countDisplay(preview.innerHTML), 1);
    assert.ok(!preview.innerHTML.includes('katex-error') && !visibleText(preview.innerHTML).includes('$'));

    const stmtIn = host.querySelector('[data-testid="solve-statement-input"]');
    const drive = (txt) => { stmtIn.value = txt; stmtIn.dispatch('input'); return preview.innerHTML; };
    assertCurrencyRendered(drive(CURRENCY_TEXT), 'solve-preview-currency');
    assertTableFenceDisplay(drive(TABLE_FENCE_MATH), 'solve-preview-table');
    assertMalformedFallback(drive(MALFORMED_TEX), 'solve-preview-malformed');
    assertNoXss(drive(COMBINED_XSS), 'solve-preview-xss');

    const box = dom.makeEl('div');
    renderSafeMathPreview(box, TABLE_FENCE_MATH, katex);
    assertTableFenceDisplay(box.innerHTML, 'solve-preview-direct');
  } finally { dom.restore(); }
});

test('Solve steps & result sheet (solve_steps.js) render prose/math via rich_render while enforcing R5', () => {
  const dom = makeRichFakeDom();
  try {
    resetMathMacros();
    const host = dom.makeEl('div');
    const ws = createSolveWorkspace(host, {
      handles: [{ handle: 'e1@1', latex: 'x^2', portable: true }],
      steps: [
        {
          entry_id: 'e-1', entry_type: 'derivation', summary: CURRENCY_TEXT, details: TABLE_FENCE_MATH,
          latex: 'SPOOFED_STEP_LATEX_MUST_NOT_APPEAR',
          claims: [{ form: 'equation', lhs: 'e1@1', rhs: 'e1@1', relation: 'eq' }],
          badge: { own: 'checked_numerically', effective: 'checked_numerically', label: 'Numerically checked' },
        },
        {
          entry_id: 'e-2', entry_type: 'derivation', summary: MALFORMED_TEX, details: `${NESTED_DELIMS}\n\n${COMBINED_XSS}`,
          badge: { own: 'unchecked', effective: 'unchecked', label: 'Unchecked' },
        },
      ],
      done: {
        status: 'finished_open_items', final_entry_id: 'e-1',
        criteria: [{ id: 'c1', kind: 'user_confirms', params: { text: SESSION_MATH_TITLE }, met: false }],
        open_items: [SESSION_MATH_TITLE],
        summary_markdown: `${CURRENCY_TEXT}\n\n${TABLE_FENCE_MATH}\n\n${MALFORMED_TEX}\n\n${COMBINED_XSS}`,
      },
      graph: { nodes: [], edges: [], legend: [] },
    }, { katex });

    const cards = host.querySelectorAll('[data-testid="solve-step-card"]');
    assertCurrencyRendered(cards[0].querySelector('.solve-step-summary').innerHTML, 'solve-step-summary-currency');
    assertTableFenceDisplay(cards[0].querySelector('.solve-step-details').innerHTML, 'solve-step-details-table');
    assert.ok(!cards[0].textContent.includes('SPOOFED_STEP_LATEX_MUST_NOT_APPEAR'));
    assertMalformedFallback(cards[1].querySelector('.solve-step-summary').innerHTML, 'solve-step-summary-malformed');
    const det2 = cards[1].querySelector('.solve-step-details').innerHTML;
    assert.equal(countDisplay(det2), 1);
    assertNoXss(det2, 'solve-step-details-xss');

    const critHtml = host.querySelector('.solve-criterion-name').innerHTML;
    assert.equal(countInline(critHtml), 1);
    assert.ok(visibleText(critHtml).includes('$5'));
    const sheetSummary = host.querySelector('[data-testid="solve-result-summary"]').innerHTML;
    assert.match(sheetSummary, /<table\b/);
    assert.match(sheetSummary, /<pre><code\b[^>]*>\$not_math\$<\/code><\/pre>/);
    assert.match(sheetSummary, /class="math-source-fallback"/);
    assert.ok(!sheetSummary.includes('katex-error'));
    assertNoXss(sheetSummary, 'solve-result-summary');
    ws.update({ setup: {}, solver_replies: [{ seq: 3, question: COMBINED_XSS,
      text: TABLE_FENCE_MATH + '\n\n' + COMBINED_XSS }] });
    const reply = host.querySelector('.solve-response-body').innerHTML;
    assertTableFenceDisplay(reply, 'solve-response');
    assertNoXss(reply, 'solve-response');
    assertNoXss(host.querySelector('.solve-response-question').querySelector('.rich-prose').innerHTML, 'follow-up');
    const steps = Array.from({ length: 100 }, (_, i) => ({
      entry_id: `e-${i}`, entry_type: 'derivation', summary: 'A derivation step',
      details: TABLE_FENCE_MATH, badge: { own: 'unchecked', label: 'Unchecked' },
    }));
    ws.update({ steps, graph: { nodes: [], edges: [], legend: [] } });
    const first = host.querySelector('.solve-step-caret');
    const details = first.querySelector('.solve-step-details');
    assert.equal(details.textContent, TABLE_FENCE_MATH);
    first.dispatch('toggle');
    assertTableFenceDisplay(details.innerHTML, 'expanded step in a long derivation');
    ws.setConnectedModels([]);
    assert.equal(host.querySelector('.solve-step-caret'), first);
    ws.destroy();
  } finally { dom.restore(); }
});

test('Graph node labels & details (graph_view.js) render via rich_render while keeping SVG text safe', () => {
  const dom = makeRichFakeDom();
  try {
    resetMathMacros();
    const host = dom.makeEl('div');
    const gv = createGraphView(host, {
      nodes: [
        { id: 'n1', label: CURRENCY_TEXT, detail: TABLE_FENCE_MATH, group: 'Lane <script>1</script>', grade: 'code', badges: [], flags: [SESSION_MATH_TITLE] },
        { id: 'n2', label: MALFORMED_TEX, detail: `${NESTED_DELIMS}\n\n${COMBINED_XSS}`, group: 'Lane <script>1</script>', grade: 'model', badges: [], flags: [COMBINED_XSS] },
      ],
      edges: [{ src: 'n1', dst: 'n2', kind: 'uses', role: 'statement', basis: 'code' }],
      legend: [],
    }, { katex });
    const labels = gv.element.querySelectorAll('.gv-node-label');
    const details = gv.element.querySelectorAll('.gv-node-detail');
    const flags = gv.element.querySelectorAll('.gv-node-flag');
    assertCurrencyRendered(labels[0].innerHTML, 'graph-label-currency');
    assertTableFenceDisplay(details[0].innerHTML, 'graph-detail-table');
    assert.equal(countInline(flags[0].innerHTML), 1);
    assertMalformedFallback(labels[1].innerHTML, 'graph-label-malformed');
    assert.equal(countDisplay(details[1].innerHTML), 1);
    assertNoXss(details[1].innerHTML, 'graph-detail-xss');
    assertNoXss(flags[1].innerHTML, 'graph-flag-xss');
    const laneTitle = gv.element.querySelector('.gv-lane-title');
    assert.equal(laneTitle.tagName, 'TEXT');
    assert.equal(laneTitle.innerHTML, '');
    assert.equal(laneTitle.textContent, 'Lane <script>1</script>');
    gv.destroy();
  } finally { dom.restore(); }
});

test('Session rail titles (session_rail.js) and topbar header (app_topbar.js) render inline math safely', async () => {
  const dom = makeRichFakeDom();
  try {
    resetMathMacros();
    const rail = await loadSessionRail();
    const nav = dom.makeEl('nav');
    rail.renderSessionRailList(nav, {
      activeSessionId: 's1', katex,
      sessions: [
        { id: 's1', mode: 'solve', title: SESSION_MATH_TITLE, archived: false },
        { id: 's2', mode: 'investigation', title: CURRENCY_TEXT, archived: false },
        { id: 's3', mode: 'research', title: NESTED_DELIMS, archived: false },
        { id: 's4', mode: 'solve', title: MALFORMED_TEX, archived: false },
        { id: 's5', mode: 'solve', title: COMBINED_XSS, archived: false },
      ],
    });
    const rowHtmls = nav.children.map((r) => r.children[0].innerHTML);
    assert.equal(countInline(rowHtmls[0]), 1);
    assert.ok(visibleText(rowHtmls[0]).includes('$5') && !rowHtmls[0].includes('katex-error'));
    assertCurrencyRendered(rowHtmls[1], 'rail-currency');
    assert.equal(countInline(rowHtmls[2]), 1);
    assertMalformedFallback(rowHtmls[3], 'rail-malformed');
    assertNoXss(rowHtmls[4], 'rail-xss');

    const titleEl = dom.makeEl('h1', 'active-session-title');
    renderTopbarSessionTitle(titleEl, SESSION_MATH_TITLE, { katex });
    assert.equal(countInline(titleEl.innerHTML), 1);
    assert.ok(visibleText(titleEl.innerHTML).includes('$5'));
    syncTopbarSessionMenu({ titleEl, renderOpts: { katex } }, { id: 's2', title: CURRENCY_TEXT });
    assertCurrencyRendered(titleEl.innerHTML, 'topbar-currency');
    renderTopbarSessionTitle(titleEl, MALFORMED_TEX, { katex });
    assertMalformedFallback(titleEl.innerHTML, 'topbar-malformed');
    renderTopbarSessionTitle(titleEl, COMBINED_XSS, { katex });
    assertNoXss(titleEl.innerHTML, 'topbar-xss');
    renderTopbarSessionTitle(titleEl, 'Plain crisp title', { katex });
    assert.equal(titleEl.textContent, 'Plain crisp title');
  } finally { dom.restore(); }
});

test('Tool result cards (trace_cards.js) render prose via rich_render while keeping JSON/code escaped', async () => {
  const dom = makeRichFakeDom();
  try {
    resetMathMacros();
    const trace = await loadTraceCards();
    const delCard = trace.buildStructuredTraceCard({
      call_id: 'c-del', tool: 'delegate_compute', status: 'ok',
      args: { task: SESSION_MATH_TITLE },
      output: JSON.stringify({ model: 'gpt-5', summary: `${CURRENCY_TEXT}\n\n${TABLE_FENCE_MATH}\n\n${NESTED_DELIMS}` }),
    }, { katex });
    assert.ok(!delCard.innerHTML.includes('katex-error'));
    assert.match(delCard.innerHTML, /<table\b/);
    assert.match(delCard.innerHTML, /<pre><code\b[^>]*>\$not_math\$<\/code><\/pre>/);
    assert.ok(countDisplay(delCard.innerHTML) >= 3);
    assertNoXss(delCard.innerHTML, 'trace-delegation');

    const badCard = trace.buildStructuredTraceCard({
      call_id: 'c-bad', tool: 'ledger_append', status: 'ok',
      args: { summary: `${MALFORMED_TEX} ${COMBINED_XSS}` },
      output: JSON.stringify({ entry_id: 'e-7' }),
    }, { katex });
    assertMalformedFallback(badCard.innerHTML, 'trace-ledger-malformed');

    const rawCard = trace.buildStructuredTraceCard({
      call_id: 'c-raw', tool: 'custom_json_tool', status: 'ok',
      args: { query: 'x' },
      output: JSON.stringify({ code: '$E = mc^2$', raw: '<script>alert(1)</script>' }),
    }, { katex });
    assert.match(rawCard.innerHTML, /<pre class="trace-io">/);
    assert.equal(countAnyKatex(rawCard.innerHTML), 0);
    assertNoXss(rawCard.innerHTML, 'trace-raw-json');

    const verdict = trace.buildVerificationVerdictCard({
      verified_status: 'unverified', verification_rounds: 1, recovery: TABLE_FENCE_MATH,
      verifications: [{ verified_status: 'unverified', summary: `${CURRENCY_TEXT}\n\n${MALFORMED_TEX}`, issues: [{ severity: 'major', description: COMBINED_XSS }] }],
    }, null, null, { katex });
    assert.ok(verdict && !verdict.innerHTML.includes('katex-error'));
    assert.match(verdict.innerHTML, /class="math-source-fallback"/);
    assert.match(verdict.innerHTML, /<table\b/);
    assertNoXss(verdict.innerHTML, 'trace-verdict');
  } finally { dom.restore(); }
});

test('LaTeX preview (rich_render.js / tex_preview.js) handles nested math, currency, malformed TeX, and XSS', () => {
  const dom = makeRichFakeDom();
  try {
    resetMathMacros();
    const host = dom.makeEl('div');
    const texDoc = [
      '\\begin{document}', '\\section{Overview \\$5 and $E = mc^2$}', NESTED_DELIMS,
      '\\[ \\nabla \\cdot \\mathbf{E} = \\rho / \\varepsilon_0 \\]', '\\begin{align}a &= b\\end{align}',
      MALFORMED_TEX, COMBINED_XSS, '\\end{document}',
    ].join('\n\n');
    const texHtml = renderLatexPreview(host, texDoc, { katex, path: 'paper.tex' });
    assert.ok(!texHtml.includes('katex-error') && countDisplay(texHtml) >= 3);
    assert.match(texHtml, /class="math-source-fallback"/);
    assertNoXss(texHtml, 'latex-preview-tex');

    const mdHtml = renderLatexPreview(host, `${CURRENCY_TEXT}\n\n${TABLE_FENCE_MATH}`, { katex, path: 'notes.md' });
    assert.ok(!mdHtml.includes('katex-error'));
    assert.match(mdHtml, /<table\b/);
    assert.match(mdHtml, /<pre><code\b[^>]*>\$not_math\$<\/code><\/pre>/);
    assertNoXss(mdHtml, 'latex-preview-md');
  } finally { dom.restore(); }
});

test('WP6-Surfaces-2 touched/created files satisfy the 600-line ceiling', () => {
  for (const [rel, maxLines] of [
    ['assets/solve_setup.js', 600], ['assets/solve_setup_fields.js', 600], ['assets/solve_steps.js', 599],
    ['assets/graph_view.js', 600], ['assets/session_rail.js', 600], ['assets/app_topbar.js', 550],
    ['assets/trace_cards.js', 600], ['tests/rich_render_surfaces.test.mjs', 550],
  ]) {
    const src = fs.readFileSync(path.join(crateRoot, rel), 'utf8');
    const lines = src.split(/\r?\n/).length - (src.endsWith('\n') ? 1 : 0);
    assert.ok(lines <= maxLines, `${rel} is ${lines} lines (limit ${maxLines})`);
  }
});
