// Regression tests for #30: task-kind-aware JS budgets/review defaults and run-bar call breakdown.
import assert from 'node:assert/strict';
import test from 'node:test';

import {
  SOLVE_BUDGETS_BY_KIND,
  createInitialSolveState,
  applyPrefillToState,
  buildSetupSubmission,
  defaultBudgetsForKind,
  defaultReviewForKind,
  markFieldOwned,
  switchTaskKind,
} from '../assets/solve_state.js';
import { formatModelCallsBreakdown, formatRunSummary, renderRunBar } from '../assets/run_bar.js';
import { createSolveWorkspace } from '../assets/solve_steps.js';

function makeFakeDom() {
  const makeEl = (tag = 'div', ns = null) => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const el = {
      tagName: String(tag).toUpperCase(),
      namespaceURI: ns,
      children: [],
      hidden: false,
      disabled: false,
      type: '',
      checked: false,
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...xs) => xs.forEach((x) => classes.add(x)),
        contains: (x) => classes.has(x),
      },
      setAttribute(k, v) { attrs.set(String(k), String(v)); if (k === 'class') el.className = v; },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      append(...nodes) { this.children.push(...nodes.filter((n) => n != null)); },
      appendChild(n) { if (n != null) this.children.push(n); return n; },
      replaceChildren(...nodes) { this.children = []; text = ''; this.append(...nodes); },
      addEventListener(ev, fn) { if (!listeners.has(ev)) listeners.set(ev, []); listeners.get(ev).push(fn); },
      set textContent(v) { this.children = []; text = String(v ?? ''); },
      get textContent() { return text + this.children.map((c) => c.textContent ?? '').join(''); },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const am = sel.match(/^([a-zA-Z0-9_-]+)?\[([^=\]]+)(?:="([^"]*)")?\]$/);
          if (am) {
            if (am[1] && n.tagName !== am[1].toUpperCase()) return false;
            const v = n.getAttribute(am[2]);
            return am[3] === undefined ? v !== null : v === am[3];
          }
          return n.tagName === sel.toUpperCase();
        };
        const visit = (cur) => {
          for (const c of cur.children || []) {
            if (match(c)) out.push(c);
            visit(c);
          }
        };
        visit(this);
        return out;
      },
    };
    return el;
  };
  const prevDoc = globalThis.document;
  globalThis.document = {
    createElement: (tag) => makeEl(tag, null),
    createElementNS: (ns, tag) => makeEl(tag, ns),
    createTextNode: (t) => ({ nodeType: 3, textContent: String(t ?? ''), data: String(t ?? '') }),
  };
  return {
    makeEl,
    restore() { globalThis.document = prevDoc; },
  };
}

test('#30: JS Solve state defaults to Calculate 24/10/16/2/2 + final_only and switches cleanly for Prove/CheckDerivation', () => {
  assert.deepEqual(SOLVE_BUDGETS_BY_KIND.calculate, {
    max_model_calls: 24, max_wall_minutes: 10, max_model_calls_per_leg: 16, max_review_loops: 2, max_gate_bounces: 2,
  });
  assert.deepEqual(SOLVE_BUDGETS_BY_KIND.prove, {
    max_model_calls: 60, max_wall_minutes: 30, max_model_calls_per_leg: 48, max_review_loops: 6, max_gate_bounces: 3,
  });
  assert.equal(defaultReviewForKind('calculate'), 'final_only');
  assert.equal(defaultReviewForKind('prove'), 'prose_only');
  assert.equal(defaultReviewForKind('check_derivation'), 'prose_only');

  const st = createInitialSolveState();
  assert.equal(st.taskKind, 'calculate');
  assert.equal(st.budgets.max_model_calls, 24);
  assert.equal(st.budgets.max_model_calls_per_leg, 16);
  assert.equal(st.review, 'final_only');
  assert.equal(st.runState.model_calls_max, 24);

  switchTaskKind(st, 'prove');
  assert.equal(st.budgets.max_model_calls, 60);
  assert.equal(st.review, 'prose_only');
  assert.equal(st.runState.model_calls_max, 60);

  switchTaskKind(st, 'calculate');
  assert.equal(st.budgets.max_model_calls, 24);
  assert.equal(st.review, 'final_only');

  // Respects userOwned budgets/review across kind switch and prefill.
  st.budgets = { ...defaultBudgetsForKind('calculate'), max_model_calls: 12 };
  markFieldOwned(st, 'budgets');
  st.review = 'all';
  markFieldOwned(st, 'review');
  switchTaskKind(st, 'prove');
  assert.equal(st.budgets.max_model_calls, 12);
  assert.equal(st.review, 'all');
  const next = applyPrefillToState(st, { prefill: { task_kind: 'calculate', budgets: { max_model_calls: 24 }, review: 'final_only' } });
  assert.equal(next.budgets.max_model_calls, 12);
  assert.equal(next.review, 'all');
  const sub = buildSetupSubmission(next);
  assert.equal(sub.budgets.max_model_calls, 12);
  assert.equal(sub.review, 'all');
});

test('#30: run_bar and solve_steps surface solver/verifier/delegated model_calls_breakdown', () => {
  const dom = makeFakeDom();
  try {
    assert.equal(formatModelCallsBreakdown({ solver: 3, verifier: 1, delegated: 0 }), '(solver 3 · verifier 1)');
    assert.equal(formatModelCallsBreakdown({ solver: 3, verifier: 1, delegated: 2 }), '(solver 3 · verifier 1 · delegated 2)');
    assert.equal(formatModelCallsBreakdown({ solver: 0, verifier: 0, delegated: 0 }), '');
    assert.equal(
      formatRunSummary({ state: 'running', modelCallsUsed: 4, modelCallsMax: 24, modelCallsBreakdown: { solver: 3, verifier: 1, delegated: 0 } }),
      'Running · 4 of at most 24 model calls · (solver 3 · verifier 1)',
    );

    const bar = renderRunBar({
      state: 'running',
      modelCallsUsed: 4,
      modelCallsMax: 24,
      modelCallsBreakdown: { solver: 3, verifier: 1, delegated: 0 },
    });
    assert.equal(bar.querySelector('[data-run-field="budget"]')?.textContent, '4 of at most 24 model calls');
    assert.equal(bar.querySelector('[data-run-field="breakdown"]')?.textContent, '(solver 3 · verifier 1)');

    const wsHost = dom.makeEl('div');
    const ws = createSolveWorkspace(wsHost, {
      steps: [],
      run_state: {
        state: 'done',
        running: false,
        model_calls_used: 5,
        model_calls_max: 24,
        model_calls_breakdown: { solver: 4, verifier: 1, delegated: 0 },
      },
    }, { katex: null });
    assert.equal(wsHost.querySelector('[data-run-field="breakdown"]')?.textContent, '(solver 4 · verifier 1)');
    ws.destroy();
  } finally {
    dom.restore();
  }
});

test('N2 & N4: solve_steps renders Antigravity confinement_note and interrupted run_state.detail', () => {
  const dom = makeFakeDom();
  try {
    const wsHost = dom.makeEl('div');
    const note = 'Antigravity advertises 3 built-in CLI tools in init; re:Search denies them via session settings and aborts the turn fail-closed if any execute.';
    const ws = createSolveWorkspace(wsHost, {
      steps: [],
      confinement_note: note,
      run_state: {
        state: 'interrupted',
        reason: 'interrupted',
        detail: 'Failed to authenticate: OAuth session expired',
        running: false,
        model_calls_used: 1,
        model_calls_max: 24,
      },
    }, { katex: null });

    assert.equal(wsHost.querySelector('[data-testid="solve-confinement-note"]')?.textContent, note);
    assert.equal(wsHost.querySelector('.ui-run-bar-detail')?.textContent, 'Failed to authenticate: OAuth session expired');

    // Clearing confinement_note removes the note element.
    ws.update({
      steps: [],
      run_state: { state: 'done', running: false, model_calls_used: 4, model_calls_max: 24 },
    });
    assert.equal(wsHost.querySelector('[data-testid="solve-confinement-note"]'), null);
    assert.equal(wsHost.querySelector('.ui-run-bar-detail'), null);
    ws.destroy();
  } finally {
    dom.restore();
  }
});
