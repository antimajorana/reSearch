// Regression tests for WP3-B Solve & Model Picker UX improvements (Items 2, 3, 6, 7).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  ACTIVE_GRANTS_NOTE,
  AUTO_APPROVE_TOOLS_NOTE,
  GRANT_KIND_SESSION_CAPABILITY,
  GRANT_KIND_WORKER_SESSION,
  NO_AUTO_APPROVE_NOTE,
  createApprovalCard,
} from '../assets/approval_card.js';
import { normalizeConnectedModels } from '../assets/mode_stages.js';
import { createSolveSetupView } from '../assets/solve_setup.js';
import {
  SAME_MODEL_DETAIL,
  SAME_MODEL_WARNING,
  SOLVE_PROVIDERS_HINT,
  pickDistinctVerifierModel,
} from '../assets/solve_state.js';
import { createSolveWhyPopover } from '../assets/solve_why.js';
import { renderSolveResultSheet } from '../assets/solve_result_sheet.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(here, '..');

function makeFakeDom() {
  let innerHtmlWrites = 0;
  let doc = null;
  const makeNode = (tag = 'div', ns = null) => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const node = {
      tagName: String(tag).toUpperCase(),
      namespaceURI: ns,
      ownerDocument: doc,
      children: [],
      style: {},
      type: '',
      value: '',
      label: '',
      title: '',
      placeholder: '',
      checked: false,
      selected: false,
      disabled: false,
      rows: 0,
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
      set innerHTML(_) { innerHtmlWrites += 1; },
      setAttribute(k, v) { attrs.set(String(k), String(v)); },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      contains(target) {
        if (!target) return false;
        if (target === this) return true;
        return this.children.some((c) => typeof c?.contains === 'function' && c.contains(target));
      },
      focus() { if (doc) doc.activeElement = this; },
      append(...nodes) { this.children.push(...nodes); },
      appendChild(n) { this.children.push(n); return n; },
      replaceChildren(...nodes) { this.children = [...nodes]; text = ''; },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      dispatch(type, event = {}) {
        const ev = { target: this, preventDefault() {}, stopPropagation() {}, ...event };
        for (const fn of listeners.get(type) || []) fn(ev);
        return ev;
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const attr = sel.match(/^\[([^=\]]+)(?:="([^"]*)")?\]$/);
          if (attr) {
            const val = n.getAttribute(attr[1]);
            return attr[2] === undefined ? val !== null : val === attr[2];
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
    return node;
  };
  const prevDoc = globalThis.document;
  doc = { activeElement: null, createElement: (t) => makeNode(t, null), createElementNS: (ns, t) => makeNode(t, ns) };
  globalThis.document = doc;
  return {
    document: doc,
    makeEl: (t = 'div') => makeNode(t, null),
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() { globalThis.document = prevDoc; },
  };
}

test('Item 2: approval card & Solve setup reflect auto_approve_tools honestly for true, false, and active-grant states', () => {
  const dom = makeFakeDom();
  try {
    // 1. Direct approval_card with autoApproveTools: true never claims "nothing is auto-approved".
    const hostAuto = dom.makeEl('div');
    createApprovalCard(hostAuto, {
      autoApproveTools: true,
      preTurnSupported: false,
      grants: [
        { id: 'w1', kind: GRANT_KIND_WORKER_SESSION, caller: 'solver:solve', tool_id: 'sympy_eval', label: 'SymPy', granted: false },
      ],
    });
    assert.ok(hostAuto.textContent.includes(AUTO_APPROVE_TOOLS_NOTE));
    assert.ok(hostAuto.textContent.includes('Settings → Advanced'));
    assert.ok(!/nothing is auto-approved/i.test(hostAuto.textContent));

    // 2. Direct approval_card with autoApproveTools: false and no active grants shows NO_AUTO_APPROVE_NOTE.
    const hostManual = dom.makeEl('div');
    const manualCard = createApprovalCard(hostManual, {
      autoApproveTools: false,
      preTurnSupported: false,
      grants: [
        { id: 's1', kind: GRANT_KIND_SESSION_CAPABILITY, effect: 'network-read', label: 'Literature', granted: false },
      ],
    });
    assert.ok(hostManual.textContent.includes(NO_AUTO_APPROVE_NOTE));
    assert.ok(hostManual.textContent.includes('nothing is auto-approved'));

    // 3. Once a grant is active (autoApproveTools: false), card must stop claiming "nothing is auto-approved".
    manualCard.update([
      { id: 's1', kind: GRANT_KIND_SESSION_CAPABILITY, effect: 'network-read', label: 'Literature', granted: true },
    ]);
    assert.ok(hostManual.textContent.includes(ACTIVE_GRANTS_NOTE));
    assert.ok(!/nothing is auto-approved/i.test(hostManual.textContent));

    // 4. Solve setup view propagates auto_approve_tools from applyView and applyPrefill.
    const solveHost = dom.makeEl('div');
    const view = createSolveSetupView(solveHost, {
      initial: {
        approvalGrants: { pre_turn_approver_supported: false, auto_approve_tools: true, grants: [] },
      },
    });
    const approvalHost = () => solveHost.querySelector('[data-testid="solve-approval-host"]');
    assert.ok(approvalHost().textContent.includes(AUTO_APPROVE_TOOLS_NOTE));
    assert.ok(!/nothing is auto-approved/i.test(approvalHost().textContent));

    view.applyView({
      auto_approve_tools: false,
      approval_grants: { pre_turn_approver_supported: false, auto_approve_tools: false, grants: [] },
    });
    assert.ok(approvalHost().textContent.includes(NO_AUTO_APPROVE_NOTE));

    view.applyPrefill({
      prefill: { task_kind: 'calculate' },
      auto_approve_tools: true,
      approval_grants: { pre_turn_approver_supported: false, auto_approve_tools: true, grants: [] },
    });
    assert.ok(approvalHost().textContent.includes(AUTO_APPROVE_TOOLS_NOTE));
    assert.ok(!/nothing is auto-approved/i.test(approvalHost().textContent));

    // 5. Server Rust sources expose auto_approve_tools on both view and prefill payloads.
    const solveViewRs = fs.readFileSync(path.join(crateRoot, 'src', 'solve_view.rs'), 'utf8');
    const solveRs = fs.readFileSync(path.join(crateRoot, 'src', 'solve.rs'), 'utf8');
    assert.ok(solveViewRs.includes('"auto_approve_tools"'));
    assert.ok(solveRs.includes('"auto_approve_tools"'));
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('Item 3: default Verifier picks a distinct connected model (preferring different provider) and 1-model shows prominent warning', () => {
  const dom = makeFakeDom();
  try {
    // (a) Multiple models across providers -> prefers different provider over same-provider second model.
    const multiProvider = [
      { provider: 'openai', model: 'gpt-5', providerLabel: 'OpenAI API', label: 'gpt-5' },
      { provider: 'openai', model: 'gpt-4.1', providerLabel: 'OpenAI API', label: 'gpt-4.1' },
      { provider: 'anthropic', model: 'claude-sonnet-4-6', providerLabel: 'Anthropic API', label: 'claude-sonnet-4-6' },
    ];
    assert.deepEqual(
      pickDistinctVerifierModel({ provider: 'openai', model: 'gpt-5' }, multiProvider),
      { provider: 'anthropic', model: 'claude-sonnet-4-6' },
    );

    const host2 = dom.makeEl('div');
    const view2 = createSolveSetupView(host2, {
      initial: {
        modelConnected: true,
        connectedModels: multiProvider,
        solver: { provider: 'openai', model: 'gpt-5' },
      },
    });
    assert.deepEqual(view2.getState().solver, { provider: 'openai', model: 'gpt-5' });
    assert.deepEqual(view2.getState().verifier, { provider: 'anthropic', model: 'claude-sonnet-4-6' });
    assert.equal(view2.getState().sameModel, false);
    assert.equal(host2.querySelector('[data-testid="solve-same-model-warning"]'), null);

    // Same-provider fallback when only 2 models on one provider are connected.
    const sameProvModels = [
      { provider: 'openai', model: 'gpt-5', providerLabel: 'OpenAI API', label: 'gpt-5' },
      { provider: 'openai', model: 'gpt-4.1', providerLabel: 'OpenAI API', label: 'gpt-4.1' },
    ];
    assert.deepEqual(
      pickDistinctVerifierModel({ provider: 'openai', model: 'gpt-5' }, sameProvModels),
      { provider: 'openai', model: 'gpt-4.1' },
    );

    // Selecting the same model as Solver triggers prominent warning banner.
    const verSel = host2.querySelector('[data-testid="solve-verifier-select"]');
    verSel.value = 'openai::gpt-5';
    verSel.dispatch('change');
    const manualWarn = host2.querySelector('[data-testid="solve-same-model-warning"]');
    assert.ok(manualWarn);
    assert.ok(manualWarn.classList.contains('solve-same-model-banner'));
    assert.equal(manualWarn.getAttribute('role'), 'alert');
    assert.ok(manualWarn.textContent.includes(SAME_MODEL_WARNING));
    assert.ok(manualWarn.textContent.includes('Model agreed (same model)'));
    assert.ok(manualWarn.textContent.includes(SAME_MODEL_DETAIL));

    // (b) Single connected model -> prominent same-model warning is visible immediately.
    const host1 = dom.makeEl('div');
    const view1 = createSolveSetupView(host1, {
      initial: {
        modelConnected: true,
        connectedModels: [{ provider: 'openai', model: 'gpt-5', providerLabel: 'OpenAI API', label: 'gpt-5' }],
      },
    });
    assert.equal(view1.getState().sameModel, true);
    const singleWarn = host1.querySelector('[data-testid="solve-same-model-warning"]');
    assert.ok(singleWarn, '1 connected model must render prominent same-model warning');
    assert.ok(singleWarn.classList.contains('solve-same-model-banner'));
    assert.equal(singleWarn.getAttribute('role'), 'alert');
    assert.ok(singleWarn.textContent.includes('Model agreed (same model)'));
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('Items 6 & 7 & #22: Solve Solver AND Verifier expose all signed-in providers (including Claude & Antigravity), preserve on reopen, and allow CLI selection in Review with another model', () => {
  const dom = makeFakeDom();
  try {
    const normalized = normalizeConnectedModels({
      providers: [
        { id: 'claude-cli', label: 'Claude Code', route: 'claude-cli', models: [{ id: 'sonnet', label: 'Sonnet' }] },
        { id: 'antigravity', label: 'Antigravity', route: 'antigravity', models: [{ id: 'gemini-3.8', label: 'Gemini 3.8' }] },
        {
          id: 'chatgpt',
          label: 'ChatGPT (your subscription, Sign in with ChatGPT)',
          route: 'api',
          models: [
            { id: 'gpt-5.4', label: 'gpt-5.4' },
            { id: 'o4-mini', label: 'ChatGPT / o4-mini' },
          ],
        },
        {
          id: 'anthropic',
          label: 'Anthropic API',
          route: 'api',
          models: [
            { id: 'claude-sonnet-4-6', label: 'Claude Sonnet 4.6 (Anthropic API)' },
          ],
        },
      ],
    });
    assert.equal(normalized.length, 5, 'All connected models including CLI routes (1 claude-cli + 1 antigravity + 2 chatgpt + 1 anthropic) must be preserved for Solve');

    const host = dom.makeEl('div');
    const setupView = createSolveSetupView(host, {
      initial: { modelConnected: true, connectedModels: normalized },
    });

    const solverProv = host.querySelector('[data-testid="solve-solver-provider"]');
    assert.deepEqual(
      solverProv.querySelectorAll('option').map((o) => o.value),
      ['', 'claude-cli', 'antigravity', 'chatgpt', 'anthropic'],
      'Solver must offer all signed-in providers including Claude Code and Antigravity',
    );
    solverProv.value = 'chatgpt';
    solverProv.dispatch('change');
    const solverSel = host.querySelector('[data-testid="solve-solver-select"]');
    assert.deepEqual(
      solverSel.querySelectorAll('option').map((o) => ({ text: o.textContent, value: o.value })),
      [
        { text: 'Not selected', value: '' },
        { text: 'gpt-5.4', value: 'chatgpt::gpt-5.4' },
        { text: 'o4-mini', value: 'chatgpt::o4-mini' },
      ],
    );

    const verProv = host.querySelector('[data-testid="solve-verifier-provider"]');
    assert.deepEqual(
      verProv.querySelectorAll('option').map((o) => o.value),
      ['claude-cli', 'antigravity', 'chatgpt', 'anthropic'],
      'Verifier exposes all signed-in providers including Claude Code and Antigravity',
    );
    verProv.value = 'antigravity';
    verProv.dispatch('change');
    assert.deepEqual(setupView.getState().verifier, { provider: 'antigravity', model: 'gemini-3.8' });

    const hint = host.querySelector('[data-testid="solve-models-provider-hint"]');
    assert.ok(hint, 'Solve provider hint must be rendered');
    assert.equal(hint.textContent, SOLVE_PROVIDERS_HINT);
    assert.ok(hint.textContent.includes('Claude Code'));
    assert.ok(hint.textContent.includes('Antigravity'));
    assert.ok(hint.textContent.includes('Verifier'));

    // Reopening a saved Solve session keeps selected claude-cli Solver and antigravity Verifier.
    setupView.applyView({
      connected_models: normalized,
      model_connected: true,
      setup: {
        statement: 'Check reopened CLI models',
        task_kind: 'prove',
        target: { description: 'Proof', form: 'proof' },
        roles: {
          solver: { provider: 'claude-cli', model: 'sonnet' },
          verifier: { provider: 'antigravity', model: 'gemini-3.8' },
        },
        done: [],
      },
    });
    assert.deepEqual(setupView.getState().solver, { provider: 'claude-cli', model: 'sonnet' });
    assert.deepEqual(setupView.getState().verifier, { provider: 'antigravity', model: 'gemini-3.8' });

    // "Review with another model" inline selector offers claude-cli & antigravity.
    const whyHost = dom.makeEl('div');
    const reviews = [];
    createSolveWhyPopover(whyHost, {
      document: dom.document,
      step: { entry_id: 'e-1', entry_type: 'result', summary: 'x = 1', badge: { label: 'Unchecked' } },
      view: { setup: { roles: { solver: { provider: 'claude-cli', model: 'sonnet' }, verifier: { provider: 'antigravity', model: 'gemini-3.8' } } }, checks: [], receipts: [] },
      connectedModels: normalized,
      reviewEnabled: true,
      onReviewModel: (step, opts) => reviews.push({ step: step.entry_id, opts }),
    });
    whyHost.querySelector('[data-why-action="review_model"]').dispatch('click');
    const reviewSel = whyHost.querySelector('[data-testid="solve-review-verifier-select"]');
    assert.ok(reviewSel, 'Review with another model must open verifier selector when connectedModels are present');
    const revVals = reviewSel.querySelectorAll('option').map((o) => o.value);
    assert.ok(revVals.some((v) => v.includes('claude-cli')));
    assert.ok(revVals.some((v) => v.includes('antigravity')));
    reviewSel.value = JSON.stringify({ provider: 'antigravity', model: 'gemini-3.8' });
    whyHost.querySelector('[data-testid="solve-review-model-form"]').dispatch('submit');
    assert.deepEqual(reviews, [{ step: 'e-1', opts: { verifier: { provider: 'antigravity', model: 'gemini-3.8' } } }]);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('renderSolveResultSheet uses live result_sheet status, criteria, and rests_on over stale solve.done snapshot', () => {
  const dom = makeFakeDom();
  try {
    const sheet = renderSolveResultSheet(
      dom.document,
      {
        setup: {
          done: [{ id: 'final_result_tier', kind: 'final_tier_at_least', params: { tier: 'model_agreed' } }],
        },
        done: {
          final_entry_id: 'e-1',
          status: 'finished_open_items',
          criteria: [{ id: 'final_result_tier', met: false, evidence: { actual: 'unchecked' } }],
          rests_on: { given: [], cited: [], assumed_by_model: [], weakest: [{ entry_id: 'e-1', tier: 'unchecked' }] },
          summary_markdown: 'Derived.',
        },
        result_sheet: {
          done: true,
          status: 'finished',
          status_line: 'Done',
          criteria: [{ id: 'final_result_tier', met: true, evidence: { actual: 'model_agreed', required: 'model_agreed' } }],
          rests_on: { given: [], cited: [], assumed_by_model: [], weakest: [] },
        },
        steps: [{ entry_id: 'e-1', entry_type: 'final_answer', summary: 'x = 1', badge: { own: 'model_agreed', effective: 'model_agreed', label: 'Model agreed' } }],
      },
      new Map(),
    );
    assert.equal(sheet.getAttribute('data-done-status'), 'finished');
    assert.equal(sheet.querySelector('[data-testid="solve-done-heading"]').textContent, 'Done');
    const crit = sheet.querySelector('[data-criterion-id="final_result_tier"]');
    assert.equal(crit.getAttribute('data-met'), 'true');
    assert.equal(sheet.querySelector('[data-testid="solve-result-rests"]'), null);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});
