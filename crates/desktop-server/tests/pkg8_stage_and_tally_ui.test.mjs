// Tests for pkg8 Slice 2 UI controls: visible Solve stage hard caps (pilot vs full),
// configurable independent review count with live cost estimate, R22-guarded review tally badges,
// terminology audit (no "CLIs"), and zero-innerHTML XSS safety.
import assert from 'node:assert/strict';
import test from 'node:test';

import {
  createSolveBadgeGroup,
  formatReviewTallyLine,
  mapBadgeToUiSpec,
  resolveSafeReviewTallyLine,
} from '../assets/solve_badges.js';
import {
  clampReviewCount,
  estimateExtraReviewCalls,
  formatReviewCostEstimate,
  renderModelsSection,
  renderStageAndReviewControls,
  resolveStageCaps,
} from '../assets/solve_setup_fields.js';
import { createInitialSolveState } from '../assets/solve_state.js';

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
      value: '',
      min: '',
      max: '',
      placeholder: '',
      title: '',
      disabled: false,
      checked: false,
      selected: false,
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
  };
  return {
    makeEl,
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() { globalThis.document = prevDoc; },
  };
}

function walkTree(node, fn) {
  fn(node);
  for (const child of node.children || []) walkTree(child, fn);
}

test('solve_setup_fields.js: visible stage hard caps (calculate vs prove) and budget updates', () => {
  assert.deepEqual(resolveStageCaps({ taskKind: 'calculate', budgets: {} }), {
    pilotMaxCalls: 4,
    fullMaxCalls: 24,
    maxDebugDepth: 2,
  });
  assert.deepEqual(resolveStageCaps({ taskKind: 'prove', budgets: {} }), {
    pilotMaxCalls: 6,
    fullMaxCalls: 60,
    maxDebugDepth: 2,
  });
  assert.deepEqual(resolveStageCaps({ taskKind: 'check_derivation', budgets: {} }), {
    pilotMaxCalls: 6,
    fullMaxCalls: 60,
    maxDebugDepth: 2,
  });

  const dom = makeFakeDom();
  try {
    const state = createInitialSolveState({
      taskKind: 'prove',
      connectedModels: [
        { provider: 'openai', model: 'gpt-5', label: 'OpenAI / gpt-5' },
        { provider: 'anthropic', model: 'claude-sonnet', label: 'Anthropic / claude-sonnet' },
      ],
    });
    const card = dom.makeEl('div');
    let renders = 0;
    renderModelsSection(card, state, () => {}, () => { renders += 1; });

    const panel = card.querySelector('[data-testid="solve-stage-caps"]');
    assert.ok(panel, 'stage caps panel must render inside models section');
    const pilotIn = card.querySelector('[data-testid="solve-pilot-cap"]');
    const fullIn = card.querySelector('[data-testid="solve-full-cap"]');
    const debugIn = card.querySelector('[data-testid="solve-debug-depth"]');
    assert.equal(pilotIn.value, '6');
    assert.equal(fullIn.value, '60');
    assert.equal(debugIn.value, '2');

    // User edits update state.budgets and clamp pilot <= full.
    pilotIn.value = '8';
    pilotIn.dispatch('change');
    assert.equal(state.budgets.pilot_max_model_calls, 8);

    fullIn.value = '5';
    fullIn.dispatch('change');
    assert.equal(state.budgets.max_model_calls, 5);
    assert.equal(state.budgets.pilot_max_model_calls, 5);
    assert.equal(pilotIn.value, '5');
    // The server refuses per-leg > full ("max_model_calls_per_leg must be in 1..=max_model_calls").
    assert.ok(state.budgets.max_model_calls_per_leg <= 5, `per-leg cap ${state.budgets.max_model_calls_per_leg} exceeds full cap 5`);

    debugIn.value = '3';
    debugIn.dispatch('change');
    assert.equal(state.budgets.max_debug_depth, 3);

    // Terminology & zero-innerHTML guardrails.
    assert.ok(!card.textContent.includes('CLIs'), `forbidden term "CLIs" found in DOM: ${card.textContent}`);
    assert.doesNotMatch(panel.textContent, /\b(verified|proved|new|novel)\b/i);
    assert.equal(dom.innerHtmlWrites, 0);
    assert.equal(renders, 0);
  } finally {
    dom.restore();
  }
});

test('solve_setup_fields.js: configurable review_count (1..5), live cost estimate, and done min_reviews sync', () => {
  assert.equal(clampReviewCount(-2), 1);
  assert.equal(clampReviewCount(0), 1);
  assert.equal(clampReviewCount(1), 1);
  assert.equal(clampReviewCount(3), 3);
  assert.equal(clampReviewCount(9), 5);
  assert.equal(clampReviewCount('bad'), 1);

  assert.equal(estimateExtraReviewCalls(1), 0);
  assert.equal(estimateExtraReviewCalls(3), 4);
  assert.equal(estimateExtraReviewCalls(5, 3), 12);
  assert.equal(formatReviewCostEstimate(1), '1 review (0 extra calls)');
  assert.equal(formatReviewCostEstimate(3), '3 reviews (+4 est. calls)');
  assert.doesNotMatch(formatReviewCostEstimate(5), /\b(verified|proved|new|novel)\b/i);

  const dom = makeFakeDom();
  try {
    const state = createInitialSolveState({ taskKind: 'prove' });
    const card = dom.makeEl('div');
    let renders = 0;
    renderStageAndReviewControls(card, state, () => { renders += 1; });

    const revSel = card.querySelector('[data-testid="solve-review-count"]');
    const costEl = card.querySelector('[data-testid="solve-review-cost"]');
    assert.equal(revSel.value, '1');
    assert.equal(costEl.textContent, '1 review (0 extra calls)');

    revSel.value = '3';
    revSel.dispatch('change');
    assert.equal(state.budgets.review_count, 3);
    assert.equal(costEl.textContent, '3 reviews (+4 est. calls)');
    assert.equal(renders, 1);
    const tierItems = state.done.filter(
      (c) => c.kind === 'final_tier_at_least' || c.kind === 'closure_tier_at_least',
    );
    assert.ok(tierItems.length >= 2);
    for (const item of tierItems) assert.equal(item.params.min_reviews, 3);

    // Switching back to 1 clears min_reviews cleanly.
    revSel.value = '1';
    revSel.dispatch('change');
    assert.equal(state.budgets.review_count, 1);
    assert.equal(costEl.textContent, '1 review (0 extra calls)');
    for (const item of tierItems) assert.equal(item.params.min_reviews, undefined);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('solve_badges.js: formatReviewTallyLine covers independent, same-model, refuted, inconclusive, and zero reviews', () => {
  assert.equal(
    formatReviewTallyLine({ total: 3, agreed: 3, refuted: 0, inconclusive: 0, distinct_models: 2, has_different_model: true }),
    '3 of 3 independent reviews agree (2 models)',
  );
  assert.equal(
    formatReviewTallyLine({ total: 2, agreed: 2, refuted: 0, inconclusive: 0, distinct_models: 1, has_different_model: false }),
    '2 of 2 reviews agree (same model)',
  );
  assert.equal(
    formatReviewTallyLine({ total: 2, agreed: 1, refuted: 1, inconclusive: 0, distinct_models: 1, has_different_model: true }),
    '1 of 2 reviews agree (1 refuted)',
  );
  assert.equal(
    formatReviewTallyLine({ total: 2, agreed: 0, refuted: 2, inconclusive: 0, distinct_models: 1, has_different_model: true }),
    '2 of 2 reviews refuted',
  );
  assert.equal(
    formatReviewTallyLine({ total: 2, agreed: 0, refuted: 0, inconclusive: 2, distinct_models: 1, has_different_model: false }),
    '0 of 2 reviews agree (2 inconclusive)',
  );
  assert.equal(formatReviewTallyLine({ total: 0, agreed: 0, refuted: 0, inconclusive: 0 }), '');
  assert.equal(formatReviewTallyLine(null), '');
});

test('solve_badges.js: review-tally chip uses textContent only (XSS-safe) and R22 rejects forbidden words', () => {
  const dom = makeFakeDom();
  try {
    const tally = { total: 3, agreed: 3, refuted: 0, inconclusive: 0, distinct_models: 2, independent: true };
    const badge = { own: 'model_agreed', effective: 'model_agreed', label: 'Model agreed', review_tally: tally };

    const spec = mapBadgeToUiSpec(badge);
    assert.ok(spec.title.includes('3 of 3 independent reviews agree (2 models)'));

    const group = createSolveBadgeGroup(badge);
    const chip = group.querySelector('[data-badge-role="review-tally"]');
    assert.ok(chip, 'review-tally chip must render');
    assert.equal(chip.className, 'solve-review-tally-chip');
    assert.equal(chip.textContent, '3 of 3 independent reviews agree (2 models)');

    // XSS payload in review_tally_line stays literal textContent with zero innerHTML or injected tags.
    const xssLine = '<script>alert(1)</script> 2 of 2 reviews agree <img src=x onerror=alert(2)>';
    const xssGroup = createSolveBadgeGroup({
      own: 'model_agreed',
      effective: 'model_agreed',
      review_tally_line: xssLine,
    });
    const xssChip = xssGroup.querySelector('[data-badge-role="review-tally"]');
    assert.equal(xssChip.textContent, xssLine);
    walkTree(xssGroup, (node) => {
      assert.notEqual(node.tagName, 'SCRIPT');
      assert.notEqual(node.tagName, 'IMG');
    });

    // R22 fail-closed guard rejects any tally string containing verified, proved, new, or novel.
    for (const badWord of ['verified', 'Verified', 'proved', 'PROVED', 'new', 'novel']) {
      const badText = `3 of 3 ${badWord} reviews agree`;
      assert.equal(formatReviewTallyLine(badText), '', `must reject "${badWord}"`);
      assert.equal(resolveSafeReviewTallyLine({ review_tally_line: badText }), '', `must reject "${badWord}"`);
      const badGroup = createSolveBadgeGroup({
        own: 'model_agreed',
        effective: 'model_agreed',
        review_tally_line: badText,
      });
      assert.equal(badGroup.querySelector('[data-badge-role="review-tally"]'), null);
      const badSpec = mapBadgeToUiSpec({ own: 'model_agreed', effective: 'model_agreed', review_tally_line: badText });
      assert.doesNotMatch(badSpec.title, /\b(verified|proved|new|novel)\b/i);
    }

    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});
