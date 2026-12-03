// Sweep 2: Continue on a run paused at its RUN budget is refused by the server (409). The
// stage banner shows that message and offers "Edit setup", which opens the setup card where the
// full budget cap is raised. Other Continue failures keep the plain banner.
import assert from 'node:assert/strict';
import test from 'node:test';
import { createModeStagesController } from '../assets/mode_stages.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const BUDGET_MSG = 'Run budget reached (3 of 3 model calls). Raise the full budget cap in Edit setup (Options) to continue.';
const setup = {
  revision: 1, statement: 'Sum $1/n^2$', task_kind: 'calculate', target: { description: 'closed form', form: 'closed_form' },
  done: [], conventions: '', symbols: [], dimensions: {}, assumptions: [],
  roles: { solver: { provider: 'antigravity', model: 'gemini-4-neon-medium' }, verifier: { provider: '', model: '' } },
  budgets: { max_model_calls: 3, max_wall_minutes: 10, max_model_calls_per_leg: 3, max_review_loops: 2, max_gate_bounces: 2 },
};
const pausedView = {
  setup, steps: [], handles: [], checks: [], receipts: [], model_connected: true,
  run_state: { state: 'paused', reason: 'budget', running: false, model_calls_used: 3, model_calls_max: 3 },
};

async function mountPaused(continueError) {
  const dom = makeStageDom();
  const stages = createModeStagesController({
    isModelConnected: () => true,
    listConnectedModels: () => [{ provider: 'antigravity', model: 'gemini-4-neon-medium', label: 'Antigravity' }],
    solveOpts: { debounceMs: 0 },
    fetchJson: async (method, url) => {
      if (method === 'GET' && url.endsWith('/solve/view')) return pausedView;
      if (method === 'GET' && url.endsWith('/handoffs')) return { handoffs: [] };
      if (method === 'POST' && url.endsWith('/solve/continue')) throw continueError;
      throw new Error(`Unexpected: ${method} ${url}`);
    },
  });
  await stages.syncFromRail('s-budget', [{ id: 's-budget', mode: 'solve' }]);
  return { dom, stages };
}

const clickContinue = async (dom) => {
  const contBtn = dom.solveStage.querySelector('[data-run-action="continue"]');
  assert.ok(contBtn, 'Continue must render on a paused run bar');
  contBtn.dispatch('click');
  await new Promise((r) => setTimeout(r, 15));
  return dom.solveStage.querySelector('[data-testid="solve-stage-banner"]');
};

test('a Continue refused at the run budget shows the message and an Edit setup action', async () => {
  const err = Object.assign(new Error(BUDGET_MSG), { status: 409 });
  const { dom, stages } = await mountPaused(err);
  try {
    const banner = await clickContinue(dom);
    assert.ok(banner?.textContent.includes('Run budget reached (3 of 3 model calls)'), banner?.textContent);
    const raise = banner.querySelector('[data-action="raise-budget"]');
    assert.ok(raise, 'the banner must offer a way to raise the budget');
    assert.equal(raise.textContent, 'Edit setup');
    assert.notEqual(stages.getSolveView().getState().phase, 'revising');
    const editBtn = dom.solveStage.querySelector('[data-action="edit-setup"]');
    assert.ok(editBtn, 'the collapsed setup bar has Edit setup');
    editBtn.click = () => editBtn.dispatch('click'); // the DOM fixture has no HTMLElement.click()
    raise.dispatch('click');
    assert.equal(stages.getSolveView().getState().phase, 'revising', 'Edit setup opens the setup card');
    assert.ok(dom.solveStage.querySelector('[data-testid="solve-full-cap"]'), 'the full budget cap field is reachable');
  } finally {
    dom.restore();
  }
});

test('other Continue failures keep the plain banner without the budget action', async () => {
  const { dom } = await mountPaused(Object.assign(new Error('a turn is already running'), { status: 409 }));
  try {
    const banner = await clickContinue(dom);
    assert.equal(banner?.textContent, 'a turn is already running');
    assert.equal(banner.querySelector('[data-action="raise-budget"]'), null);
  } finally {
    dom.restore();
  }
});
