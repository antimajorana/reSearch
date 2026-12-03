// v0.3.1 audit regressions: F12 (a never-run Solve session offers no dead Continue) and
// F7 (the result sheet never calls a newer final answer "earlier").
import assert from 'node:assert/strict';
import test from 'node:test';

import { mapRunStateToBarProps } from '../assets/solve_steps.js';
import { formatRunStateLabel, normalizeRunState } from '../assets/run_bar.js';
import { renderSolveResultSheet } from '../assets/solve_result_sheet.js';

function makeDoc() {
  const makeEl = (tag) => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    return {
      tagName: String(tag).toUpperCase(),
      children: [],
      hidden: false,
      type: '',
      title: '',
      get className() { return [...classes].join(' '); },
      set className(v) { classes.clear(); String(v || '').split(/\s+/).filter(Boolean).forEach((c) => classes.add(c)); },
      classList: { add: (...cs) => cs.forEach((c) => classes.add(c)), contains: (c) => classes.has(c) },
      get textContent() { return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text; },
      set textContent(v) { this.children = []; text = String(v ?? ''); },
      setAttribute(k, v) { attrs.set(String(k), String(v)); },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      append(...nodes) { this.children.push(...nodes); },
      addEventListener() {},
      querySelector(sel) {
        const m = sel.match(/^\[([^=\]]+)="([^"]*)"\]$/);
        const visit = (n) => {
          for (const c of n.children || []) {
            if (c.getAttribute && m && c.getAttribute(m[1]) === m[2]) return c;
            const hit = visit(c);
            if (hit) return hit;
          }
          return null;
        };
        return visit(this);
      },
    };
  };
  return {
    createElement: (tag) => makeEl(tag),
    createTextNode: (t) => ({ nodeType: 3, textContent: String(t ?? '') }),
  };
}

test('F12: a Solve session without setup shows Not started and no Continue', () => {
  const fresh = mapRunStateToBarProps({ state: 'ready', model_calls_used: 0, model_calls_max: 24 }, { setup: null });
  assert.equal(fresh.state, 'idle');
  assert.equal(normalizeRunState(fresh.state).canContinue, false);
  assert.doesNotMatch(formatRunStateLabel(fresh), /Paused/);
  assert.equal(formatRunStateLabel(fresh), 'Not started');

  // Setup saved but not yet run: Continue starts the run, so it stays offered.
  const saved = mapRunStateToBarProps({ state: 'ready' }, { setup: { statement: 'x', revision: 1 } });
  assert.equal(saved.state, 'paused');
  assert.equal(normalizeRunState(saved.state).canContinue, true);
});

function f7View(resultSheet) {
  const step = (id, seq) => ({
    entry_id: id, seq, entry_type: 'final_answer', summary: `Final ${id}`,
    depends_on: ['e-2'], derived_depends_on: [], claims: [], superseded_by: null,
  });
  return {
    done: { final_entry_id: 'e-3', status: 'finished_open_items', criteria: [], rests_on: {} },
    result_sheet: resultSheet,
    steps: [
      { entry_id: 'e-2', seq: 40, entry_type: 'derivation', summary: 'Step', depends_on: [], claims: [], superseded_by: null },
      step('e-3', 108),
      step('e-4', 176),
    ],
  };
}

test('F7: a final recorded after the done final is never listed as an earlier final answer', () => {
  const doc = makeDoc();
  const sheet = renderSolveResultSheet(doc, f7View(null), new Map(), { katex: null });
  const note = sheet.querySelector('[data-testid="solve-outside-final-note"]')?.textContent || '';
  assert.doesNotMatch(note, /earlier final answer/, note);
  assert.match(note, /newer final answer not yet finished: e-4/, note);

  // With the live sheet evaluating the newest final (e-4), e-3 is the earlier one.
  const live = renderSolveResultSheet(doc, f7View({ done: true, final_entry_id: 'e-4', status: 'finished_open_items' }), new Map(), { katex: null });
  const liveNote = live.querySelector('[data-testid="solve-outside-final-note"]')?.textContent || '';
  assert.match(liveNote, /earlier final answer outside closure: e-3/, liveNote);
  assert.doesNotMatch(liveNote, /e-4/, liveNote);
});
