// F14: a Solver/Verifier picker change rebuilds only the models block of the Solve setup card.
// F18: the default verifier is one order-independent pick that prefers another provider family,
// and it is re-picked when the solver changes while the verifier is still the default.
import assert from 'node:assert/strict';
import test from 'node:test';

import { createSolveSetupView } from '../assets/solve_setup.js';
import { applyPrefillToState, applySolveViewToState, createInitialSolveState } from '../assets/solve_state.js';
import { canonicalProviderFamily, defaultVerifierFor } from '../assets/solve_state_roles.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const MODELS = [
  { provider: 'claude-cli', model: 'fable', label: 'Claude Code / fable' },
  { provider: 'claude-cli', model: 'sonnet', label: 'Claude Code / sonnet' },
  { provider: 'antigravity', model: 'gemini-4-neon', label: 'Antigravity / gemini-4-neon' },
  { provider: 'chatgpt', model: 'gpt-6.2-sol', label: 'ChatGPT / gpt-6.2-sol' },
];
const SERVER_ROLES = {
  solver: { provider: 'chatgpt', model: 'gpt-6.2-sol' },
  verifier: { provider: 'chatgpt', model: 'gpt-6.2-sol' },
};

function pickSolver(host, provider, model) {
  const prov = host.querySelector('[data-testid="solve-solver-provider"]');
  prov.value = provider;
  prov.dispatch('change');
  const sel = host.querySelector('[data-testid="solve-solver-select"]');
  sel.value = `${provider}::${model}`;
  sel.dispatch('change');
}

test('F14: changing the Solver picker keeps the statement, Run button and options mounted', () => {
  const dom = makeStageDom();
  try {
    const host = dom.makeEl('div');
    const view = createSolveSetupView(host, {
      initial: { statement: 'Compute $x^2$', connectedModels: MODELS, modelsLoaded: true, modelConnected: true },
    });
    const stmt = host.querySelector('[data-testid="solve-statement-input"]');
    const runBtn = host.querySelector('[data-testid="solve-run-btn"]');
    assert.ok(stmt && runBtn);

    pickSolver(host, 'antigravity', 'gemini-4-neon');

    assert.deepEqual(view.getState().solver, { provider: 'antigravity', model: 'gemini-4-neon' });
    assert.equal(host.querySelector('[data-testid="solve-statement-input"]'), stmt, 'statement textarea must not be rebuilt');
    assert.equal(host.querySelector('[data-testid="solve-run-btn"]'), runBtn, 'Run button must not be rebuilt');
    assert.equal(host.querySelectorAll('[data-testid="solve-solver-provider"]').length, 1, 'models block rendered once');
    assert.equal(host.querySelectorAll('[data-testid="solve-stage-caps"]').length, 1, 'stage caps rendered once');
  } finally {
    dom.restore();
  }
});

test('F18: default verifier does not depend on whether models or prefill arrive first', () => {
  // (i) models already loaded, then the server prefill.
  let a = createInitialSolveState({ connectedModels: MODELS, modelsLoaded: true });
  a = applyPrefillToState(a, { prefill: {}, roles: SERVER_ROLES });
  // (ii) prefill before models, then the models arrive with the view.
  let b = createInitialSolveState({ connectedModels: [] });
  b = applyPrefillToState(b, { prefill: {}, roles: SERVER_ROLES });
  b = applySolveViewToState(b, { connected_models: MODELS });

  assert.deepEqual(a.verifier, b.verifier);
  assert.notEqual(canonicalProviderFamily(a.verifier.provider), 'openai', 'prefers another provider family');
  assert.equal(a.sameModel, false);
  // An Agents-tab verifier from another family is honoured; an unconnected one is not.
  const gem = { provider: 'antigravity', model: 'gemini-4-neon' };
  assert.deepEqual(defaultVerifierFor(SERVER_ROLES.solver, MODELS, gem), gem);
  assert.notDeepEqual(defaultVerifierFor(SERVER_ROLES.solver, MODELS, { provider: 'gemini', model: 'nope' }), { provider: 'gemini', model: 'nope' });
});

test('F18: switching the solver re-picks a defaulted verifier from another provider family', () => {
  const dom = makeStageDom();
  try {
    const host = dom.makeEl('div');
    const view = createSolveSetupView(host, {
      initial: { statement: 'Compute $x^2$', connectedModels: MODELS, modelsLoaded: true, modelConnected: true },
    });
    view.applyPrefill({ prefill: {}, roles: SERVER_ROLES });
    assert.equal(canonicalProviderFamily(view.getState().verifier.provider), 'anthropic');

    pickSolver(host, 'claude-cli', 'sonnet');

    const { solver, verifier } = view.getState();
    assert.deepEqual(solver, { provider: 'claude-cli', model: 'sonnet' });
    assert.notEqual(canonicalProviderFamily(verifier.provider), 'anthropic', `verifier ${JSON.stringify(verifier)}`);
  } finally {
    dom.restore();
  }
});
