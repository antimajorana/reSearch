// Regression tests for Solve unverified-draft & actionable stop-cause UI rendering,
// Edit-setup action wiring on budget exhaustion, R22 honesty, XSS safety, and run_bar wording.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { createModeStagesController } from '../assets/mode_stages.js';
import { formatRunStateLabel } from '../assets/run_bar.js';
import { renderSolveUnverifiedDraft } from '../assets/solve_draft.js';
import { createSolveWorkspace } from '../assets/solve_steps.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(here, '..', 'assets');

function sampleReproView() {
  return {
    setup: {
      revision: 1,
      statement: 'Prove the conjectured dispersion bound.',
      task_kind: 'prove',
      target: { description: 'Structured proof', form: 'proof' },
      done: [{ id: 'final_result_tier', kind: 'final_tier_at_least', params: { tier: 'verified' } }],
      conventions: '',
      symbols: [],
      dimensions: {},
      assumptions: [],
      roles: { solver: { provider: 'antigravity', model: 'gemini-4-neon-medium' }, verifier: { provider: '', model: '' } },
      budgets: { max_model_calls: 60, max_wall_minutes: 30, max_model_calls_per_leg: 48, max_review_loops: 6, max_gate_bounces: 3 },
    },
    steps: [],
    handles: [],
    checks: [],
    receipts: [],
    done: null,
    result_sheet: { done: false, status: 'not_done', status_line: 'Not done' },
    run_state: {
      state: 'paused',
      reason: 'gate_bounces',
      running: false,
      model_calls_used: 60,
      model_calls_max: 60,
      open_items: [{ kind: 'gate_bounces', count: 3, limit: 3 }],
    },
    unverified_draft: {
      status_label: 'Unverified draft',
      notice: 'Model prose below has not been recorded as proof steps or checked by the host.',
      running: false,
      stop_cause: {
        code: 'budget_and_gate_bounces',
        headline: 'Paused: run budget reached (60 of 60 model calls), followed by repeated blocked tool calls (G5)',
        detail: 'G4: model call budget reached (60 / 60); pause required (`budget`)',
        next_action: 'Review the unverified draft below. Raise the full budget cap in Edit setup (Options), then click Continue to record steps into the proof graph.',
        can_raise_budget: true,
        gates: ['G4', 'G5'],
      },
      activity: {
        arxiv_search: 71,
        literature_search: 23,
        sympy_eval: 6,
        solver_steps: 0,
        summary: '71 arxiv_search · 23 literature_search · 6 sympy_eval · 0 recorded proof steps',
      },
      replies: [
        {
          leg: 2,
          seq: 240,
          source: 'cli.result',
          chars: 1707,
          text: 'Leg 2 progress summary <script>alert(1)</script> narrowing regime.',
          truncated: false,
        },
        {
          leg: 1,
          seq: 150,
          source: 'cli.result',
          chars: 4036,
          text: 'Leg 1 proof roadmap via Bogoliubov transform.',
          truncated: false,
        },
      ],
      omitted_replies: 0,
    },
    model_connected: true,
  };
}

test('solve_draft.js has zero innerHTML and run_bar labels gate_bounces accurately', () => {
  const raw = fs.readFileSync(path.join(assetsDir, 'solve_draft.js'), 'utf8');
  const codeOnly = raw.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  assert.ok(!/\b(innerHTML|outerHTML|insertAdjacentHTML)\b/.test(codeOnly));
  assert.equal(
    formatRunStateLabel({ state: 'paused', reason: 'gate_bounces' }),
    'Paused: repeated blocked tool calls',
  );
});

test('historical/reloaded Antigravity repro renders both drafts, actionable stop cause, and Edit setup action', async () => {
  const dom = makeStageDom();
  const view = sampleReproView();
  const stages = createModeStagesController({
    isModelConnected: () => true,
    listConnectedModels: () => [{ provider: 'antigravity', model: 'gemini-4-neon-medium', label: 'Antigravity' }],
    solveOpts: { debounceMs: 0 },
    fetchJson: async (method, url) => {
      if (method === 'GET' && url.endsWith('/solve/view')) return view;
      if (method === 'GET' && url.endsWith('/handoffs')) return { handoffs: [] };
      throw new Error(`Unexpected: ${method} ${url}`);
    },
  });
  try {
    await stages.syncFromRail('s-repro', [{ id: 's-repro', mode: 'solve' }]);
    const draftCard = dom.solveStage.querySelector('[data-testid="solve-unverified-draft"]');
    assert.ok(draftCard, 'unverified draft card must render instead of an empty result');
    assert.equal(draftCard.getAttribute('data-stop-code'), 'budget_and_gate_bounces');

    const stopBox = draftCard.querySelector('[data-testid="solve-stop-cause"]');
    assert.ok(stopBox?.textContent.includes('60 of 60 model calls'), stopBox?.textContent);
    const act = draftCard.querySelector('[data-testid="solve-draft-activity"]');
    assert.ok(act?.textContent.includes('71 arxiv_search'), act?.textContent);
    assert.ok(act?.textContent.includes('0 recorded proof steps'), act?.textContent);

    // Both Leg 2 (primary) and Leg 1 (earlier roadmap) are visible; hostile HTML is text-only.
    const primary = draftCard.querySelector('[data-testid="solve-draft-reply"]');
    assert.ok(primary?.textContent.includes('Leg 2 progress summary'), primary?.textContent);
    assert.ok(primary?.textContent.includes('<script>alert(1)</script>'), primary?.textContent);
    const earlier = draftCard.querySelector('[data-testid="solve-draft-earlier"]');
    assert.ok(earlier?.textContent.includes('Leg 1 proof roadmap via Bogoliubov transform'), earlier?.textContent);
    assert.equal(earlier?.getAttribute('open'), '');

    // R22 honesty on chrome (notice + stop cause + badge must not claim bare "Verified" or "Proved").
    const noticeText = draftCard.querySelector('[data-testid="solve-draft-notice"]')?.textContent || '';
    assert.ok(!/\b(verified|proved)\b/i.test(noticeText), noticeText);
    assert.ok(!/\b(verified|proved)\b/i.test(stopBox?.textContent || ''), stopBox?.textContent);

    // Clicking "Edit setup" inside the stop cause opens the setup revision card.
    const editSetupInCollapsed = dom.solveStage.querySelector('[data-action="edit-setup"]');
    editSetupInCollapsed.click = () => editSetupInCollapsed.dispatch('click');
    const draftEditBtn = draftCard.querySelector('[data-action="draft-edit-setup"]');
    assert.ok(draftEditBtn, 'budget-exhausted stop cause must offer Edit setup');
    draftEditBtn.dispatch('click');
    assert.equal(stages.getSolveView().getState().phase, 'revising');
  } finally {
    dom.restore();
  }
});

test('finished run renders Result Sheet without competing unverified draft card', () => {
  const dom = makeStageDom();
  try {
    const view = sampleReproView();
    view.done = {
      final_entry_id: 'e-1',
      status: 'finished',
      criteria: [{ id: 'final_result_tier', met: true }],
      rests_on: { given: [], cited: [], assumed_by_model: [], weakest: [] },
      summary_markdown: 'Final durable answer.',
    };
    view.result_sheet = { done: true, status: 'finished', status_line: 'Done', criteria: [{ id: 'final_result_tier', met: true }] };
    view.steps = [{ entry_id: 'e-1', entry_type: 'final_answer', summary: 'Answer', badge: { own: 'verified', effective: 'verified', label: 'Verified' } }];

    const host = dom.makeEl('div');
    const ws = createSolveWorkspace(host, view, { document: globalThis.document, katex: null });
    assert.ok(host.querySelector('[data-testid="solve-result-sheet"]'));
    assert.equal(host.querySelector('[data-testid="solve-unverified-draft"]'), null);
    assert.equal(renderSolveUnverifiedDraft(globalThis.document, null), null);
    ws.destroy();
  } finally {
    dom.restore();
  }
});
