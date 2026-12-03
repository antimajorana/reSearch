// U1: the collapsed-bar "Re-run checks" button shows a busy state and then a result line.
// U2: a model-list load on a fresh Solve page updates only the model pickers and keeps the statement textarea node.
import assert from 'node:assert/strict';
import test from 'node:test';

import { createSolveSetupView } from '../assets/solve_setup.js';
import { formatRecheckSummary } from '../assets/solve_state.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const MODELS = [
  { provider: 'claude-cli', model: 'sonnet', label: 'Claude Code / sonnet' },
  { provider: 'chatgpt', model: 'gpt-6.2-sol', label: 'ChatGPT / gpt-6.2-sol' },
];
const SETUP = { revision: 1, statement: 'Compute $x^2$', task_kind: 'calculate', done: [] };
const flush = () => new Promise((r) => setTimeout(r, 0));

function deferred() {
  let resolve;
  const promise = new Promise((r) => { resolve = r; });
  return { promise, resolve };
}

test('U2: model-list load keeps the statement textarea node and updates the pickers in place', () => {
  const dom = makeStageDom();
  try {
    const host = dom.makeEl('div');
    const view = createSolveSetupView(host, {
      initial: { statement: 'Compute $x^', connectedModels: [], modelsLoaded: false, modelConnected: false },
    });
    const stmt = host.querySelector('[data-testid="solve-statement-input"]');
    const runBtn = host.querySelector('[data-testid="solve-run-btn"]');
    assert.ok(stmt && runBtn);
    assert.ok(host.querySelector('[data-testid="solve-no-model-banner"]'), 'no-model banner before load');

    view.applyView({ connected_models: MODELS, model_connected: true });

    assert.ok(host.querySelector('[data-testid="solve-statement-input"]') === stmt, 'statement textarea must be the same node');
    assert.ok(host.querySelector('[data-testid="solve-run-btn"]') === runBtn, 'Run button must not be rebuilt');
    assert.equal(stmt.value, 'Compute $x^');
    assert.ok(host.querySelector('[data-testid="solve-no-model-banner"]') === null, 'no-model banner removed in place');
    assert.equal(host.querySelectorAll('[data-testid="solve-solver-provider"]').length, 1, 'models block rendered once');
    assert.deepEqual(view.getState().connectedModels, MODELS);
    assert.equal(view.getState().modelsLoaded, true);

    // Losing every model brings the banner back, still without rebuilding the textarea.
    view.applyView({ connected_models: [], model_connected: false });
    assert.ok(host.querySelector('[data-testid="solve-statement-input"]') === stmt, 'textarea kept when models drop');
    assert.equal(host.querySelectorAll('[data-testid="solve-no-model-banner"]').length, 1);
  } finally {
    dom.restore();
  }
});

test('U1: Re-run checks shows a busy button and then a result line, surviving the view refresh', async () => {
  const dom = makeStageDom();
  try {
    const host = dom.makeEl('div');
    const pending = deferred();
    let view = null;
    let calls = 0;
    const viewAfter = { setup: SETUP, steps: [], connected_models: MODELS, model_connected: true };
    view = createSolveSetupView(host, {
      initial: { setup: SETUP, connectedModels: MODELS, modelsLoaded: true, modelConnected: true },
      onRecheck: async () => {
        calls += 1;
        const res = await pending.promise;
        view.applyView(viewAfter); // mode_stages refreshes the view before the handler resolves.
        return res;
      },
    });
    const btn = () => host.querySelector('[data-action="recheck"]');
    assert.equal(btn().textContent, 'Re-run checks');
    assert.equal(btn().disabled, false);

    btn().dispatch('click');
    await flush();
    assert.equal(btn().disabled, true, 'button disabled while re-running');
    assert.equal(btn().textContent, 'Re-running checks…');
    assert.equal(btn().getAttribute('aria-busy'), 'true');

    // An unrelated refresh mid-run (e.g. SSE) must not drop the busy state.
    view.applyView({ ...viewAfter, steps: [{ entry_id: 'e1', origin: 'setup', summary: 'x' }] });
    assert.equal(btn().disabled, true);
    btn().dispatch('click'); // ignored while busy
    await flush();
    assert.equal(calls, 1, 'second click while busy must not re-run checks');

    pending.resolve({ ok: true, changed: false, results: [{ changed: false }, { changed: false }] });
    await flush();
    await flush();
    assert.equal(btn().disabled, false);
    assert.equal(btn().textContent, 'Re-run checks');
    const notice = host.querySelector('[data-testid="solve-recheck-result"]');
    assert.ok(notice, 'result line shown');
    assert.equal(notice.textContent, 'Re-ran 2 checks: all matched recorded results.');
  } finally {
    dom.restore();
  }
});

test('U1: result summary wording for changed, single, failure, and empty responses', () => {
  assert.equal(
    formatRecheckSummary({ ok: true, changed: true, results: [{ changed: true }, { changed: false }, { changed: false }] }),
    'Re-ran 3 checks: 1 changed from recorded results.',
  );
  assert.equal(formatRecheckSummary({ ok: true, results: [{ changed: false }] }), 'Re-ran 1 check: all matched recorded results.');
  assert.equal(formatRecheckSummary({ ok: true, matched: false, changed: true }), 'Re-ran 1 check: 1 changed from recorded results.');
  assert.equal(
    formatRecheckSummary({ ok: false, error: 'no recorded checks found to re-run' }),
    'Re-run checks failed: no recorded checks found to re-run',
  );
  assert.equal(formatRecheckSummary(null), 'Re-ran checks.');
});
