// F22: the sidebar "Run" badge must follow Solve legs that never pass the composer
// (Continue, Retry, setup auto-continue, CLI repair rounds).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { createModeStagesController } from '../assets/mode_stages.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(__dirname, '../assets');

test('Solve auto-continue reports the running leg to the session rail', async () => {
  const dom = makeStageDom();
  const prevRail = globalThis.__reSearchSessionRail;
  const railCalls = [];
  globalThis.__reSearchSessionRail = { setRunning: (id, running) => railCalls.push([id, running]) };
  try {
    const stages = createModeStagesController({
      isModelConnected: () => true,
      listConnectedModels: () => ({
        providers: [{ id: 'chatgpt', label: 'ChatGPT', route: 'api', models: [{ id: 'gpt-6.2-sol', label: 'gpt-6.2-sol' }] }],
      }),
      solveOpts: { debounceMs: 0 },
      fetchJson: async (method, url, body) => {
        if (method === 'GET' && url.endsWith('/solve/view')) {
          return { setup: null, steps: [], handles: [], checks: [], receipts: [], model_connected: true };
        }
        if (method === 'POST' && url.endsWith('/solve/prefill')) return { prefill: { task_kind: 'calculate' }, model_connected: true };
        if (method === 'POST' && url.endsWith('/solve/setup')) {
          return { setup: { ...body, revision: 1 }, view: { setup: { ...body, revision: 1 }, steps: [], model_connected: true } };
        }
        if (method === 'POST' && url.endsWith('/solve/continue')) {
          return {
            ok: true,
            view: { setup: { statement: 'Compute x^2', revision: 1 }, steps: [], run_state: { state: 'running', running: true }, model_connected: true },
          };
        }
        throw new Error(`Unexpected URL: ${method} ${url}`);
      },
    });
    await stages.syncFromRail('s-rail-run', [{ id: 's-rail-run', mode: 'solve' }]);
    const stmt = dom.solveStage.querySelector('[data-testid="solve-statement-input"]');
    stmt.value = 'Compute $x^2$ at $x = 2$.';
    stmt.dispatch('input');
    await stages.getSolveView().submitSetup();
    assert.ok(
      railCalls.some(([id, running]) => id === 's-rail-run' && running === true),
      `rail must be told the Solve leg is running, got ${JSON.stringify(railCalls)}`,
    );
  } finally {
    if (prevRail === undefined) delete globalThis.__reSearchSessionRail;
    else globalThis.__reSearchSessionRail = prevRail;
    dom.restore();
  }
});

test('app.js exposes setRunning on the session rail bridge and re-arms the rail poll', () => {
  const appSrc = fs.readFileSync(path.join(assetsDir, 'app.js'), 'utf8');
  assert.match(appSrc, /setRunning: \(id, running\) => \{[\s\S]*?reconcileRunning\(state\.sessions, id, running\)[\s\S]*?setTimeout\(refreshSessionList, 5000\)/);
});

async function loadAppSseWithSpies({ onRefreshInvestigation }) {
  globalThis.__sseSpy = { onRefreshInvestigation, listeners: new Map() };
  const stub = (exportsObj) => `data:text/javascript;base64,${Buffer.from(exportsObj).toString('base64')}`;
  const noop = () => {};
  const map = {
    '/assets/api.js': stub(`
      export const getSession = async (id) => ({ id, mode: 'investigation', messages: [], stats: {} });
      export const openSessionEvents = (id, handlers) => {
        globalThis.__sseSpy.listeners = handlers;
        return { close() {}, addEventListener() {} };
      };
    `),
    '/assets/investigation.js': stub(`
      export function initInvestigation() {}
      export function showInvestigationSession() {}
      export function refreshInvestigation(id) { globalThis.__sseSpy.onRefreshInvestigation(id); }
    `),
    '/assets/math.js': stub('export function renderMathTextInto() {}'),
    '/assets/stream.js': stub(`
      export function appendAssistantMessage() {}
      export function appendWarningLine() {}
      export function finalizeLiveAssistant() {}
      export function finalizeLiveOnError() {}
      export function finalizeLiveThinking() {}
      export function handleRoundReset() {}
      export function handleTextDelta() {}
      export function handleThinkingDelta() {}
      export function handleToolTrace() {}
      export function refreshEmptyHeroIfVisible() {}
      export function renderApprovalCard() {}
      export function renderSessionStream() {}
      export function resetLiveTurnState() {}
      export function resolveApprovalCard() {}
      export function setStreamStatus() {}
    `),
    '/assets/composer.js': stub('export function getComposerOptions() {} export function reuseComposerPrompt() {} export function setComposerBusy() {} export function setComposerPrompt() {} export function setComposerRoute() {}'),
    '/assets/model_picker.js': stub('export function applySession() {} export function getModelChoice() {} export function initModelPicker() {} export async function loadModels() {} export function noModelReason() {} export function setComposerEffort() {}'),
    '/assets/connect.js': stub('export function initConnect() {} export function openConnect() {}'),
    '/assets/effort_picker.js': stub('export function initEffortPicker() {} export function setAllowedEfforts() {} export function setReasoningEffort() {}'),
    '/assets/guide.js': stub('export function renderGuide() {}'),
    '/assets/subagents.js': stub('export function initSubagents() {} export async function loadSubagents() {}'),
    '/assets/canvas_latex.js': stub('export function initLatexCanvas() {} export async function refreshWorkspaceFiles() {}'),
    '/assets/canvas_dag.js': stub('export function initDagCanvas() {} export async function refreshDag() {}'),
    '/assets/canvas_sources.js': stub('export function askInExplain() {} export function initSourcesAndSidetalk() {} export async function loadSessionSources() {} export async function openSessionSource() {}'),
    '/assets/projects.js': stub('export function promoteProjectStep() {}'),
    '/assets/project_library.js': stub('export function addSessionSourceToLibrary() {}'),
    '/assets/hitl.js': stub('export function appendSteerBadge() {} export function renderCheckpointCard() {} export function resolveCheckpointCard() {}'),
    '/assets/workbench.js': stub('export function finishLivePipeline() {} export async function refreshConnectionBadge() {} export async function refreshConventionsState() {} export function setDrawerOpen() {} export function setRigorPreset() {} export function updateCanvasTabCounts() {} export function updatePipelineFromEvent() {}'),
    '/assets/session_rail.js': stub('export function formatBuiltinToolWarning() {} export function renderSessionGrantsPill() {} export function showToast() {}'),
  };
  let src = fs.readFileSync(path.join(assetsDir, 'app_sse.js'), 'utf8');
  for (const [k, v] of Object.entries(map)) {
    src = src.replaceAll(`'${k}'`, JSON.stringify(v));
  }
  return import(`data:text/javascript;base64,${Buffer.from(src).toString('base64')}`);
}

test('SSE session.start / session.resume mark the rail row running without fetching the list', async () => {
  const { connectSessionSse } = await loadAppSseWithSpies({ onRefreshInvestigation: () => {} });
  const railCalls = [];
  const prevRail = globalThis.__reSearchSessionRail;
  globalThis.__reSearchSessionRail = { setRunning: (sid, running) => railCalls.push([sid, running]) };
  let currentEs = null;
  let refreshes = 0;
  connectSessionSse({
    closeSse() {},
    getSelection: () => 1,
    getActiveSessionId: () => 's-leg',
    getEventSource: () => currentEs,
    setEventSource: (es) => { currentEs = es; },
    isPipelineAllowed: () => false,
    getTurnRevision: () => 1,
    bumpTurnRevision() {},
    clearSubmittedTurnIf() {},
    applyModeChrome() {},
    getSessions: () => [],
    renderSessionList() {},
    async refreshSessionList() { refreshes += 1; },
    el: { sessionTitle: {}, grantsPill: null },
  }, 's-leg');
  const h = globalThis.__sseSpy.listeners;
  h.session_event({ kind: 'session.resume', data: { prompt: 'Continue Solve derivation.' } });
  assert.deepEqual(railCalls, [['s-leg', true]], 'a resumed leg must mark the rail row running');
  h.session_event({ kind: 'session.start', data: { prompt: 'Repair round' } });
  assert.deepEqual(railCalls, [['s-leg', true], ['s-leg', true]], 'a new leg must mark the rail row running');
  // A mid-turn GET /api/sessions can race an offline transition and log a failed load (H5 browser check).
  assert.equal(refreshes, 0, 'session.start / session.resume must not fetch the session list');
  globalThis.__reSearchSessionRail = prevRail;
  delete globalThis.__sseSpy;
});
