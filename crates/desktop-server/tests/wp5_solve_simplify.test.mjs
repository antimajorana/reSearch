// WP5-B regression tests: Solve setup progressive disclosure, Result-Sheet Write-up placement,
// plain wording without raw internal identifiers, focus preservation, and zero innerHTML.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { createModeStagesController } from '../assets/mode_stages.js';
import { createSolveSetupView } from '../assets/solve_setup.js';
import { createSolveWorkspace } from '../assets/solve_steps.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(__dirname, '..', 'assets');

function makeWp5Dom() {
  let innerHtmlWrites = 0;
  const byId = new Map();
  const docListeners = new Map();
  const clickedLinks = [];
  let doc = null;

  const makeEl = (tag = 'div', ns = null) => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const node = {
      tagName: String(tag).toUpperCase(),
      namespaceURI: ns,
      ownerDocument: doc,
      parentNode: null,
      children: [],
      options: [],
      style: {},
      dataset: {},
      type: '',
      value: '',
      label: '',
      placeholder: '',
      title: '',
      href: '',
      download: '',
      hidden: false,
      disabled: false,
      checked: false,
      selected: false,
      open: false,
      rows: 0,
      selectionStart: 0,
      selectionEnd: 0,
      selectionDirection: 'none',
      scrollTop: 0,
      clientWidth: 640,
      clientHeight: 400,
      get id() { return attrs.get('id') || ''; },
      set id(v) { const s = String(v || ''); if (s) { attrs.set('id', s); byId.set(s, node); } },
      get firstChild() { return node.children[0] || null; },
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...cs) => cs.forEach((c) => c && classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
        toggle: (c, force) => {
          const on = force === undefined ? !classes.has(c) : Boolean(force);
          if (on) classes.add(c); else classes.delete(c);
          return on;
        },
      },
      get textContent() {
        return node.children.length ? node.children.map((c) => c.textContent ?? '').join('') : text;
      },
      set textContent(v) { node.children = []; text = String(v ?? ''); },
      get innerHTML() { return ''; },
      set innerHTML(_) { innerHtmlWrites += 1; throw new Error('innerHTML write forbidden'); },
      setAttribute(k, v) {
        attrs.set(String(k), String(v));
        if (k === 'id' && v) byId.set(String(v), node);
        if (k === 'class') node.className = v;
      },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      removeAttribute(k) { attrs.delete(String(k)); },
      contains(target) {
        if (!target) return false;
        if (target === node) return true;
        return node.children.some((c) => typeof c?.contains === 'function' && c.contains(target));
      },
      focus() { if (doc) doc.activeElement = node; },
      setSelectionRange(s, e, d = 'none') { node.selectionStart = s; node.selectionEnd = e; node.selectionDirection = d; },
      append(...nodes) {
        for (const n of nodes) {
          if (!n) continue;
          if (typeof n === 'object') {
            if (n.parentNode && typeof n.remove === 'function') n.remove();
            n.parentNode = node;
          }
          node.children.push(n);
          if (node.tagName === 'SELECT' && n?.tagName === 'OPTION' && (!node.value || n.selected)) node.options.push(n);
        }
      },
      appendChild(n) { node.append(n); return n; },
      removeChild(n) {
        const idx = node.children.indexOf(n);
        if (idx >= 0) { node.children.splice(idx, 1); if (n && typeof n === 'object') n.parentNode = null; }
        return n;
      },
      remove() { if (node.parentNode && typeof node.parentNode.removeChild === 'function') node.parentNode.removeChild(node); },
      replaceChildren(...nodes) {
        if (doc?.activeElement && doc.activeElement !== node && node.contains(doc.activeElement)) doc.activeElement = null;
        for (const c of node.children) if (c && typeof c === 'object') c.parentNode = null;
        node.children = [];
        node.options = [];
        text = '';
        node.append(...nodes);
      },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      removeEventListener(type, fn) {
        if (listeners.has(type)) listeners.set(type, listeners.get(type).filter((f) => f !== fn));
      },
      click() {
        if (node.tagName === 'A') clickedLinks.push({ href: node.href, download: node.download });
        node.dispatch('click');
      },
      dispatch(type, extra = {}) {
        const ev = { type, target: node, currentTarget: node, preventDefault() {}, stopPropagation() {}, ...extra };
        for (const fn of [...(listeners.get(type) || [])]) fn(ev);
        return ev;
      },
      querySelector(sel) { return node.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName || n.tagName === '#TEXT') return false;
          if (sel.startsWith('#')) return n.id === sel.slice(1);
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const attr = sel.match(/^([a-zA-Z0-9_-]+)?\[([^=\]]+)(?:="([^"]*)")?\]$/);
          if (attr) {
            if (attr[1] && n.tagName !== attr[1].toUpperCase()) return false;
            const val = n.getAttribute(attr[2]);
            return attr[3] === undefined ? val !== null : val === attr[3];
          }
          return n.tagName === sel.toUpperCase();
        };
        const visit = (n) => {
          for (const c of n.children || []) {
            if (match(c)) out.push(c);
            visit(c);
          }
        };
        visit(node);
        return out;
      },
    };
    return node;
  };

  const head = makeEl('head');
  const body = makeEl('body');
  const shell = makeEl('div'); shell.id = 'app-shell';
  const homeExplore = makeEl('div'); homeExplore.id = 'home-explore-card'; homeExplore.hidden = true;
  const exploreStage = makeEl('div'); exploreStage.id = 'explore-session-stage'; exploreStage.hidden = true;
  const solveStage = makeEl('div'); solveStage.id = 'solve-session-stage'; solveStage.hidden = true;
  const activeTitle = makeEl('h1'); activeTitle.id = 'active-session-title';
  shell.append(activeTitle, homeExplore, exploreStage, solveStage);
  body.append(shell);

  const prevDoc = globalThis.document;
  doc = {
    head,
    body,
    activeElement: null,
    createElement: (tag) => { const n = makeEl(tag, null); n.ownerDocument = doc; return n; },
    createElementNS: (ns, tag) => { const n = makeEl(tag, ns); n.ownerDocument = doc; return n; },
    createTextNode: (txt) => { const n = makeEl('#text', null); n.textContent = String(txt ?? ''); n.ownerDocument = doc; return n; },
    getElementById: (id) => byId.get(id) || null,
    querySelector: (sel) => head.querySelector(sel) || shell.querySelector(sel) || null,
    addEventListener: (t, fn) => { if (!docListeners.has(t)) docListeners.set(t, []); docListeners.get(t).push(fn); },
    removeEventListener: (t, fn) => { if (docListeners.has(t)) docListeners.set(t, docListeners.get(t).filter((f) => f !== fn)); },
    dispatchEvent: (ev) => { for (const fn of docListeners.get(ev?.type) || []) fn(ev); },
  };
  for (const n of [head, body, shell, homeExplore, exploreStage, solveStage, activeTitle]) n.ownerDocument = doc;
  globalThis.document = doc;

  return {
    doc,
    solveStage,
    clickedLinks,
    makeEl: (t = 'div') => doc.createElement(t),
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() { globalThis.document = prevDoc; },
  };
}

test('Fresh Solve setup collapses secondary Options while keeping Statement, Models, and Run directly visible', () => {
  const dom = makeWp5Dom();
  try {
    const host = dom.makeEl('div');
    createSolveSetupView(host, {
      initial: {
        modelConnected: true,
        connectedModels: [
          { provider: 'openai', model: 'gpt-5', providerLabel: 'OpenAI API', label: 'gpt-5' },
          { provider: 'anthropic', model: 'claude-sonnet-4-6', providerLabel: 'Anthropic API', label: 'Claude Sonnet 4.6 (Anthropic API)' },
        ],
        solver: { provider: 'openai', model: 'gpt-5' },
        approvalGrants: {
          pre_turn_approver_supported: false,
          grants: [{ id: 'g1', kind: 'worker_session', caller: 'solver:solve', tool_id: 'sympy_eval', label: 'SymPy' }],
        },
      },
    });

    const details = host.querySelector('[data-testid="solve-setup-options"]');
    assert.ok(details, 'Options disclosure must render');
    assert.equal(details.tagName, 'DETAILS');
    assert.ok(details.classList.contains('solve-options-disclosure'));
    assert.equal(details.open, false, 'Options disclosure must be collapsed on fresh setup');
    assert.equal(details.getAttribute('open'), null);

    const summary = details.querySelector('[data-testid="solve-setup-options-summary"]');
    assert.ok(summary && summary.tagName === 'SUMMARY');
    assert.ok(summary.textContent.includes('Options'));
    const hint = details.querySelector('[data-testid="solve-setup-options-hint"]');
    assert.ok(hint && hint.textContent.includes('1 approval'));

    // Primary controls must sit OUTSIDE the Options disclosure.
    for (const primaryId of [
      'solve-statement-input',
      'solve-katex-preview',
      'solve-solver-select',
      'solve-verifier-select',
      'solve-run-btn',
    ]) {
      const node = host.querySelector(`[data-testid="${primaryId}"]`);
      assert.ok(node, `${primaryId} must be rendered`);
      assert.equal(details.contains(node), false, `${primaryId} must be outside Options disclosure`);
    }

    // Secondary sections must sit INSIDE the Options disclosure.
    for (const secondaryId of [
      'solve-conventions-input',
      'solve-symbols-table',
      'solve-dimensions-table',
      'solve-done-checklist',
      'solve-approval-host',
    ]) {
      const node = details.querySelector(`[data-testid="${secondaryId}"]`);
      assert.ok(node, `${secondaryId} must be inside Options disclosure`);
    }
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('Options disclosure auto-expands on validation error, revision edit, and pending approval, and preserves manual open state across prefill', async () => {
  const dom = makeWp5Dom();
  try {
    const host = dom.makeEl('div');
    const view = createSolveSetupView(host, {
      initial: { modelConnected: false },
      onSubmitSetup: async (payload) => ({
        setup: { ...payload, revision: 1 },
        view: { setup: { ...payload, revision: 1 }, steps: [], model_connected: false },
      }),
    });

    // 1. Collapsed initially.
    let details = host.querySelector('[data-testid="solve-setup-options"]');
    assert.equal(details.open, false);

    // 2. Manual open preserved across prefill re-render + focus inside Options preserved.
    details.open = true;
    details.dispatch('toggle');
    const convIn = host.querySelector('[data-testid="solve-conventions-input"]');
    convIn.focus();
    convIn.value = 'hbar = 1';
    convIn.setSelectionRange(2, 5, 'forward');
    convIn.dispatch('input');
    view.applyPrefill({
      prefill: { task_kind: 'calculate', symbols: [{ name: 'x', assumptions: ['real'] }, { name: 'm', assumptions: ['positive'] }] },
    });
    details = host.querySelector('[data-testid="solve-setup-options"]');
    assert.equal(details.open, true, 'manual open state must survive prefill re-render');
    assert.ok(details.querySelector('[data-testid="solve-setup-options-hint"]').textContent.includes('2 symbols'));
    assert.equal(dom.doc.activeElement, host.querySelector('[data-testid="solve-conventions-input"]'));
    assert.equal(dom.doc.activeElement.selectionStart, 2);
    assert.equal(dom.doc.activeElement.selectionEnd, 5);

    // 3. Manual close then validation error -> auto-expands.
    details.open = false;
    details.dispatch('toggle');
    await view.submitSetup(); // empty statement -> validation error
    assert.ok(host.querySelector('[data-testid="solve-error-banner"]'));
    assert.equal(host.querySelector('[data-testid="solve-setup-options"]').open, true, 'validation error must auto-expand Options');

    // 4. Fill statement, submit (collapses), click Edit setup -> revision phase auto-expands Options.
    const stmt = host.querySelector('[data-testid="solve-statement-input"]');
    stmt.value = 'Compute $x^2$';
    stmt.dispatch('input');
    await view.submitSetup();
    assert.ok(host.querySelector('[data-testid="solve-collapsed-bar"]'));
    host.querySelector('[data-action="edit-setup"]').dispatch('click');
    assert.equal(host.querySelector('[data-testid="solve-setup-options"]').open, true, 'revising phase must auto-expand Options');

    // 5. Fresh setup receiving pending approval auto-expands Options with attention hint.
    const host2 = dom.makeEl('div');
    const view2 = createSolveSetupView(host2, { initial: { modelConnected: true } });
    assert.equal(host2.querySelector('[data-testid="solve-setup-options"]').open, false);
    view2.applyView({
      approval_grants: {
        pre_turn_approver_supported: true,
        pending_approvals: [{ call_id: 'call-1', caller: 'solver:solve', tool_id: 'sympy_eval', digest: 'd1' }],
        grants: [{ id: 'g-pend', kind: 'worker_session', call_id: 'call-1', status: 'pending', label: 'SymPy' }],
      },
    });
    const det2 = host2.querySelector('[data-testid="solve-setup-options"]');
    assert.equal(det2.open, true, 'pending approval must auto-expand Options');
    const hint2 = det2.querySelector('[data-testid="solve-setup-options-hint"]');
    assert.ok(hint2.classList.contains('solve-options-hint--attention'));
    assert.ok(hint2.textContent.includes('approval needed'));
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('Write-up bar is absent on empty Solve setup, mounts in Result Sheet / Export area once steps or done exist, downloads cleanly, and cleans up on switch', async () => {
  const dom = makeWp5Dom();
  try {
    const fetchCalls = [];
    const revokedUrls = [];
    const createdUrls = [];
    const mockUrlApi = {
      createObjectURL(blob) { const u = `blob:wp5-${createdUrls.length + 1}`; createdUrls.push({ u, blob }); return u; },
      revokeObjectURL(u) { revokedUrls.push(u); },
    };
    const mockFetch = async (url, init) => {
      fetchCalls.push({ url, init });
      return {
        ok: true,
        status: 200,
        headers: {
          get: (k) => (k.toLowerCase() === 'content-disposition' ? 'attachment; filename="s-wp5-writeup.md"' : 'text/markdown'),
        },
        blob: async () => new Blob(['# Write-up'], { type: 'text/markdown' }),
      };
    };

    const stages = createModeStagesController({
      isModelConnected: () => false,
      solveOpts: { debounceMs: 0 },
      fetch: mockFetch,
      getToken: () => 'tok-wp5',
      urlApi: mockUrlApi,
      scheduleRevoke: () => {}, // keep URL tracked until destroy() to test cleanup
      fetchJson: async (method, url, body) => {
        if (url === '/api/sessions/s-wp5/solve/view') {
          return { setup: null, steps: [], handles: [], checks: [], receipts: [], done: null, model_connected: false };
        }
        if (url === '/api/sessions/s-wp5/solve/setup') {
          return {
            setup: { ...body, revision: 1 },
            view: {
              setup: { ...body, revision: 1 },
              steps: [{ entry_id: 'e-1', entry_type: 'assumption', summary: 'Setup conventions', badge: { own: 'given', effective: 'given', label: 'Given' } }],
              done: null,
              model_connected: false,
            },
          };
        }
        if (url === '/api/sessions/s-wp5/solve/prefill') return { prefill: { task_kind: 'calculate' } };
        throw new Error(`Unexpected: ${method} ${url}`);
      },
    });

    // 1. Fresh empty Solve setup -> NO write-up bar cluttering the stage!
    await stages.syncFromRail('s-wp5', [{ id: 's-wp5', mode: 'solve' }]);
    assert.equal(dom.solveStage.querySelector('[data-testid="writeup-btn-bar"]'), null, 'write-up bar must be hidden on empty setup');
    assert.equal(dom.solveStage.querySelector('[data-testid="solve-result-export"]'), null);

    // 2. Submit setup producing steps -> write-up bar mounts cleanly in export area.
    const stmt = dom.solveStage.querySelector('[data-testid="solve-statement-input"]');
    stmt.value = 'Compute $x^2$';
    stmt.dispatch('input');
    await stages.getSolveView().submitSetup();
    const exportAreaSteps = dom.solveStage.querySelector('[data-testid="solve-result-export"]');
    assert.ok(exportAreaSteps, 'export area must appear once steps exist');
    const barSteps = exportAreaSteps.querySelector('[data-testid="writeup-btn-bar"]');
    assert.ok(barSteps, 'write-up bar must mount inside export area');

    // 3. Pick Markdown format + uncheck inline marks, then update workspace with `done` Result Sheet:
    // write-up bar moves inside Result Sheet and preserves selected options!
    const fmtSel = barSteps.querySelector('[data-testid="writeup-format"]');
    const inlineBox = barSteps.querySelector('[data-testid="writeup-inline-marks"]');
    fmtSel.value = 'md';
    inlineBox.checked = false;

    stages.getSolveWorkspace().update({
      setup: { statement: 'Compute $x^2$', revision: 1 },
      steps: [{ entry_id: 'e-1', entry_type: 'final_answer', summary: 'Result', badge: { own: 'model_agreed', effective: 'model_agreed', label: 'Model agreed' } }],
      run_state: {
        state: 'done_open_items',
        open_items: [{ kind: 'unmet_criterion', id: 'final_different_model_review' }],
      },
      done: {
        status: 'finished_open_items',
        final_entry_id: 'e-1',
        criteria: [{
          id: 'final_different_model_review',
          kind: 'final_tier_at_least',
          params: { tier: 'model_agreed', require_different_model: true },
          met: false,
        }],
        summary_markdown: 'Finished draft.',
      },
    });

    const resultSheet = dom.solveStage.querySelector('[data-testid="solve-result-sheet"]');
    assert.ok(resultSheet);
    const sheetExport = resultSheet.querySelector('[data-testid="solve-result-export"]');
    assert.ok(sheetExport, 'export area must sit inside Solve Result Sheet once done exists');
    const sheetBar = sheetExport.querySelector('[data-testid="writeup-btn-bar"]');
    assert.ok(sheetBar);
    assert.equal(sheetBar.querySelector('[data-testid="writeup-format"]').value, 'md', 'format selection preserved across update');
    assert.equal(sheetBar.querySelector('[data-testid="writeup-inline-marks"]').checked, false, 'inline-marks choice preserved');

    // Plain wording check: raw internal identifiers must not leak into Result Sheet or Run bar text.
    const stageText = dom.solveStage.textContent;
    for (const rawId of ['final_different_model_review', 'max_turns', 'solve.done', 'proof.entry']) {
      assert.equal(stageText.includes(rawId), false, `raw internal identifier "${rawId}" must not appear in user-facing Solve UI`);
    }
    assert.ok(resultSheet.textContent.includes('Final answer: Different model review'));

    // Download works end-to-end with X-ReSearch-Token header.
    const dlBtn = sheetBar.querySelector('[data-action="download-writeup"]');
    dlBtn.dispatch('click');
    await new Promise((r) => setTimeout(r, 10));
    assert.equal(fetchCalls.length, 1);
    assert.equal(fetchCalls[0].url, '/api/sessions/s-wp5/writeup?format=md&inline_marks=0');
    assert.equal(fetchCalls[0].init.headers['X-ReSearch-Token'], 'tok-wp5');
    assert.equal(dom.clickedLinks.length, 1);
    assert.equal(dom.clickedLinks[0].download, 's-wp5-writeup.md');

    // 4. Switching away to Research cleans up workspace + write-up control and revokes tracked Blob URLs.
    await stages.syncFromRail('s-res-1', [{ id: 's-res-1', mode: 'research' }]);
    assert.deepEqual(revokedUrls, ['blob:wp5-1'], 'switching away must destroy write-up control and revoke Blob URLs');
    assert.equal(dom.solveStage.querySelector('[data-testid="writeup-btn-bar"]'), null);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('solve.css defines themed styles for WP5-B progressive disclosure and Result Sheet export area', () => {
  const css = fs.readFileSync(path.join(assetsDir, 'solve.css'), 'utf8');
  for (const sel of [
    '.solve-options-disclosure',
    '.solve-options-summary',
    '.solve-options-hint',
    '.solve-options-hint--attention',
    '.solve-options-body',
    '.solve-result-export',
  ]) {
    assert.ok(css.includes(sel), `solve.css must style ${sel}`);
  }
  const wsDom = makeWp5Dom();
  try {
    const host = wsDom.makeEl('div');
    const ws = createSolveWorkspace(host, { steps: [], done: null }, { sessionId: 's-empty' });
    assert.equal(host.querySelector('[data-testid="writeup-btn-bar"]'), null);
    ws.destroy();
  } finally {
    wsDom.restore();
  }
});
