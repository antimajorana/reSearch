import assert from 'node:assert/strict';
import test from 'node:test';
import { makeStageDom } from './stage_dom_fixture.mjs';
import { createSolveDiscussion } from '../assets/solve_discussion.js';
import { cases, referenceExperiment } from '../assets/solve_benchmarks.js';
import { createSolveSetupView } from '../assets/solve_setup.js';

function guided(branch = 0, version = 9) {
  return {
    setup: {
      statement: cases[0].statement, work_together: true,
      roles: { solver: { model: 'A', provider: 'openai' }, verifier: { model: 'B', provider: 'openai' } },
    },
    guidance: {
      approaches_seq: 4, step_count: 1, last_seq: 7, setup_seq: 2,
      notebook: {
        step_seq: 7, version, active: branch, items: [],
        branches: [{ name: branch ? 'Alternative' : 'Main', id: branch, questions: 0, results: [] }],
      },
    },
    solver_replies: [
      { seq: 4, text: '1. Direct\n2. Change variables', guided_action: 'approaches', model: 'A' },
      { seq: 7, text: 'Use a parameter.', guided_action: 'step', model: 'A' },
    ],
    model_connected: true,
    run_state: { state: 'paused', model_calls_used: 2, model_calls_max: 3 },
  };
}

function fixture() {
  const dom = makeStageDom();
  const turns = [], changes = [];
  const panel = createSolveDiscussion(document, {
    sessionId: 'math', guidanceDrafts: new Map(),
    onContinue: async body => { turns.push(body); return { ok: true }; },
    onNotebook: async body => { changes.push(body); return { ok: true }; },
  });
  const button = label => panel.element.querySelectorAll('button').find(b => b.textContent === label);
  const el = selector => panel.element.querySelector(selector);
  return { dom, turns, changes, panel, button, el };
}

test('Switching branches isolates unsent directions and every request carries its revision', async () => {
  const { dom, turns, panel, button, el } = fixture();
  try {
    panel.update(guided());
    const steer = el('[data-testid="solve-steer"]');
    steer.value = 'Stay on this route.';
    steer.dispatch('input');
    panel.update(guided(10, 10));
    assert.equal(steer.value, '');
    button('Challenge me').dispatch('click');
    steer.value = 'Test the endpoint.';
    steer.dispatch('input');
    panel.update(guided(0, 11));
    assert.equal(steer.value, 'Stay on this route.');
    panel.update(guided(10, 12));
    assert.equal(steer.value, 'Test the endpoint.');
    assert.equal(turns.length, 0);
    await el('form').dispatchAsync('submit');
    assert.deepEqual(turns, [{
      book_version: 12, branch_id: 10, setup_seq: 2, note: 'Test the endpoint.', guided_action: 'challenge', reply_to: 7,
    }]);
  } finally { dom.restore(); }
});

test('A request for another opinion is explicit and refuses to reuse the author', async () => {
  const { dom, panel, button, turns, el } = fixture();
  try {
    const same = guided();
    same.setup.roles.verifier.model = 'a';
    panel.update(same);
    button('Second opinion').dispatch('click');
    assert.ok(el('[data-testid="solve-steer-send"]').disabled);
    await el('form').dispatchAsync('submit');
    assert.equal(turns.length, 0);
    panel.update(guided());
    assert.equal(turns.length, 0);
    assert.ok(!el('[data-testid="solve-steer-send"]').disabled);
    await el('form').dispatchAsync('submit');
    assert.equal(turns[0].guided_action, 'review');
  } finally { dom.restore(); }
});

test('Notes, local checks and grading stay available without a model or call budget', async () => {
  const { dom, changes, turns, panel, button, el } = fixture();
  try {
    const view = guided();
    view.model_connected = false;
    view.run_state.model_calls_max = 2;
    panel.update(view);
    assert.ok(el('[data-testid="solve-steer-send"]').disabled);
    button('Add note').dispatch('click');
    el('[aria-label="Notebook entry"]').value = 'Test uniformity at the boundary.';
    button('Save note').dispatch('click');
    await Promise.resolve();
    assert.equal(changes[0].kind, 'open');
    assert.equal(changes[0].at, 7);
    button('Check algebra').dispatch('click');
    el('[aria-label="Polynomial equality"]').value = 'x+x=2*x';
    button('Check and save').dispatch('click');
    await Promise.resolve();
    assert.equal(changes[1].op, 'algebra');
    button('Evaluate · Logarithmic moment').dispatch('click');
    button('Run local experiment').dispatch('click');
    assert.match(panel.element.textContent, /3\.8757845850/);
    button('Save evaluation').dispatch('click');
    assert.equal(changes.length, 2);
    for (const row of panel.element.querySelectorAll('.solve-book-rating')) row.querySelector('select').value = '0';
    button('Save evaluation').dispatch('click');
    await Promise.resolve();
    assert.deepEqual(changes[2].ratings, [0, 0, 0, 0]);
    assert.equal(turns.length, 0);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally { dom.restore(); }
});

test('Solve setup redraws keep the open benchmark picker and protect the statement draft', () => {
  const dom = makeStageDom();
  try {
    const host = document.createElement('div');
    const view = createSolveSetupView(host);
    const picker = host.querySelector('.solve-benchmarks');
    const select = picker.querySelector('select');
    const load = picker.querySelector('button');
    picker.open = true;
    select.value = '2';

    view.applyView({
      connected_models: [{ provider: 'openai', model: 'A' }],
      toolbox: { available: true, line: 'Toolbox: ready' },
    });
    assert.ok(host.querySelector('.solve-benchmarks') === picker);
    assert.equal(picker.open, true);
    assert.equal(select.value, '2');

    const input = host.querySelector('#solve-statement-input');
    input.value = 'Keep this draft.';
    input.dispatch('input');
    view.applyPrefill({ prefill: {} });
    load.dispatch('click');
    assert.equal(host.querySelector('#solve-statement-input').value, 'Keep this draft.');

    const updatedInput = host.querySelector('#solve-statement-input');
    updatedInput.value = '';
    updatedInput.dispatch('input');
    load.dispatch('click');
    assert.equal(host.querySelector('#solve-statement-input').value, cases[2].statement);
    assert.equal(select.value, '2');

    view.destroy();
    createSolveSetupView(host);
    const nextPicker = host.querySelector('.solve-benchmarks');
    assert.notEqual(nextPicker, picker);
    assert.equal(nextPicker.open, false);
    assert.equal(nextPicker.querySelector('select').value, '0');
  } finally { dom.restore(); }
});

test('Reference experiments test four known results and two bounded open-problem subcases', () => {
  assert.deepEqual(cases.map(c => !!c.open), [false, false, false, false, true, true]);
  const [moment, endpoint, oscillator, quench, walks, fluid] = cases.map(c => referenceExperiment(c.experiment).values);
  assert.ok(Math.abs(moment[0] - Math.PI ** 3 / 8) < 1e-10);
  assert.ok(endpoint.every((v, i) => v > -7 && (!i || v < endpoint[i - 1])));
  assert.ok(Math.abs(oscillator[0] - 3) < 1e-12 && Math.abs(oscillator[5] + 42) < 1e-12);
  assert.ok(Math.abs(quench[0] - 1) < 1e-12 && Math.abs(quench[1] - 1 / 3) < 1e-12);
  assert.deepEqual(walks, [1, 4, 12, 36, 100, 284, 780, 2172, 5916]);
  assert.ok(fluid.every((v, i) => Math.abs(v - 2 ** (-i)) < 1e-10));
});

test('Continuing from an accepted result only prepares an editable step with explicit pacing', async () => {
  const { dom, turns, panel, button, el } = fixture();
  try {
    const view = guided();
    view.guidance.notebook.items = [{ id: 8, kind: 'result', text: 'Justified bound', at: 7 }];
    panel.update(view);
    button('Notebook (1)').dispatch('click');
    button('Continue from result').dispatch('click');
    assert.equal(turns.length, 0);
    assert.match(el('[data-testid="solve-steer"]').value, /note #8/);
    const pace = el('[aria-label="Step size"]');
    pace.value = 'small';
    pace.dispatch('change');
    await el('form').dispatchAsync('submit');
    assert.equal(turns[0].step_size, 'small');
    assert.equal(turns[0].guided_action, 'step');
    view.guidance.notebook.oversize = true;
    panel.update(view);
    button('Second opinion').dispatch('click');
    assert.ok(el('[data-testid="solve-steer-send"]').disabled);
  } finally { dom.restore(); }
});

test('A benchmark with only Antigravity connected selects the native solver and captures the setup revision', async () => {
  const dom = makeStageDom();
  try {
    const host = document.createElement('div');
    const sent = [];
    const solver = { provider: 'antigravity', model: 'gemini-4-neon-medium' };
    const view = createSolveSetupView(host, {
      initial: { modelConnected: true, connectedModels: [{ ...solver, default: true }] },
      onSubmitSetup: async payload => {
        sent.push(payload);
        return { setup: { ...payload, revision: 1 } };
      },
    });
    const picker = host.querySelector('.solve-benchmarks');
    picker.querySelector('select').value = '0';
    picker.querySelector('button').dispatch('click');
    const run = host.querySelector('[data-testid="solve-run-btn"]');
    assert.equal(run.textContent, 'Compare approaches');
    assert.equal(run.disabled, false);
    await view.submitSetup();
    assert.equal(sent[0].work_together, true);
    assert.deepEqual(sent[0].roles.solver, solver);
    host.querySelector('[data-action="edit-setup"]').dispatch('click');
    view.applyView({ setup: { ...sent[0], revision: 2 } });
    await view.submitSetup();
    assert.equal(sent[1].expected_revision, 1);
    view.destroy();
  } finally { dom.restore(); }
});

test('Claude Code alone gives a preflight explanation before comparing a benchmark', () => {
  const dom = makeStageDom();
  try {
    const host = document.createElement('div');
    const view = createSolveSetupView(host, { initial: {
      modelConnected: true, connectedModels: [{ provider: 'claude-cli', model: 'sonnet' }],
    } });
    const picker = host.querySelector('.solve-benchmarks');
    picker.querySelector('select').value = '0';
    picker.querySelector('button').dispatch('click');
    assert.ok(host.querySelector('[data-testid="solve-run-btn"]').disabled);
    assert.match(host.querySelector('[data-testid="solve-models-provider-hint"]').textContent, /automatic Solve/);
    view.destroy();
  } finally { dom.restore(); }
});
