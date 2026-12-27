import assert from 'node:assert/strict';
import test from 'node:test';
import { createSolveDiscussion } from '../assets/solve_discussion.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const view = {
  setup: { revision: 1 }, model_connected: true,
  solver_replies: [{ seq: 4, text: 'My answer.' }],
  run_state: { state: 'paused', model_calls_used: 1, model_calls_max: 2 },
};

test('Solve follow-up survives polling and rejected sends, then clears only on acceptance', async () => {
  const dom = makeStageDom();
  try {
    const calls = [], drafts = new Map();
    const discussion = createSolveDiscussion(document, {
      sessionId: 's-1', followUpDrafts: drafts,
      onContinue: async (payload) => {
        calls.push(payload);
        return calls.length === 1 ? { ok: false, error: 'Could not start the solver' } : { ok: true };
      },
    });
    const panel = discussion.element;
    discussion.update(view);
    const form = panel.querySelector('form');
    const input = panel.querySelector('textarea');
    const ask = panel.querySelector('[data-testid="solve-ask"]');
    assert.ok(ask.disabled);
    input.value = 'Show the substitution';
    input.dispatch('input');
    assert.equal(drafts.get('s-1'), input.value);
    for (const change of [
      { model_connected: false }, { run_state: { state: 'running' } },
      { run_state: { state: 'waiting' } }, { run_state: { model_calls_used: 2, model_calls_max: 2 } },
    ]) {
      discussion.update({ ...view, ...change });
      assert.equal(panel.querySelector('textarea'), input);
      assert.ok(ask.disabled);
      await form.dispatchAsync('submit');
      assert.equal(calls.length, 0);
    }
    assert.match(panel.textContent, /Raise the total model call limit/);
    discussion.update(view);
    assert.ok(!ask.disabled);
    await form.dispatchAsync('submit');
    assert.match(panel.textContent, /Could not start the solver/);
    assert.equal(input.value, 'Show the substitution');
    await Promise.all([form.dispatchAsync('submit'), form.dispatchAsync('submit')]);
    assert.deepEqual(calls, Array(2).fill({ note: 'Show the substitution', follow_up: true }));
    assert.equal(input.value, '');
    assert.ok(!drafts.has('s-1'));
  } finally { dom.restore(); }
});

test('Solve distinguishes a missing answer, refusal and extra comments on a finished result', () => {
  const dom = makeStageDom();
  try {
    const { element, update } = createSolveDiscussion(document, {});
    update({ setup: null });
    assert.ok(element.hidden);
    update({ ...view, solver_replies: [] });
    assert.match(element.textContent, /without a written answer/);
    update({ ...view, solver_replies: [{ seq: 1, text: 'Declined.', refusal: true }] });
    assert.match(element.textContent, /Solver declined/);
    update({ ...view, done: { status: 'finished' } });
    assert.match(element.textContent, /Solver notes/);
    assert.equal(element.querySelector('.solve-response'), null);
    update({ ...view, done: { status: 'finished' },
      solver_replies: [{ seq: 7, text: 'The constants cancel.', question: 'Where did C go?' }] });
    assert.match(element.textContent, /Where did C go/);
    assert.match(element.textContent, /Not independently checked/);
    assert.match(element.textContent, /The constants cancel/);
  } finally { dom.restore(); }
});
