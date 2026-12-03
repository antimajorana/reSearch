// Tests for solve_result_sheet.js, abandoned steps outside final-answer closure,
// parameter-based criterion descriptions, live result_sheet status_line, and model-authored sections.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  DONE_LABEL,
  DONE_OPEN_ITEMS_LABEL,
  NOT_DONE_LABEL,
  computeFinalClosureIds,
  createSolveWorkspace,
  describeCriterion,
  renderSolveResultSheet,
  resolveDoneHeading,
} from '../assets/solve_steps.js';
import { renderSolveResultSheet as renderResultSheetDirect } from '../assets/solve_result_sheet.js';
import { createSolveBadgeGroup } from '../assets/solve_badges.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(here, '..');
const repoRoot = path.resolve(crateRoot, '..', '..');
const assetsDir = path.join(crateRoot, 'assets');
const fixturePath = path.join(repoRoot, 'tests', 'fixtures', 'solve_view_fixture.json');

function loadFixture() {
  return JSON.parse(fs.readFileSync(fixturePath, 'utf8'));
}

function makeFakeDom() {
  let innerHtmlWrites = 0;
  const makeEl = (tag = 'div', ns = null) => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const el = {
      tagName: String(tag).toUpperCase(),
      namespaceURI: ns,
      children: [],
      parentNode: null,
      style: {},
      type: '',
      name: '',
      value: '',
      placeholder: '',
      title: '',
      hidden: false,
      disabled: false,
      checked: false,
      get firstChild() { return this.children[0] || null; },
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
      },
      get textContent() {
        return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text;
      },
      set textContent(v) { this.children = []; text = String(v ?? ''); },
      get innerHTML() { return ''; },
      set innerHTML(_) { innerHtmlWrites += 1; throw new Error('innerHTML write forbidden'); },
      set outerHTML(_) { innerHtmlWrites += 1; throw new Error('outerHTML write forbidden'); },
      insertAdjacentHTML() { innerHtmlWrites += 1; throw new Error('insertAdjacentHTML forbidden'); },
      setAttribute(k, v) {
        attrs.set(String(k), String(v));
        if (k === 'id') this.id = String(v);
        if (k === 'class') this.className = v;
      },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      removeAttribute(k) { attrs.delete(String(k)); },
      getAttributes: () => attrs,
      append(...nodes) {
        for (const n of nodes) {
          if (n && typeof n === 'object') n.parentNode = this;
          this.children.push(n);
        }
      },
      appendChild(n) { this.append(n); return n; },
      removeChild(n) {
        const i = this.children.indexOf(n);
        if (i >= 0) { this.children.splice(i, 1); n.parentNode = null; }
        return n;
      },
      replaceChildren(...nodes) {
        for (const c of this.children) if (c && typeof c === 'object') c.parentNode = null;
        this.children = [];
        text = '';
        this.append(...nodes);
      },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      dispatch(type, event = {}) {
        const ev = { target: this, preventDefault() {}, stopPropagation() {}, ...event };
        for (const fn of [...(listeners.get(type) || [])]) fn(ev);
        return ev;
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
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
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() { globalThis.document = prevDoc; },
  };
}

test('assets.rs delegates to mode_driver_solve.rs for /assets/solve_result_sheet.js and solve_result_sheet.js has zero innerHTML', () => {
  const assetsRs = fs.readFileSync(path.join(crateRoot, 'src', 'assets.rs'), 'utf8');
  const solveDriverRs = fs.readFileSync(path.join(crateRoot, 'src', 'mode_driver_solve.rs'), 'utf8');
  assert.ok(assetsRs.includes('lookup_mode_asset'));
  assert.ok(solveDriverRs.includes('"/assets/solve_result_sheet.js"'));
  const raw = fs.readFileSync(path.join(assetsDir, 'solve_result_sheet.js'), 'utf8');
  const codeOnly = raw.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  assert.ok(!/\b(innerHTML|outerHTML|insertAdjacentHTML)\b/.test(codeOnly));
  assert.equal(renderSolveResultSheet, renderResultSheetDirect);
  assert.equal(DONE_LABEL, 'Done');
  assert.equal(DONE_OPEN_ITEMS_LABEL, 'Done with open items');
  assert.equal(NOT_DONE_LABEL, 'Not done');
  assert.equal(resolveDoneHeading(null), NOT_DONE_LABEL);
});

test('GATE-1 & GATE-2: outside-closure steps collapse, Own checks restrict to closure, and outside note flags assumptions/priors', () => {
  const dom = makeFakeDom();
  try {
    const view = loadFixture();
    // Add an outside-closure AssumedByModel step and an earlier final_answer step outside closure.
    view.steps.push(
      {
        entry_id: 'e-11',
        entry_type: 'assumption',
        origin: 'solver',
        summary: 'Abandoned assumption outside closure',
        details: 'Never connected to final answer.',
        depends_on: [],
        derived_depends_on: [],
        claims: [],
        superseded_by: null,
        badge: { entry_id: 'e-11', own: 'assumed_by_model', effective: 'assumed_by_model', label: 'Assumed by model', flags: [], stale: false },
      },
      {
        entry_id: 'e-12',
        entry_type: 'final_answer',
        origin: 'solver',
        summary: 'Earlier final answer outside closure',
        details: '',
        depends_on: ['e-1'],
        derived_depends_on: [],
        claims: [],
        superseded_by: null,
        badge: { entry_id: 'e-12', own: 'unchecked', effective: 'unchecked', label: 'Unchecked', flags: [], stale: false },
      },
    );
    view.done_history = [{ final_entry_id: 'e-12', status: 'finished_open_items' }, { final_entry_id: 'e-10', status: 'finished_open_items' }];

    // Closure of e-10 in fixture: e-1, e-2, e-3, e-4, e-6, e-10 (6 steps).
    // Active outside closure: e-5, e-7, e-8, e-9, e-11, e-12 (6 steps).
    const closure = computeFinalClosureIds(view.steps, 'e-10');
    assert.deepEqual([...closure].sort(), ['e-1', 'e-10', 'e-2', 'e-3', 'e-4', 'e-6']);

    const host = dom.makeEl('div');
    const ws = createSolveWorkspace(host, view, { katex: null });

    const outsideGroup = host.querySelector('[data-testid="solve-outside-final-group"]');
    assert.ok(outsideGroup, 'outside-closure steps must render in collapsed details group');
    assert.equal(
      outsideGroup.querySelector('.solve-outside-final-summary')?.textContent,
      'Not used by the final answer (6 steps)',
    );
    const outsideCards = outsideGroup.querySelectorAll('[data-outside-final="true"]');
    assert.equal(outsideCards.length, 6);
    assert.ok(outsideCards[0].textContent.includes('not used by the final answer'));

    // Main steps list should have only the 6 closure cards directly (plus the details group).
    const stepsList = host.querySelector('[data-testid="solve-steps-list"]');
    const directCards = stepsList.children.filter((n) => n.getAttribute?.('data-testid') === 'solve-step-card');
    assert.equal(directCards.length, 6);

    // Own checks count in result sheet must reflect ONLY closure steps (1 Given, 1 Found, 1 Assumed by model, 3 Verified).
    // e-5 (Numerically checked), e-7 (Model agreed (same model)), e-8 (Checked by you), e-9 (Failed) are excluded!
    const countsText = host.querySelector('.solve-result-counts')?.textContent || '';
    assert.ok(!countsText.includes('Numerically checked'), `outside step leaked into Own checks: ${countsText}`);
    assert.ok(!countsText.includes('Checked by you'), `outside step leaked into Own checks: ${countsText}`);
    assert.ok(!countsText.includes('Failed'), `outside step leaked into Own checks: ${countsText}`);
    assert.ok(countsText.includes('3 Verified'), `expected 3 Verified in closure, got: ${countsText}`);

    // Result sheet summary note lists outside count, outside AssumedByModel (e-11), and earlier final (e-12).
    const outsideNote = host.querySelector('[data-testid="solve-outside-final-note"]')?.textContent || '';
    assert.ok(outsideNote.includes('6 active steps not used by the final answer'));
    assert.ok(outsideNote.includes('e-11'));
    assert.ok(outsideNote.includes('e-12'));

    ws.destroy();
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('GATE-3: describeCriterion formats from parameters, never raw IDs, and shows Different model only when required', () => {
  const sameModelCrit = {
    id: 'final_different_model_review',
    met: true,
    evidence: {
      kind: 'final_tier_at_least',
      required: 'model_agreed_same_model',
      require_different_model: false,
    },
  };
  const sameModelText = describeCriterion(sameModelCrit);
  assert.ok(!sameModelText.includes('final_different_model_review'));
  assert.ok(!sameModelText.includes('Different model'));
  assert.ok(sameModelText.includes('Model agreed (same model)'));

  const diffModelCrit = {
    id: 'final_different_model_review',
    met: false,
    evidence: {
      kind: 'final_tier_at_least',
      required: 'model_agreed',
      require_different_model: true,
      re_rooted_past_active_final: ['e-7'],
    },
  };
  const diffModelText = describeCriterion(diffModelCrit);
  assert.ok(diffModelText.includes('Different model'));
  assert.ok(diffModelText.includes('e-7'));
  assert.ok(!diffModelText.includes('final_different_model_review'));

  assert.equal(
    describeCriterion({ id: 'c-1', evidence: { kind: 'closure_tier_at_least', required: 'checked_numerically', require_different_model: false } }),
    'All closure steps: at least Numerically checked',
  );
  assert.equal(
    describeCriterion({ id: 'c-2', evidence: { kind: 'named_check_passed', check: 'dimensions', on: 'all_results' } }),
    'Check "dimensions" passed (on all result steps)',
  );
  assert.equal(
    describeCriterion({ id: 'c-3', evidence: { kind: 'no_open_flags' } }),
    'No unacknowledged assumptions or open flags',
  );
  assert.equal(
    describeCriterion({ id: 'c-4', evidence: { kind: 'user_confirms', text: 'Confirm TeX' } }),
    'Confirm TeX',
  );
});

test('GATE-9: result_sheet.status_line drives Not done heading, model labels & open_items render, and summary falls back when no claims', () => {
  const dom = makeFakeDom();
  try {
    const view = loadFixture();
    // 1. Live result_sheet.status_line overrides stale done.status === finished_open_items -> "Not done: 1 step failed"
    view.result_sheet = { status_line: 'Not done: 1 step failed' };
    // 2. Final step without claims and empty done.summary_markdown falls back to finalStep.summary.
    const finalStep = view.steps.find((s) => s.entry_id === 'e-10');
    finalStep.claims = [];
    finalStep.summary = 'Prose final answer fallback text';
    view.done.summary_markdown = '';
    view.done.open_items = ['Check boundary conditions', 'Confirm sign convention'];

    const host = dom.makeEl('div');
    const ws = createSolveWorkspace(host, view, { katex: null });

    assert.equal(host.querySelector('[data-testid="solve-done-heading"]')?.textContent, 'Not done: 1 step failed');
    assert.ok(host.querySelector('[data-testid="solve-result-answer"]')?.textContent.includes('Prose final answer fallback text'));
    const sumWrap = host.querySelector('.solve-result-summary-wrap');
    assert.ok(sumWrap?.textContent.includes('Summary (written by model)'));
    assert.ok(host.querySelector('[data-testid="solve-result-summary"]')?.textContent.includes('Prose final answer fallback text'));

    const openSec = host.querySelector('[data-testid="solve-result-open-items"]');
    assert.ok(openSec, 'open_items section must render');
    assert.ok(openSec.textContent.includes('Open items (written by model)'));
    assert.ok(openSec.textContent.includes('Check boundary conditions'));
    assert.ok(openSec.textContent.includes('Confirm sign convention'));

    ws.destroy();
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('#27: result_sheet.criteria overrides done.criteria even when done=false and never parrots Met on stale/not-done sheets', () => {
  const dom = makeFakeDom();
  try {
    const view = {
      setup: {
        done: [{ id: 'final_result_tier', kind: 'final_tier_at_least', params: { tier: 'verified' } }],
      },
      done: {
        final_entry_id: 'e-8',
        status: 'finished',
        criteria: [{ id: 'final_result_tier', kind: 'final_tier_at_least', met: true, evidence: {} }],
        rests_on: { given: [], cited: [], assumed_by_model: [], weakest: [] },
      },
      result_sheet: {
        done: false,
        status: 'not_done',
        status_line: 'Not done: 1 step stale',
        criteria: [{ id: 'final_result_tier', kind: 'final_tier_at_least', met: false, evidence: { actual: 'stale' } }],
      },
      steps: [{
        entry_id: 'e-8',
        entry_type: 'final_answer',
        summary: 'Final answer',
        badge: { own: 'verified', effective: 'stale', stale: true, label: 'Stale' },
      }],
    };
    const sheet = renderSolveResultSheet(globalThis.document, view, new Map(), { katex: null });
    assert.equal(sheet.querySelector('[data-testid="solve-done-heading"]')?.textContent, 'Not done: 1 step stale');
    const li = sheet.querySelector('li[data-criterion-id="final_result_tier"]');
    assert.equal(li?.getAttribute('data-met'), 'false');
    assert.ok(li?.textContent.includes('Open'));
    assert.ok(!li?.textContent.includes('Met'));

    // Without result_sheet.criteria, done=false must fall back to [] and never leak done.criteria met=true.
    const noCritSheet = renderSolveResultSheet(globalThis.document, {
      ...view,
      result_sheet: { done: false, status: 'not_done' },
    }, new Map(), { katex: null });
    assert.equal(noCritSheet.querySelector('[data-testid="solve-done-heading"]')?.textContent, 'Not done');
    assert.equal(noCritSheet.querySelectorAll('li[data-met="true"]').length, 0);
    assert.equal(resolveDoneHeading(view.done, { done: false }), 'Not done');
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('#28: rests-on sections include colon and comma separators in result sheet and space in step badge', () => {
  const dom = makeFakeDom();
  try {
    const view = loadFixture();
    view.result_sheet = {
      done: true,
      status: 'finished',
      status_line: 'Done',
      criteria: [{ id: 'final_result_tier', met: true }],
      rests_on: {
        given: [],
        cited: [],
        assumed_by_model: [],
        weakest: [
          { entry_id: 'e-7', tier: 'verified' },
          { entry_id: 'e-6', tier: 'verified' },
        ],
      },
    };
    view.steps.push(
      { entry_id: 'e-7', entry_type: 'derivation', badge: { own: 'verified', effective: 'verified', label: 'Verified' } },
      { entry_id: 'e-6', entry_type: 'derivation', badge: { own: 'verified', effective: 'verified', label: 'Verified' } },
    );
    const sheet = renderSolveResultSheet(globalThis.document, view, new Map(), { katex: null });
    const restsEl = sheet.querySelector('[data-testid="solve-result-rests"]');
    assert.ok(restsEl, 'rests section must render');
    assert.match(restsEl.textContent, /Rests on: e-7 \(.*\), e-6 \(.*\)/);
    assert.doesNotMatch(restsEl.textContent, /one-7/);

    const group = createSolveBadgeGroup({
      own: 'unchecked',
      effective: 'unchecked',
      label: 'Unchecked',
      rests_on_line: 'rests on e-2 (unchecked), e-3 (unchecked)',
      unchecked_deps: ['e-2', 'e-3'],
    }, { onSelectStep: () => {} });
    const badgeRests = group.querySelector('[data-badge-role="rests-on"]');
    assert.ok(badgeRests);
    assert.match(badgeRests.textContent, /rests on e-2 \(unchecked\), e-3 \(unchecked\) e-2, e-3/);
    assert.doesNotMatch(badgeRests.textContent, /\)e-2/);
    assert.doesNotMatch(badgeRests.textContent, /e-2e-3/);

    // Superseded weakest dependency in done.rests_on must display "superseded", not stale "Verified".
    const supView = loadFixture();
    supView.done.rests_on = { given: [], cited: [], assumed_by_model: [], weakest: [{ entry_id: 'e-7', tier: 'verified' }] };
    supView.result_sheet = { done: false, status: 'not_done', status_line: 'Not done: 1 step stale', criteria: [] };
    const existingE7 = supView.steps.find((s) => s.entry_id === 'e-7');
    existingE7.superseded_by = 'e-9';
    existingE7.badge = { own: 'verified', effective: 'verified', label: 'Verified' };
    const supSheet = renderSolveResultSheet(globalThis.document, supView, new Map(), { katex: null });
    assert.match(supSheet.querySelector('[data-testid="solve-result-rests"]')?.textContent || '', /Rests on: e-7 \(superseded\)/);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('N13: Result sheet marks stale model narrative when narrative_stale is true and leaves fresh narrative unchanged', () => {
  const dom = makeFakeDom();
  try {
    const staleView = loadFixture();
    staleView.result_sheet = { done: true, status: 'finished', status_line: 'Done', criteria: [] };
    staleView.done.status = 'finished';
    staleView.done.effective_tier = 'verified';
    staleView.done.narrative_stale = true;
    staleView.done.narrative_tier = 'unchecked';
    staleView.done.summary_markdown = 'Preliminary summary before symbolic verification.';
    staleView.done.open_items = ['Run symbolic check on final answer'];

    const staleSheet = renderSolveResultSheet(globalThis.document, staleView, new Map(), { katex: null });
    const staleWrap = staleSheet.querySelector('[data-testid="solve-narrative-stale"]');
    assert.ok(staleWrap, 'stale narrative wrapper must carry data-testid="solve-narrative-stale"');
    assert.ok(staleWrap.classList.contains('solve-narrative-stale'));
    const sumWrap = staleSheet.querySelector('.solve-result-summary-wrap');
    assert.ok(sumWrap?.classList.contains('solve-narrative-stale'));
    assert.equal(
      sumWrap.querySelector('.solve-subhead')?.textContent,
      'Summary (written by model when the result was Unchecked; the result has changed since)',
    );
    assert.ok(sumWrap.querySelector('[data-testid="solve-result-summary"]'));
    const openSec = staleSheet.querySelector('[data-testid="solve-result-open-items"]');
    assert.ok(openSec?.classList.contains('solve-narrative-stale'));
    assert.equal(openSec.querySelector('.solve-subhead')?.textContent, 'Open items at that time (written by model)');

    const freshView = loadFixture();
    freshView.result_sheet = { done: true, status: 'finished', status_line: 'Done', criteria: [] };
    freshView.done.narrative_stale = false;
    freshView.done.narrative_tier = 'verified';
    freshView.done.summary_markdown = 'Final verified summary.';
    freshView.done.open_items = ['Optional follow-up'];

    const freshSheet = renderSolveResultSheet(globalThis.document, freshView, new Map(), { katex: null });
    assert.equal(freshSheet.querySelector('[data-testid="solve-narrative-stale"]'), null);
    assert.equal(freshSheet.querySelector('.solve-result-summary-wrap')?.querySelector('.solve-subhead')?.textContent, 'Summary (written by model)');
    assert.equal(freshSheet.querySelector('[data-testid="solve-result-open-items"]')?.querySelector('.solve-subhead')?.textContent, 'Open items (written by model)');
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('F7: stale narrative names the older final it was written for when a newer final headlines the sheet', () => {
  const dom = makeFakeDom();
  try {
    const view = loadFixture();
    view.result_sheet = { done: true, status: 'finished_open_items', status_line: 'Done with open items', criteria: [] };
    view.done.narrative_stale = true;
    view.done.narrative_tier = 'unchecked';
    view.done.narrative_final_entry_id = 'e-3';
    view.done.summary_markdown = 'The coefficient is -pi^2/360.';
    view.done.open_items = ['Check the e-3 coefficient'];

    const sheet = renderSolveResultSheet(globalThis.document, view, new Map(), { katex: null });
    assert.equal(
      sheet.querySelector('.solve-result-summary-wrap')?.querySelector('.solve-subhead')?.textContent,
      'Summary (written by model for final e-3 when the result was Unchecked; the result has changed since)',
    );
    assert.equal(
      sheet.querySelector('[data-testid="solve-result-open-items"]')?.querySelector('.solve-subhead')?.textContent,
      'Open items at that time (written by model for final e-3)',
    );
  } finally {
    dom.restore();
  }
});

test('Pkg 6:renders locked target pill and dropped-dependencies diff cleanly without innerHTML', () => {
  const dom = makeFakeDom();
  try {
    const selected = [];
    const view = loadFixture();
    view.locked_target = {
      seq: 2,
      statement_sha256: 'a'.repeat(64),
      math_sha256: 'b'.repeat(64),
      statement_text: 'Show that f(x) = 0',
      extracted_target_expr: 'f(x) = 0',
      expected_symbols: ['x'],
      source_quotes: [],
      origin: 'user_setup',
    };
    view.result_sheet = {
      done: true,
      status: 'finished_open_items',
      status_line: 'Done with open items',
      criteria: [
        {
          id: 'final_result_tier',
          met: false,
          evidence: {
            kind: 'final_tier_at_least',
            required: 'verified',
            unverified_dropped_dependencies: ['e-3'],
          },
        },
      ],
      dropped_dependencies: [
        {
          entry_id: 'e-3',
          from_final_id: 'e-5',
          entry_type: 'derivation',
          summary: 'Unchecked lemma <script>alert(1)</script>',
          effective_tier: 'unchecked',
          replaced_in_new_closure: false,
          requires_verification: true,
        },
        {
          entry_id: 'e-4',
          from_final_id: 'e-5',
          entry_type: 'derivation',
          summary: 'Replaced algebra step',
          effective_tier: 'verified',
          replaced_in_new_closure: true,
          requires_verification: false,
        },
      ],
    };

    const sheet = renderSolveResultSheet(globalThis.document, view, new Map(), {
      katex: null,
      onSelectStep: (id) => selected.push(id),
    });

    const targetPill = sheet.querySelector('[data-testid="solve-locked-target"]');
    assert.ok(targetPill, 'locked target pill must render');
    assert.equal(targetPill.textContent, 'Target locked from setup');
    assert.equal(targetPill.getAttribute('data-target-origin'), 'user_setup');
    assert.equal(targetPill.title, 'f(x) = 0');

    const droppedSec = sheet.querySelector('[data-testid="solve-dropped-deps"]');
    assert.ok(droppedSec, 'dropped dependencies diff block must render');
    assert.equal(droppedSec.querySelector('.solve-subhead')?.textContent, 'Dropped dependencies from earlier answer');
    const items = droppedSec.querySelectorAll('.solve-dropped-dep-item');
    assert.equal(items.length, 2);
    assert.equal(items[0].getAttribute('data-entry-id'), 'e-3');
    assert.equal(items[0].getAttribute('data-requires-verification'), 'true');
    assert.ok(items[0].textContent.includes('Unchecked lemma <script>alert(1)</script>'));
    assert.ok(items[0].textContent.includes('Unchecked'));
    assert.ok(items[0].textContent.includes('dropped unverified'));
    items[0].querySelector('.solve-step-link')?.dispatch('click');
    assert.deepEqual(selected, ['e-3']);
    assert.equal(items[1].getAttribute('data-entry-id'), 'e-4');
    assert.equal(items[1].getAttribute('data-requires-verification'), 'false');
    assert.ok(items[1].textContent.includes('replaced in new closure'));

    const critLi = sheet.querySelector('li[data-criterion-id="final_result_tier"]');
    assert.ok(critLi?.textContent.includes('unverified dropped dependencies: e-3'));

    // Cited-source origin pill text.
    const citedView = loadFixture();
    citedView.result_sheet = {
      done: true,
      status: 'finished',
      status_line: 'Done',
      locked_target: {
        seq: 2,
        statement_sha256: 'c'.repeat(64),
        math_sha256: 'd'.repeat(64),
        statement_text: 'From Eq. (3)',
        origin: 'cited_source',
      },
      criteria: [],
    };
    const citedSheet = renderSolveResultSheet(globalThis.document, citedView, new Map(), { katex: null });
    const citedPill = citedSheet.querySelector('[data-testid="solve-locked-target"]');
    assert.equal(citedPill?.textContent, 'Target locked from cited source');
    assert.equal(citedPill?.getAttribute('data-target-origin'), 'cited_source');
    assert.equal(citedSheet.querySelector('[data-testid="solve-dropped-deps"]'), null);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});
