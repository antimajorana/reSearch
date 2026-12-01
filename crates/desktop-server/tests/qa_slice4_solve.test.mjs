// Unit & mock-DOM regression tests for QA slice 4 (Solve flow, Setup/Steps/Why, Mode Stages & Remember-Lesson).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { createRememberThisCard } from '../assets/lesson_remember.js';
import { createModeStagesController } from '../assets/mode_stages.js';
import {
  navigateLessonOrigin,
  openSolveSessionSource,
  submitSolveStepCorrection,
} from '../assets/mode_stages_helpers.js';
import { createSolveSetupView, renderSafeMathPreview } from '../assets/solve_setup.js';
import { stripOuterTexEnvWrappers } from '../assets/solve_setup_fields.js';
import { createSolveWorkspace } from '../assets/solve_steps.js';
import { createSolveWhyPopover } from '../assets/solve_why.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ASSETS_DIR = path.resolve(HERE, '../assets');

async function flush() {
  await new Promise((r) => setTimeout(r, 10));
}

test('QA-43: step correction without connected model returns ok:false, keeps form open with draft, and never opens Remember card', async () => {
  const dom = makeStageDom();
  try {
    const noModelRes = await submitSolveStepCorrection({
      payload: { entryId: 'e-1', correctionText: 'Fix factor of 2' },
      currentView: { model_connected: false },
      deps: { isModelConnected: () => false },
      postAndRefresh: async () => { throw new Error('must not post without model'); },
      encSid: 's-qa43',
    });
    assert.deepEqual(noModelRes, {
      ok: false,
      error: 'Connect a model before requesting a correction.',
    });

    const posts = [];
    const stages = createModeStagesController({
      isModelConnected: () => false,
      solveOpts: { debounceMs: 0 },
      fetchJson: async (method, url, body) => {
        posts.push({ method, url, body });
        if (url === '/api/sessions/s-qa43/solve/view') {
          return {
            setup: { revision: 1, statement: 'Compute $x$', task_kind: 'calculate' },
            steps: [{
              entry_id: 'e-2',
              entry_type: 'derivation',
              origin: 'solver',
              summary: 'Integrate term',
              badge: { own: 'unchecked', effective: 'unchecked', label: 'Unchecked' },
            }],
            handles: [],
            checks: [],
            receipts: [],
            done: null,
            model_connected: false,
          };
        }
        return {};
      },
    });
    await stages.syncFromRail('s-qa43', [{ id: 's-qa43', mode: 'solve' }]);
    stages.getSolveWorkspace().openWhy('e-2');

    dom.solveStage.querySelector('[data-why-action="correct_step"]').dispatch('click');
    const input = dom.solveStage.querySelector('[data-testid="solve-correct-input"]');
    input.value = 'Missing factor of 1/2';
    input.dispatch('input');
    dom.solveStage.querySelector('[data-testid="solve-correct-form"]').dispatch('submit');
    await flush();

    assert.ok(dom.solveStage.querySelector('[data-testid="solve-correct-form"]'), 'correction form must stay open on error');
    assert.equal(dom.solveStage.querySelector('[data-testid="solve-correct-input"]').value, 'Missing factor of 1/2');
    assert.equal(dom.solveStage.querySelector('[data-testid="remember-lesson-card"]'), null, 'Remember card must not open on failure');
    assert.match(
      dom.solveStage.querySelector('.solve-error-banner')?.textContent || '',
      /Connect a model before requesting a correction\./,
    );
    assert.equal(posts.filter((p) => p.url.includes('/solve/continue')).length, 0);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('QA-48 frontend: attach-source inline form sends step entry_id alongside quote payload', () => {
  const dom = makeStageDom();
  try {
    const host = dom.makeEl('div');
    const calls = [];
    const pop = createSolveWhyPopover(host, {
      document: globalThis.document,
      sessionId: 's-qa48',
      step: {
        entry_id: 'e-7',
        entry_type: 'derivation',
        summary: 'Key identity',
        badge: { own: 'unchecked', effective: 'unchecked', label: 'Unchecked' },
      },
      view: { checks: [], receipts: [], handles: [] },
      onAttachSource: (_step, payload) => calls.push(payload),
    });

    host.querySelector('[data-why-action="attach_source"]').dispatch('click');
    const form = host.querySelector('[data-testid="solve-attach-source-form"]');
    form.querySelector('[name="source"]').value = 'src-paper-1';
    form.querySelector('[name="start_line"]').value = '14';
    form.querySelector('[name="end_line"]').value = '16';
    form.querySelector('[name="quote"]').value = 'Theorem 3 holds.';
    form.dispatch('submit');

    assert.equal(calls.length, 1);
    assert.equal(calls[0].entry_id, 'e-7');
    assert.equal(calls[0].source_id, 'src-paper-1');
    assert.equal(calls[0].start_line, 14);
    assert.equal(calls[0].end_line, 16);
    assert.equal(calls[0].quote, 'Theorem 3 holds.');
    pop.destroy();
  } finally {
    dom.restore();
  }
});

test('QA-49, 60, 61, 63, 07: mode_stages wires onRecheck, onOpenSource, single Artifacts tab, lesson origin navigation, and fileAndRefresh', async () => {
  const dom = makeStageDom();
  const prevRail = globalThis.__reSearchSessionRail;
  try {
    const requests = [];
    const openedSources = [];
    const selectedIds = [];
    const filedIds = [];

    const viewData = {
      setup: { revision: 1, statement: 'Test $x$', task_kind: 'calculate' },
      steps: [{
        entry_id: 'e-1',
        entry_type: 'reference_lookup',
        origin: 'solver',
        summary: 'Quoted lemma',
        source_ref: { source_id: 'src-9', path: 'src-9/main.tex', start_line: 4, end_line: 6, quote: 'Lemma 1' },
        badge: { own: 'cited', effective: 'cited', label: 'Found' },
      }],
      handles: [],
      checks: [],
      receipts: [],
      artifacts: [{ artifact_id: 'art-1', name: 'table.csv', mime: 'text/csv', bytes: 64 }],
      done: null,
      model_connected: false,
      lessons_supplied: {
        count: 1,
        disclosure: 'used 1 of your notes',
        records: [{
          run_id: 'r-1',
          notes: [{ id: 'l-1', text: 'Check sign', scope_label: 'solve', from: { session_id: 'sess-origin-42', mode: 'solve', id: 'e-3' } }],
        }],
      },
    };

    const stages = createModeStagesController({
      isModelConnected: () => false,
      solveOpts: { debounceMs: 0 },
      openSessionSource: (sid, srcId, p, anchor) => {
        openedSources.push({ sid, srcId, p, anchor });
        return true;
      },
      fetchJson: async (method, url, body) => {
        requests.push({ method, url, body });
        if (url === '/api/sessions/s-wire/solve/view') return viewData;
        if (url === '/api/sessions/s-wire/solve/recheck') return { ok: true, view: viewData };
        if (method === 'POST' && url === '/api/sessions') return { id: 's-new-solve', mode: 'solve', title: 'New Solve' };
        if (url === '/api/sessions/s-new-solve/solve/view') return { setup: null, steps: [], done: null, model_connected: false };
        return {};
      },
    });

    globalThis.__reSearchSessionRail = {
      selectById: (id) => selectedIds.push(id),
      fileAndRefresh: async (id) => { filedIds.push(id); },
      upsertSession: async () => false,
    };

    await stages.syncFromRail('s-wire', [{ id: 's-wire', mode: 'solve' }]);

    // QA-49: Collapsed setup bar Re-run checks posts /solve/recheck.
    dom.solveStage.querySelector('[data-action="recheck"]').dispatch('click');
    await flush();
    assert.ok(requests.some((r) => r.method === 'POST' && r.url === '/api/sessions/s-wire/solve/recheck'));

    // QA-60: Quote chip opens Source Reader via onOpenSource.
    const chip = dom.solveStage.querySelector('.ui-quote-chip');
    const openBtn = chip?.querySelector('button');
    assert.ok(openBtn, 'quote chip open button should be present');
    openBtn.dispatch('click');
    await flush();
    assert.equal(openedSources.length, 1);
    assert.equal(openedSources[0].sid, 's-wire');
    assert.equal(openedSources[0].srcId, 'src-9');
    assert.equal(openedSources[0].p, 'src-9/main.tex');

    // QA-61: No duplicate artifacts outside Artifacts side tab.
    assert.equal(dom.solveStage.querySelectorAll('.solve-artifacts-section').length, 0);
    stages.getSolveWorkspace().selectTab('artifacts');
    await flush();
    assert.equal(dom.solveStage.querySelectorAll('.solve-artifacts-section').length, 1);
    assert.ok(stages.getSolveArtifacts());

    // QA-63: Used-lessons origin link navigates via __reSearchSessionRail.selectById and DOM fallback.
    dom.solveStage.querySelector('[data-testid="used-lessons-pill"]').dispatch('click');
    dom.solveStage.querySelector('[data-testid="used-lesson-origin"]').dispatch('click');
    assert.deepEqual(selectedIds, ['sess-origin-42']);

    // Verify DOM fallback when selectById is unavailable.
    globalThis.__reSearchSessionRail = {};
    let fallbackClicked = false;
    const fakeRailBtn = dom.makeEl('button');
    fakeRailBtn.setAttribute('data-session-id', 'sess-fallback-9');
    fakeRailBtn.click = () => { fallbackClicked = true; };
    const fallbackDoc = {
      querySelector: (sel) => (sel === '[data-session-id="sess-fallback-9"]' ? fakeRailBtn : null),
    };
    assert.equal(navigateLessonOrigin({ session: 'sess-fallback-9' }, {}, fallbackDoc), true);
    assert.equal(fallbackClicked, true);

    // Verify openSolveSessionSource helper guards empty target cleanly.
    assert.equal(await openSolveSessionSource('s-wire', null), false);

    // QA-07: openNewSolveSession & openExploreCreated invoke fileAndRefresh(id).
    globalThis.__reSearchSessionRail = {
      fileAndRefresh: async (id) => { filedIds.push(id); },
      upsertSession: async () => false,
    };
    await stages.openNewSolveSession();
    await stages.openExploreCreated({
      id: 's-new-explore',
      title: 'New Explore',
      idea: { topic: 'Gauge anomalies', hypotheses: [] },
    });
    assert.deepEqual(filedIds, ['s-new-solve', 's-new-explore']);
  } finally {
    globalThis.__reSearchSessionRail = prevRail;
    dom.restore();
  }
});

test('QA-50, 54, 55: Dimensions 4-column grid, Remember card ARIA labels, and token-only .remember-* CSS', () => {
  const dom = makeStageDom();
  try {
    // QA-50: Dimensions row uses .solve-table-row--dims.
    const host = dom.makeEl('div');
    createSolveSetupView(host, {
      initial: { dimensions: { m: { mass: '1' } } },
    });
    const dimsTable = host.querySelector('[data-testid="solve-dimensions-table"]');
    const dimRow = dimsTable?.querySelector('.solve-table-row');
    assert.ok(dimRow, 'dimensions row should exist');
    assert.ok(dimRow.className.includes('solve-table-row--dims'), 'dimensions row must carry .solve-table-row--dims');

    const solveCss = fs.readFileSync(path.join(ASSETS_DIR, 'solve.css'), 'utf8');
    assert.match(
      solveCss,
      /\.solve-table-row--dims\s*\{[^}]*grid-template-columns:\s*minmax\(70px,\s*1fr\)\s+minmax\(90px,\s*1fr\)\s+minmax\(70px,\s*0\.8fr\)\s+auto;/,
    );

    // QA-54: Remember card inputs/selects have explicit aria-label and <label for>.
    const card = createRememberThisCard(globalThis.document, {
      from: { session: 's-1', mode: 'solve', id: 'e-1' },
      field: 'qft',
      userWords: 'Check symmetry factor',
    });
    const ta = card.element.querySelector('[data-testid="remember-text-input"]');
    const sel = card.element.querySelector('[data-testid="remember-scope-select"]');
    const fld = card.element.querySelector('[data-testid="remember-field-input"]');
    const lbl = card.element.querySelector('.remember-scope-label');
    assert.ok((ta.getAttribute('aria-label') || '').trim().length > 0, 'remember-text-input must have aria-label');
    assert.ok((sel.getAttribute('aria-label') || '').trim().length > 0, 'remember-scope-select must have aria-label');
    assert.ok((fld.getAttribute('aria-label') || '').trim().length > 0, 'remember-field-input must have aria-label');
    assert.ok(sel.getAttribute('id'), 'remember-scope-select must have id');
    assert.equal(lbl.getAttribute('for'), sel.getAttribute('id'), 'Scope label must reference remember-scope-select id');

    // QA-55: components.css defines .remember-* rules using valid tokens.css variables only.
    const compCss = fs.readFileSync(path.join(ASSETS_DIR, 'components.css'), 'utf8');
    const tokensCss = fs.readFileSync(path.join(ASSETS_DIR, 'tokens.css'), 'utf8');
    for (const selName of [
      '.remember-lesson-card', '.remember-textarea', '.remember-scope-select',
      '.remember-field-input', '.remember-actions', '.remember-lesson-card input[type="checkbox"]',
    ]) {
      assert.ok(compCss.includes(selName), `components.css must style ${selName}`);
    }
    const remBlock = compCss.slice(compCss.indexOf('.remember-lesson-card'));
    for (const m of remBlock.matchAll(/var\((--[a-z0-9-]+)\b/g)) {
      assert.ok(tokensCss.includes(m[1]), `.remember-* CSS references unknown token ${m[1]}`);
    }
    assert.match(remBlock, /min-height:\s*(?:2[89]|[3-9]\d)px/);
  } finally {
    dom.restore();
  }
});

test('QA-57 frontend: renderSafeMathPreview strips outer non-math LaTeX environment wrappers while preserving math envs', () => {
  const dom = makeStageDom();
  try {
    const wrapped = '\\begin{theorem}[Gauss]\\label{thm:gauss}\nFor $a > 0$, $\\int e^{-ax^2}dx = \\sqrt{\\pi/a}$.\n\\end{theorem}';
    const unwrapped = stripOuterTexEnvWrappers(wrapped);
    assert.equal(unwrapped, 'For $a > 0$, $\\int e^{-ax^2}dx = \\sqrt{\\pi/a}$.');

    const nested = '\\begin{document}\n\\begin{lemma}\\label{l1}[Bound]\nShow $x^2 \\ge 0$.\n\\end{lemma}\n\\end{document}';
    assert.equal(stripOuterTexEnvWrappers(nested), 'Show $x^2 \\ge 0$.');

    const mathEnv = '\\begin{equation}\nE = mc^2\n\\end{equation}';
    assert.equal(stripOuterTexEnvWrappers(mathEnv), mathEnv);

    const consecutive = '\\begin{theorem}A\\end{theorem}\n\\begin{theorem}B\\end{theorem}';
    assert.equal(stripOuterTexEnvWrappers(consecutive), consecutive);

    const preview = dom.makeEl('div');
    renderSafeMathPreview(preview, wrapped, null);
    assert.ok(!preview.textContent.includes('\\begin{theorem}'));
    assert.ok(!preview.textContent.includes('\\label{thm:gauss}'));
    assert.ok(!preview.textContent.includes('\\end{theorem}'));
    assert.ok(preview.textContent.includes('For '));
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('QA-62 & QA-64 frontend: renderCollapsed filters to Given/setup steps only; write-up bar disables cleanly until final target exists', () => {
  const dom = makeStageDom();
  try {
    // QA-62: renderCollapsed shows ONLY Given/setup steps, never solver derivation steps.
    const setupHost = dom.makeEl('div');
    const setupView = createSolveSetupView(setupHost, {});
    setupView.applyView({
      setup: { revision: 1, statement: 'Compute $x$', task_kind: 'calculate' },
      steps: [
        { entry_id: 'e-1', entry_type: 'assumption', origin: 'setup', summary: 'Setup conventions', badge: { own: 'given', effective: 'given', label: 'Given' } },
        { entry_id: 'e-2', entry_type: 'derivation', origin: 'solver', summary: 'Model step must not duplicate', badge: { own: 'verified', effective: 'verified', label: 'Verified' } },
        { entry_id: 'e-3', entry_type: 'final_answer', origin: 'solver', summary: 'Model final answer', badge: { own: 'verified', effective: 'verified', label: 'Verified' } },
      ],
    });
    const givenList = setupHost.querySelector('[data-testid="solve-given-steps"]');
    assert.ok(givenList);
    assert.equal(givenList.querySelectorAll('.solve-given-card').length, 1);
    assert.ok(givenList.textContent.includes('Setup conventions'));
    assert.ok(!givenList.textContent.includes('Model step must not duplicate'));
    assert.ok(!givenList.textContent.includes('Model final answer'));

    // QA-64: Export bar stays mounted with steps, disabled until final_answer / result / done.
    const wsHost = dom.makeEl('div');
    const ws = createSolveWorkspace(wsHost, {
      steps: [{ entry_id: 'e-1', entry_type: 'assumption', origin: 'setup', summary: 'Given', badge: { own: 'given', effective: 'given', label: 'Given' } }],
      done: null,
    }, { document: globalThis.document, sessionId: 's-qa64' });

    const exportBox = wsHost.querySelector('[data-testid="solve-result-export"]');
    assert.ok(exportBox, 'solve-result-export must stay mounted when steps exist');
    assert.ok(exportBox.querySelector('[data-testid="writeup-btn-bar"]'));
    assert.equal(exportBox.querySelector('[data-action="download-writeup"]').disabled, true);
    const note = exportBox.querySelector('[data-testid="solve-writeup-unavailable-note"]');
    assert.ok(note, 'plain-language helper note must appear when no final answer exists');
    assert.ok(!note.textContent.includes('solve.done'));

    ws.update({
      steps: [
        { entry_id: 'e-1', entry_type: 'assumption', origin: 'setup', summary: 'Given', badge: { own: 'given', effective: 'given', label: 'Given' } },
        { entry_id: 'e-2', entry_type: 'final_answer', origin: 'solver', summary: 'Final', badge: { own: 'verified', effective: 'verified', label: 'Verified' } },
      ],
      done: null,
    });
    assert.equal(wsHost.querySelector('[data-action="download-writeup"]').disabled, false);
    assert.equal(wsHost.querySelector('[data-testid="solve-writeup-unavailable-note"]'), null);
    ws.destroy();
  } finally {
    dom.restore();
  }
});
