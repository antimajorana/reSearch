// Regression tests for R1-F1 (DAG refresh when polled Solve checks/badges change)
// and GATE-3 (run-bar unmet_criterion labels formatted from evidence, never raw ids).
import assert from 'node:assert/strict';
import test from 'node:test';

import { createModeStagesController } from '../assets/mode_stages.js';
import { createSolveWorkspace } from '../assets/solve_steps.js';

function makeDom() {
  const byId = new Map();
  const makeEl = (tag = 'div') => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const el = {
      tagName: String(tag).toUpperCase(),
      id: '',
      ownerDocument: null,
      parentNode: null,
      dataset: {},
      style: {},
      children: [],
      options: [],
      type: '',
      value: '',
      placeholder: '',
      title: '',
      hidden: false,
      disabled: false,
      checked: false,
      selected: false,
      rows: 0,
      tabIndex: 0,
      get firstChild() { return this.children[0] || null; },
      get firstElementChild() { return this.children[0] || null; },
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        toggle: (c, force) => {
          const on = force === undefined ? !classes.has(c) : Boolean(force);
          if (on) classes.add(c); else classes.delete(c);
          return on;
        },
        contains: (c) => classes.has(c),
      },
      get textContent() {
        return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text;
      },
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
          if (n && typeof n === 'object') {
            if (n.parentNode && typeof n.remove === 'function') n.remove();
            n.parentNode = this;
          }
          this.children.push(typeof n === 'string' ? { tagName: '#TEXT', textContent: n, children: [] } : n);
        }
      },
      appendChild(n) { this.append(n); return n; },
      replaceChildren(...nodes) { this.children = []; this.append(...nodes); },
      remove() {
        if (!this.parentNode) return;
        const idx = this.parentNode.children.indexOf(this);
        if (idx >= 0) this.parentNode.children.splice(idx, 1);
        this.parentNode = null;
      },
      addEventListener(t, fn) {
        if (!listeners.has(t)) listeners.set(t, []);
        listeners.get(t).push(fn);
      },
      removeEventListener(t, fn) {
        if (!listeners.has(t)) return;
        listeners.set(t, listeners.get(t).filter((f) => f !== fn));
      },
      dispatchEvent(ev) {
        for (const fn of listeners.get(ev?.type) || []) fn(ev);
      },
      focus() { doc.activeElement = this; },
      blur() { if (doc.activeElement === this) doc.activeElement = null; },
      contains(node) {
        let cur = node;
        while (cur) { if (cur === this) return true; cur = cur.parentNode; }
        return false;
      },
      querySelectorAll(sel) {
        const out = [];
        const walk = (n) => {
          for (const c of n.children || []) {
            if (c && c.tagName && c.tagName !== '#TEXT') {
              const idMatch = sel.startsWith('#') && c.id === sel.slice(1);
              const clsMatch = sel.startsWith('.') && c.classList?.contains(sel.slice(1));
              const attrMatch = sel.match(/^\[([^=\]]+)="([^"]+)"\]$/);
              if (idMatch || clsMatch || (attrMatch && c.getAttribute(attrMatch[1]) === attrMatch[2])) out.push(c);
              walk(c);
            }
          }
        };
        walk(this);
        return out;
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
    };
    return el;
  };
  const head = makeEl('head');
  const shell = makeEl('div'); shell.setAttribute('id', 'app-shell');
  const homeExplore = makeEl('div'); homeExplore.setAttribute('id', 'home-explore-card');
  const exploreStage = makeEl('div'); exploreStage.setAttribute('id', 'explore-session-stage');
  const solveStage = makeEl('div'); solveStage.setAttribute('id', 'solve-session-stage');
  const activeTitle = makeEl('h1'); activeTitle.setAttribute('id', 'active-session-title');
  const doc = {
    head,
    activeElement: null,
    createElement: (tag) => { const n = makeEl(tag); n.ownerDocument = doc; return n; },
    createElementNS: (_ns, tag) => { const n = makeEl(tag); n.ownerDocument = doc; return n; },
    createTextNode: (txt) => ({ tagName: '#TEXT', textContent: String(txt ?? ''), children: [] }),
    getElementById: (id) => byId.get(id) || null,
    querySelector: (sel) => head.querySelector(sel) || shell.querySelector(sel) || null,
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => {},
  };
  for (const n of [head, shell, homeExplore, exploreStage, solveStage, activeTitle]) n.ownerDocument = doc;
  const prevDoc = globalThis.document;
  globalThis.document = doc;
  return { doc, solveStage, restore: () => { globalThis.document = prevDoc; } };
}

test('R1-F1: mode_stages calls refreshDag when polled Solve checks/badges change, and skips unchanged polls', async () => {
  const dom = makeDom();
  const refreshed = [];
  let pollCount = 0;
  const baseView = (badgeLabel, checksLen, running = true) => ({
    setup: { revision: 1, statement: 'Compute x', task_kind: 'calculate', done: [], roles: {} },
    run_state: { state: running ? 'running' : 'paused', running, open_items: [] },
    steps: [{ entry_id: 'e-1', entry_type: 'symbolic_computation', summary: 'S1', badge: { label: badgeLabel, own: badgeLabel.toLowerCase(), effective: badgeLabel.toLowerCase() } }],
    checks: Array.from({ length: checksLen }, (_, i) => ({ check_id: `chk-${i}`, outcome: 'pass' })),
    handles: [], receipts: [], graph: { nodes: [], edges: [] }, artifacts: [],
  });

  const controller = createModeStagesController({
    pollIntervalMs: 15,
    refreshDag: (sid) => refreshed.push(sid),
    fetchJson: async (_method, url) => {
      if (String(url).includes('/connections')) return { providers: [] };
      if (String(url).includes('/solve/view')) {
        pollCount += 1;
        if (pollCount === 1) return baseView('Unchecked', 0, true); // initial mount
        if (pollCount === 2) return baseView('Unchecked', 0, true); // unchanged poll -> no refreshDag
        return baseView('Verified', 1, false); // check landed -> must refreshDag
      }
      return {};
    },
  });

  try {
    await controller.syncFromRail('s-dag-poll', [{ id: 's-dag-poll', mode: 'solve', title: 'Solve poll' }]);
    await new Promise((r) => setTimeout(r, 120));
    assert.ok(pollCount >= 3, `expected >= 3 view fetches, got ${pollCount}`);
    assert.deepEqual(refreshed, ['s-dag-poll'], 'refreshDag must fire once on the changed poll only');
  } finally {
    await controller.syncFromRail(null, []);
    dom.restore();
  }
});

test('GATE-3: Solve run bar describes unmet_criterion from item.evidence without leaking raw snake_case ids', () => {
  const dom = makeDom();
  try {
    const mount = dom.doc.createElement('div');
    const ws = createSolveWorkspace(mount, { document: dom.doc });
    ws.update({
      setup: { revision: 1, statement: 'Prove X', task_kind: 'prove', done: [] },
      run_state: {
        state: 'finished_open_items',
        running: false,
        open_items: [{
          kind: 'unmet_criterion',
          id: 'final_different_model_review',
          evidence: {
            kind: 'final_tier_at_least',
            required: 'model_agreed_same_model',
            require_different_model: false,
            actual: 'unchecked',
          },
        }],
      },
      steps: [], handles: [], receipts: [], checks: [], graph: { nodes: [], edges: [] },
    });
    const text = mount.textContent;
    assert.doesNotMatch(text, /final_different_model_review/i);
    assert.match(text, /Model agreed \(same model\)/i);
  } finally {
    dom.restore();
  }
});
