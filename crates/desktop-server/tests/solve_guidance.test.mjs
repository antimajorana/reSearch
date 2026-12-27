import assert from 'node:assert/strict';
import test from 'node:test';
import { createSolveDiscussion } from '../assets/solve_discussion.js';
import { approachTitles } from '../assets/solve_guidance.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const approaches = '### 1. Complete the square\nDetails.\n### 2. Use symmetry\nMore details.';
const view = {
  setup: { statement: 'Find the minimum', work_together: true },
  guidance: { approaches_seq: 4, last_seq: 4, step_count: 0 },
  solver_replies: [{ seq: 4, text: approaches, guided_action: 'approaches' }],
  run_state: { state: 'paused', model_calls_used: 1, model_calls_max: 24 },
  model_connected: true,
};

test('Method shortcuts accept labeled headings or lists and stay optional', () => {
  assert.deepEqual(approachTitles(approaches), ['Complete the square', 'Use symmetry']);
  assert.deepEqual(approachTitles('**Approach 1: Expansion**\n2) Roots — another route'), ['Expansion', 'Roots']);
  assert.deepEqual(approachTitles('Try a substitution.'), []);
  assert.deepEqual(approachTitles('1. Only one option'), []);
});

test('The researcher can override a choice, pause, edit, and retry without an extra submission', async () => {
  const dom = makeStageDom();
  try {
    const calls = [], drafts = new Map();
    const opts = {
      sessionId: 'guide-test', guidanceDrafts: drafts,
      onContinue: async (request) => {
        calls.push(request);
        return calls.length === 1 ? { ok: false, error: 'Offline' } : { ok: true };
      },
    };
    const panel = createSolveDiscussion(document, opts);
    panel.update(view);
    const form = panel.element.querySelector('form');
    const input = form.querySelector('textarea');
    const send = form.querySelector('[data-testid="solve-steer-send"]');
    assert.ok(send.disabled);
    await form.dispatchAsync('submit');
    const routes = form.querySelector('.solve-guidance-choices').children;
    routes[1].dispatch('click');
    assert.match(input.value, /Use symmetry/);
    assert.ok(!send.disabled);
    input.value = 'Use induction instead.';
    input.dispatch('input');
    assert.ok(routes[0].disabled);
    routes[0].dispatch('click');
    assert.equal(input.value, 'Use induction instead.');
    for (const change of [{ run_state: { running: true } }, { model_connected: false },
      { run_state: { model_calls_max: 1, model_calls_used: 1 } }]) {
      panel.update({ ...view, ...change });
      assert.ok(send.disabled);
      await form.dispatchAsync('submit');
    }
    assert.equal(calls.length, 0);
    panel.update(view);
    await form.dispatchAsync('submit');
    assert.match(panel.element.textContent, /Offline/);
    assert.equal(input.value, 'Use induction instead.');
    await Promise.all([form.dispatchAsync('submit'), form.dispatchAsync('submit')]);
    assert.deepEqual(calls, Array(2).fill({ note: 'Use induction instead.', guided_action: 'step', reply_to: 4 }));
    assert.equal(drafts.size, 0);
    assert.equal(input.value, '');
    assert.ok(send.disabled);
  } finally { dom.restore(); }
});

test('A revised problem starts with a comparison and never inherits an unrelated draft', () => {
  const dom = makeStageDom();
  try {
    const panel = createSolveDiscussion(document, { onContinue: () => {}, sessionId: 'revision' });
    panel.update(view);
    const input = panel.element.querySelector('textarea');
    input.value = 'Keep the variables positive';
    input.dispatch('input');
    panel.update({ ...view, setup: { ...view.setup, statement: 'A new problem' }, guidance: {}, solver_replies: [] });
    assert.equal(input.value, '');
    assert.equal(panel.element.querySelector('[data-testid="solve-steer-send"]').textContent, 'Compare approaches');
    assert.ok(panel.element.querySelector('.solve-follow-prompts').hidden);
  } finally { dom.restore(); }
});

test('A retry can start before the previous failure disappears from the ledger', async () => {
  const dom = makeStageDom();
  try {
    const failed = { ...view, solver_replies: [], guidance: {
      failure: 'Truncated response', pending_action: 'approaches', pending_note: 'Use only continuity.',
    } };
    const inFlight = { ...failed, run_state: { running: true } };
    const panel = createSolveDiscussion(document, {
      sessionId: 'retry',
      onContinue: async () => {
        panel.update(inFlight);
        return { ok: true, view: inFlight };
      },
    });
    const attempt = async () => {
      panel.update(failed);
      const input = panel.element.querySelector('textarea');
      assert.equal(input.value, 'Use only continuity.');
      await panel.element.querySelector('form').dispatchAsync('submit');
      assert.equal(input.value, '');
      assert.ok(panel.element.querySelector('[role="alert"]').hidden);
    };
    await attempt();
    await attempt();
    panel.update(view);
    const choice = panel.element.querySelector('.solve-guidance-choices').children[0];
    assert.ok(!choice.disabled);
    assert.equal(panel.element.querySelector('[data-testid="solve-steer-send"]').textContent, 'Take first step');
  } finally { dom.restore(); }
});
