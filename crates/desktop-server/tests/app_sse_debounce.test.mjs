// Unit test for `#18`: `app_sse.js` debounces `refreshInvestigation(id)` on `model.request` bursts.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(__dirname, '../assets');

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

test('#18: SSE model.request triggers debounced trailing refreshInvestigation(id) without spamming', async () => {
  const refreshed = [];
  const { connectSessionSse } = await loadAppSseWithSpies({
    onRefreshInvestigation: (id) => refreshed.push(id),
  });
  let currentEs = null;
  let activeId = 's-orient-live';
  let sel = 1;
  let rev = 1;
  connectSessionSse({
    investigationRefreshDebounceMs: 35,
    closeSse() {},
    getSelection: () => sel,
    getActiveSessionId: () => activeId,
    getEventSource: () => currentEs,
    setEventSource: (es) => { currentEs = es; },
    isPipelineAllowed: () => false,
    getTurnRevision: () => rev,
    bumpTurnRevision: () => { rev += 1; },
    clearSubmittedTurnIf() {},
    applyModeChrome() {},
    getSessions: () => [],
    renderSessionList() {},
    async refreshSessionList() {},
    el: { sessionTitle: {}, grantsPill: null },
  }, 's-orient-live');

  // Burst of 3 model.request events within debounce window -> collapsed to 1 trailing refresh.
  const h = globalThis.__sseSpy.listeners;
  h.session_event({ kind: 'model.request', data: { turn: 1 } });
  h.session_event({ kind: 'model.request', data: { turn: 2 } });
  h.session_event({ kind: 'model.request', data: { turn: 3 } });
  assert.equal(refreshed.length, 0, 'debounce must not fire immediately');

  await new Promise((r) => setTimeout(r, 70));
  assert.deepEqual(refreshed, ['s-orient-live'], 'burst of 3 model.request events must refresh once');

  // Session switch before debounce expires must NOT refresh stale session.
  refreshed.length = 0;
  h.session_event({ kind: 'model.request', data: { turn: 4 } });
  activeId = 's-other';
  await new Promise((r) => setTimeout(r, 70));
  assert.equal(refreshed.length, 0, 'stale session debounce must be ignored after session switch');

  delete globalThis.__sseSpy;
});
