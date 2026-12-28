// Main entry controller: wires left rail, session lifecycle, live SSE stream,
// composer actions, Projects handoff, and resizable Canvas tabs.
import * as api from '/assets/api.js';
import { discardInvestigationDraft, startInvestigation, showInvestigationSession } from '/assets/investigation.js';
import { fileNewSession, initFolders, isFolderFiltered, openFolderDialog, sessionFolderName, sessionsInFolder } from '/assets/session_folders.js';
import { renderMathTextInto, resetMathMacros } from '/assets/math.js';
import { attachAnswerTrace } from '/assets/claim_trace.js';
import { appendUserMessage, confirmOptimisticUserMessage, initStream, refreshEmptyHeroIfVisible, removeOptimisticUserMessage, renderSessionStream, resetLiveTurnState, setStreamStatus } from '/assets/stream.js';
import { discardComposerDraft, initComposer, reuseComposerPrompt, setComposerBusy, setComposerLoading, setComposerPrompt, setComposerRoute, setComposerSession, setComposerVisible, submitComposerPrompt } from '/assets/composer.js';
import { applySession, getModelChoice, loadModels, noModelReason, rememberForSession } from '/assets/model_picker.js';
import { openConnect } from '/assets/connect.js';
import { applySessionEffort, rememberEffortForSession } from '/assets/effort_picker.js';
import { loadSubagents } from '/assets/subagents.js';
import { refreshWorkspaceFiles } from '/assets/canvas_latex.js';
import { onDagTabShown, refreshDag, selectNodeById } from '/assets/canvas_dag.js';
import { askInExplain, loadSessionSources, openSessionSource, refreshSourcesAndSidetalk, setProjectLibraryTarget } from '/assets/canvas_sources.js';
import { openPaperLineCite } from '/assets/paper_cites.js';
import { initFormalLibrary, setFormalLibraryWorkspace } from '/assets/formal_library.js';
import { closeProjects, initProjects, openProjects, refreshProjectSessions } from '/assets/projects.js';
import { buildRecoveryPrompt } from '/assets/trace_cards.js';
import { renderCheckpointCard } from '/assets/hitl.js';
import { applySessionTelemetry, finishLivePipeline, getWorkbenchSnapshot, initWorkbench, refreshConventionsState, setDrawerOpen, startLivePipeline, updateCanvasTabCounts } from '/assets/workbench.js';
import { initSessionRail, railHasRunning, reconcileRunning, renderSessionGrantsPill, renderSessionRailList, showToast, updateWorkspaceBadges } from '/assets/session_rail.js';
import {
  activateCanvasTab, applyTheme, checkHealth, closeSessionPopovers, isCanvasAllowedForMode,
  isExplicitWorkspace, isPipelineAllowedForMode, markExplicitWorkspace, normalizeSessionMode,
  renderMissingLaunchTokenError, restoreTheme, runRenameSessionAction, syncModeChrome,
  syncTopbarSessionMenu, topbarMenuEls, wireCanvasTabs, wireModeStageEvents, wirePostMessageBridge,
  wireSecondaryShellControls,
} from '/assets/app_topbar.js';
import { checkpointOpts, connectSessionSse, handleArchiveSessionAction, handleRevokeGrantsAction, handleSteerTurnAction, handleStopTurnAction, initAuxPanels } from '/assets/app_sse.js';

const state = {
  sessions: [], sessionsLoaded: false, activeSessionId: null, activeSessionMode: 'research', activeProjectId: null, activeWorkspaceRoot: '',
  sessionQuery: '', railFilterMode: 'active', tabCounts: { dag: 0, sources: 0, sidetalk: 0 }, eventSource: null, theme: 'light',
};

const el = {};
let sessionSelection = 0, turnRevision = 0, submittedTurn = null, sessionListRequest = 0, sessionTitleRevision = 0, navigationRevision = 0;
let sendingSessionId = null, stopRequestedDuringSend = false;
if (typeof globalThis !== 'undefined') globalThis.__reSearchNav = { claim: () => ++navigationRevision, current: () => navigationRevision };
let canvasManuallySet = false;

const canvasTabOpts = () => ({ onDagShown: onDagTabShown, shell: el.shell, setDrawerOpen });
const inspectStepInCanvas = (stepId) => {
  if (!isCanvasAllowedForMode(state.activeSessionMode)) return false;
  if (!selectNodeById(stepId, false)) { showToast('This proof step is not in the proof ledger.'); return false; }
  activateCanvasTab('tab-dag', canvasTabOpts());
  selectNodeById(stepId, true);
  return true;
};
const runtimeCtx = () => ({
  el, state, closeSse, applyModeChrome, refreshSessionList, renderSessionList, resetToBlankState,
  ensureActiveSession, createAndSelectSession, selectSession, handleSendPrompt, projectsVisible, inspectStepInCanvas,
  getSelection: () => sessionSelection, getActiveSessionId: () => state.activeSessionId,
  getEventSource: () => state.eventSource, setEventSource: (s) => { state.eventSource = s; },
  getTurnRevision: () => turnRevision, bumpTurnRevision: () => { turnRevision += 1; },
  getTitleRevision: () => sessionTitleRevision, bumpTitleRevision: () => { sessionTitleRevision += 1; },
  getNavigationRevision: () => navigationRevision, getSessions: () => state.sessions,
  isSendingTurn: (id) => Boolean(id && sendingSessionId === id),
  requestStopDuringSend: () => { stopRequestedDuringSend = true; },
  isPipelineAllowed: () => isPipelineAllowedForMode(state.activeSessionMode),
  activateTab: (tabId) => activateCanvasTab(tabId, canvasTabOpts()),
  clearSubmittedTurnIf: (id) => { if (submittedTurn?.sessionId === id) submittedTurn = null; },
  consumeSubmittedPrompt: (id) => {
    const prompt = submittedTurn?.sessionId === id ? submittedTurn.prompt : '';
    if (submittedTurn?.sessionId === id) submittedTurn = null;
    return prompt;
  },
});

document.addEventListener('DOMContentLoaded', boot);

async function boot() {
  cacheElements();
  restoreTheme(el.themeToggle, state);
  wireShellControls();
  wireCanvasTabs(canvasTabOpts());
  wirePostMessageBridge({
    onSelectTab: (tab) => activateCanvasTab(tab, canvasTabOpts()),
    onSetPrompt: (prompt) => setComposerPrompt(prompt, false),
    onSetTheme: (theme) => applyTheme(theme, el.themeToggle, state),
  });
  window.addEventListener('pagehide', closeSse);
  window.addEventListener('beforeunload', closeSse);
  initSessionRail({ onFilterMode: (mode) => { state.railFilterMode = mode; renderSessionList(); } });
  renderSessionList();
  initAuxPanels(runtimeCtx());
  initStream({
    onPromptPick: prompt => reuseComposerPrompt(prompt, { example: true }),
    onNotify: showToast,
    onInspectStep: inspectStepInCanvas,
    onOpenLineCite: (sid, src, s, e) => openPaperLineCite(sid, src, s, e, openSessionSource, showToast),
    attachClaimTrace: (row, text, meta, id) => attachAnswerTrace(row, text, meta.seq, id, {
      inspectStep: inspectStepInCanvas,
      openSource: (reader) => openSessionSource(id, reader.source_id, reader.path, reader),
    }),
    onRecoveryAction: (action, ctx) => {
      const prompt = buildRecoveryPrompt(action, ctx);
      if (action === 'check') return reuseComposerPrompt(prompt);
      if (action === 'explain' && isCanvasAllowedForMode(state.activeSessionMode)) { activateCanvasTab('tab-sidetalk', canvasTabOpts()); askInExplain(prompt); }
      else submitComposerPrompt(prompt);
    },
    onOpenConnect: openConnect,
    onOpenProjects: () => openProjects(state.activeProjectId),
    onOpenInvestigation: () => document.getElementById('new-investigation-btn').click(),
    getSetupInfo: getWorkbenchSnapshot,
  });
  initComposer({
    ensureSession: ensureActiveSession, onSendPrompt: handleSendPrompt, onSteerTurn: handleSteerTurn, onStopTurn: handleStopTurn,
    onAttachWorkspace: handleAttachWorkspace, onSourcesUpdated: (sid) => loadSessionSources(sid),
    onNotify: showToast, getModelChoice, noModelReason, onNeedModel: openConnect,
  });
  const launchToken = await api.initAuth();
  if (!launchToken) { renderMissingLaunchTokenError(); return; }
  initWorkbench({ onNotify: showToast, onConnectionsUpdated: () => refreshEmptyHeroIfVisible(), getActiveSessionId: () => state.activeSessionId });
  initFormalLibrary({ onNotify: showToast });
  initProjects({
    getActiveProjectId: () => state.activeProjectId, getSessions: () => state.sessions, onNotify: showToast, onSessionsChanged: refreshSessionList,
    onVisibilityChange: (visible) => {
      navigationRevision += 1;
      setComposerVisible(!visible);
      if (visible && window.innerWidth <= 780) setDrawerOpen('rail', false);
    },
    onProjectSelected: () => { navigationRevision += 1; },
    onEvidenceChanged: (id) => { if (id === state.activeSessionId) refreshDag(id); },
    onCreateSession: (id) => createAndSelectSession({ project_id: id }),
    onOpenSession: async (id, entryId) => {
      const opening = selectSession(id, { focus: true });
      const navigation = navigationRevision;
      if (await opening && entryId && navigation === navigationRevision) { inspectStepInCanvas(entryId); document.getElementById('tab-dag')?.focus(); }
    },
    onOpenSourceSession: async (id, sourceId) => {
      const opening = selectSession(id, { focus: true });
      const navigation = navigationRevision;
      if (await opening && sourceId && navigation === navigationRevision) {
        activateCanvasTab('tab-sources', canvasTabOpts());
        document.getElementById('tab-sources')?.focus();
        await openSessionSource(id, sourceId);
      }
    },
  });
  const navigation = navigationRevision;
  initFolders(renderSessionList, showToast);
  const background = Promise.all([checkHealth(api, el.healthBadge), loadModels(false), loadSubagents()]);
  await refreshSessionList();
  if (navigation === navigationRevision) {
    const firstActive = state.sessions.find((s) => !s.archived);
    if (!canvasManuallySet) setDrawerOpen('canvas', false);
    if (firstActive) await selectSession(firstActive.id);
    else resetToBlankState();
  }
  await background;
}

function cacheElements() {
  const ids = {
    shell: 'app-shell', railToggle: 'rail-toggle', canvasToggle: 'canvas-toggle', railClose: 'rail-close-btn', canvasClose: 'canvas-close-btn',
    newBtn: 'new-research-btn', sessionSearch: 'session-search', sessionList: 'session-list', sessionTitle: 'active-session-title',
    wsPill: 'active-workspace-pill', wsBtn: 'workspace-attach-btn', grantsPill: 'session-grants-pill',
    topbarSessionMenu: 'topbar-session-menu', topbarSessionMenuBtn: 'topbar-session-menu-btn',
    topbarTitleRenameBtn: 'topbar-title-rename-btn', topbarArchiveBtn: 'topbar-archive-btn', topbarDeleteBtn: 'topbar-delete-btn',
    healthBadge: 'health-badge', themeToggle: 'theme-toggle',
  };
  for (const [k, id] of Object.entries(ids)) el[k] = document.getElementById(id);
  el.sessionTitle?.setAttribute('tabindex', '-1');
}

function closeSse() { if (state.eventSource) { state.eventSource.close(); state.eventSource = null; } }

function applyModeChrome(mode) {
  const next = normalizeSessionMode(mode);
  state.activeSessionMode = next;
  if (next !== 'research') canvasManuallySet = false;
  syncModeChrome(next, canvasTabOpts());
}

function wireShellControls() {
  el.canvasToggle?.addEventListener('click', () => {
    if (!isCanvasAllowedForMode(state.activeSessionMode)) return;
    canvasManuallySet = true;
    const open = el.shell.getAttribute('data-canvas-open') === 'false';
    setDrawerOpen('canvas', open);
    if (open && window.innerWidth <= 1120) document.querySelector('.canvas-tabs [aria-selected="true"]')?.focus();
  });
  wireModeStageEvents({
    onNewExploreMode: () => {
      navigationRevision += 1;
      sessionSelection += 1;
      closeProjects();
      if (window.innerWidth <= 780) setDrawerOpen('rail', false);
      closeSse();
      state.activeSessionId = null;
      applyModeChrome('explore');
      showInvestigationSession(null, null);
      setActiveTitle('Explore an idea');
      syncTopbarSessionMenu({ ...topbarMenuEls(el), skipTitle: true }, null);
      renderSessionGrantsPill(el.grantsPill, []);
      syncWorkspaceIndicators('', false);
      finishLivePipeline();
      renderSessionList();
    },
    onSessionActivated: (d) => {
      navigationRevision += 1;
      sessionSelection += 1;
      closeProjects();
      state.activeSessionId = d.id;
      applyModeChrome(d.mode || 'explore');
      showInvestigationSession(null, null);
      syncProjectMembership(d.session?.project_id || null);
      setActiveTitle(d.session?.title || d.id);
      syncTopbarSessionMenu(topbarMenuEls(el), d.session || { id: d.id, title: d.session?.title || d.id, archived: false });
      const wsRoot = d.session?.workspace_root || '';
      syncWorkspaceIndicators(wsRoot, Boolean(d.session?.workspace_attached || isExplicitWorkspace(d.id, wsRoot)));
      connectSessionSse(runtimeCtx(), d.id);
      renderSessionList();
    },
  });
  if (typeof globalThis !== 'undefined') {
    globalThis.__reSearchSessionRail = Object.assign(globalThis.__reSearchSessionRail || {}, {
      fileAndRefresh: async (id) => {
        if (id) { try { await fileNewSession(id); } catch (e) { showToast(`Could not file session. ${e.message}`); } }
        await refreshSessionList();
      },
      selectById: async (id, opts = { focus: true }) => selectSession(id, opts),
      getSessionTitle: (id) => state.sessions.find((s) => s.id === id)?.title || '',
      getActiveSessionId: () => state.activeSessionId,
      getActiveSessionMode: () => state.activeSessionMode,
      investigatePaper: startInvestigation,
      setRunning: (id, running) => { // F22: Solve legs report run state; re-arm the rail poll for the Run badge.
        if (reconcileRunning(state.sessions, id, running)) { renderSessionList(); clearTimeout(railRunPoll); railRunPoll = railHasRunning(state.sessions) ? setTimeout(refreshSessionList, 5000) : null; }
      },
    });
  }
  el.newBtn?.addEventListener('click', async () => {
    if (el.newBtn.disabled) return;
    el.newBtn.disabled = true;
    state.railFilterMode = 'active';
    try { await createAndSelectSession(); } finally { el.newBtn.disabled = false; }
  });
  wireSecondaryShellControls({
    onHome: () => { closeProjects(); resetToBlankState(); },
    el, state, setDrawerOpen: (drawer, open) => { if (drawer === 'canvas') canvasManuallySet = true; setDrawerOpen(drawer, open); },
    onSearch: renderSessionList,
    onRename: () => {
      const sess = state.sessions.find((s) => s.id === state.activeSessionId) || (state.activeSessionId ? { id: state.activeSessionId, title: el.sessionTitle?.dataset?.rawTitle || el.sessionTitle?.textContent } : null);
      runRenameSessionAction({ api, sess, titleEl: el.sessionTitle, bumpTitleRevision: () => { sessionTitleRevision += 1; }, renderMathTextInto, refreshSessionList, showToast });
    },
    onArchive: () => { const cur = state.sessions.find((s) => s.id === state.activeSessionId); if (cur) handleArchiveSession(cur, !cur.archived); },
    onDelete: () => {
      const cur = state.sessions.find((s) => s.id === state.activeSessionId) || (state.activeSessionId ? { id: state.activeSessionId, title: el.sessionTitle?.dataset?.rawTitle || el.sessionTitle?.textContent } : null);
      if (cur) handleDeleteSession(cur);
    },
    onRevokeGrants: () => handleRevokeGrantsAction(runtimeCtx()),
  });
}

function setActiveTitle(t) { if (el.sessionTitle?.dataset) el.sessionTitle.dataset.rawTitle = String(t ?? '').trim(); renderMathTextInto(el.sessionTitle, t); }
let railRunPoll = null;
async function refreshSessionList() {
  if (globalThis.navigator?.onLine === false) { clearTimeout(railRunPoll); railRunPoll = setTimeout(refreshSessionList, 5000); return; } // offline: retry later, never log a failed fetch
  const request = ++sessionListRequest;
  try {
    const data = await api.listSessions();
    if (request !== sessionListRequest) return;
    state.sessions = Array.isArray(data) ? data : data.sessions || [];
    const active = state.sessions.find((session) => session.id === state.activeSessionId);
    if (active) {
      syncProjectMembership(active.project_id);
      setActiveTitle(active.title || active.id);
    }
  } catch {
    if (request !== sessionListRequest) return;
  } finally {
    if (request === sessionListRequest) state.sessionsLoaded = true;
  }
  renderSessionList();
  clearTimeout(railRunPoll);
  railRunPoll = railHasRunning(state.sessions) ? setTimeout(refreshSessionList, 5000) : null;
  refreshProjectSessions();
}

function syncProjectMembership(projectId) {
  state.activeProjectId = projectId || null;
  setProjectLibraryTarget(state.activeProjectId);
}

function renderSessionList() {
  renderSessionRailList(el.sessionList, {
    sessions: sessionsInFolder(state.sessions),
    activeSessionId: state.activeSessionId,
    query: state.sessionQuery,
    folderFiltered: isFolderFiltered(),
    filterMode: state.railFilterMode,
    loading: !state.sessionsLoaded,
    onSelect: (id) => selectSession(id, { focus: true }),
    onArchive: handleArchiveSession,
    onDelete: handleDeleteSession,
    onFile: openFolderDialog,
    folderName: sessionFolderName,
  });
}

function syncWorkspaceIndicators(wsRoot, explicit = false) {
  state.activeWorkspaceRoot = wsRoot || '';
  updateWorkspaceBadges(el.wsPill, el.wsBtn, state.activeWorkspaceRoot, { mode: state.activeSessionMode, explicit });
  setFormalLibraryWorkspace(state.activeSessionId, state.activeWorkspaceRoot);
}

function resetToBlankState() {
  navigationRevision += 1;
  sessionSelection += 1;
  setComposerLoading(false);
  closeSse();
  state.activeSessionId = null;
  applyModeChrome('research');
  showInvestigationSession(null, null);
  setComposerSession(null);
  syncProjectMembership(null);
  resetLiveTurnState();
  refreshWorkspaceFiles(null);
  refreshDag(null);
  refreshSourcesAndSidetalk(null);
  if (el.sessionTitle) { if (el.sessionTitle.dataset) el.sessionTitle.dataset.rawTitle = ''; el.sessionTitle.textContent = 'New research'; }
  syncTopbarSessionMenu(topbarMenuEls(el), null);
  renderSessionGrantsPill(el.grantsPill, []);
  syncWorkspaceIndicators('');
  finishLivePipeline();
  applySessionTelemetry(null, false);
  refreshConventionsState();
  closeSessionPopovers(el);
  applySession(null, null);
  applySessionEffort(null, null);
  setComposerRoute(null);
  setComposerBusy(false);
  setStreamStatus('Ready', 'ok');
  state.tabCounts = { dag: 0, sources: 0, sidetalk: 0 };
  updateCanvasTabCounts(state.tabCounts);
  renderSessionList();
  renderSessionStream(null, { messages: [] });
}

function handleArchiveSession(sess, nextArchived) { return handleArchiveSessionAction(runtimeCtx(), sess, nextArchived); }

async function handleDeleteSession(sess) {
  const label = sess.title || sess.id;
  if (!window.confirm(`Delete chat "${label}"?\n\nYour attached local workspace files are never touched.`)) return;
  try {
    await api.deleteSession(sess.id);
    discardComposerDraft(sess.id);
    await refreshSessionList();
    showToast(`Deleted "${label}"`);
    if (state.activeSessionId === sess.id) {
      const next = state.sessions.find((s) => Boolean(s.archived) === (state.railFilterMode === 'archived')) || state.sessions.find((s) => !s.archived);
      if (next && !projectsVisible()) await selectSession(next.id);
      else resetToBlankState();
    }
    discardInvestigationDraft(sess.id);
    globalThis.__reSearchModeStages?.discardDraft?.(sess.id);
  } catch (err) {
    showToast(`Delete failed: ${err.message}`);
  }
}

async function createAndSelectSession(opts = {}, { focus = true, adoptDraft = false } = {}) {
  const navigation = ++navigationRevision;
  try {
    const created = await api.createSession(opts);
    try { await fileNewSession(created.id); }
    catch (error) { showToast(`Session created. Could not file it. ${error.message}`); }
    await refreshSessionList();
    if (navigation === navigationRevision) await selectSession(created.id, { focus, adoptDraft });
    return created.id;
  } catch (err) {
    showToast(`Could not create session: ${err.message}`);
    return null;
  }
}

async function ensureActiveSession() {
  if (state.activeSessionId) return state.activeSessionId;
  const id = await createAndSelectSession({}, { focus: false, adoptDraft: true });
  return id === state.activeSessionId && !projectsVisible() ? id : null;
}

function projectsVisible() { return document.getElementById('project-overview')?.hidden === false; }
async function selectSession(id, { focus = false, adoptDraft = false } = {}) {
  if (!id) return;
  navigationRevision += 1;
  const selection = ++sessionSelection;
  const changed = state.activeSessionId !== id;
  state.activeSessionId = id;
  setComposerSession(id, { adoptDraft });
  closeProjects();
  setComposerLoading(true);
  if (changed) {
    resetMathMacros();
    showInvestigationSession(id, null);
    closeSessionPopovers(el);
    resetLiveTurnState();
    const selected = state.sessions.find((s) => s.id === id);
    applyModeChrome(selected?.mode);
    setActiveTitle(selected?.title || id);
    syncTopbarSessionMenu({ ...topbarMenuEls(el), skipTitle: true }, selected || { id });
    syncProjectMembership(selected?.project_id);
    renderSessionStream(id, { messages: [] });
    syncWorkspaceIndicators('');
    renderSessionGrantsPill(el.grantsPill, []);
    finishLivePipeline();
    applySessionTelemetry(null, false);
    setComposerRoute(null);
    setComposerBusy(false);
    setStreamStatus('Loading…', 'accent');
  }
  if (focus) {
    if (window.innerWidth <= 780) setDrawerOpen('rail', false);
    const selected = state.sessions.find((s) => s.id === id);
    if (selected) state.railFilterMode = selected.archived ? 'archived' : 'active';
    el.sessionTitle?.focus();
  }
  const canvas = Promise.all([refreshWorkspaceFiles(id), refreshDag(id), refreshSourcesAndSidetalk(id)]);
  renderSessionList();
  const titleRevision = sessionTitleRevision;
  connectSessionSse(runtimeCtx(), id);

  try {
    const sess = await api.getSession(id);
    if (selection !== sessionSelection) return;
    if (reconcileRunning(state.sessions, id, sess.running)) renderSessionList();
    applyModeChrome(sess.mode);
    showInvestigationSession(id, sess);
    setComposerLoading(false);
    syncProjectMembership(sess.project_id);
    if (titleRevision === sessionTitleRevision) setActiveTitle(sess.title || id);
    syncTopbarSessionMenu({ ...topbarMenuEls(el), skipTitle: true }, sess);
    const wsRoot = sess.workspace_root || '';
    syncWorkspaceIndicators(wsRoot, Boolean(sess?.workspace_attached || isExplicitWorkspace(id, wsRoot)));
    renderSessionGrantsPill(el.grantsPill, sess.session_grants || []);
    renderSessionStream(id, sess);
    const pendingCps = Array.isArray(sess.pending_checkpoints) ? sess.pending_checkpoints : [];
    const messageStreamEl = document.getElementById('message-stream');
    pendingCps.forEach((cp) => renderCheckpointCard(messageStreamEl, id, cp, checkpointOpts(runtimeCtx(), id)));
    applySession(id, sess);
    applySessionEffort(id, sess);
    setComposerRoute(sess.route || null);
    refreshConventionsState(typeof sess?.meta?.pinned_conventions === 'string' ? sess.meta.pinned_conventions : null);
    if (isPipelineAllowedForMode(sess.mode)) {
      if (sess.running) startLivePipeline({});
      else { finishLivePipeline(); applySessionTelemetry(sess.stats, Array.isArray(sess.messages) && sess.messages.length > 0); }
    } else { finishLivePipeline(); applySessionTelemetry(null, false); }
    const isRunning = Boolean(sess.running);
    const hasApprovals = Boolean(sess.pending_approvals && sess.pending_approvals.length > 0);
    const hasPending = hasApprovals || pendingCps.length > 0;
    setComposerBusy(isRunning || hasPending);
    setStreamStatus(
      hasApprovals ? 'Awaiting Approval' : pendingCps.length > 0 ? 'Awaiting Input' : isRunning ? 'Running...' : 'Ready',
      hasPending ? 'warn' : isRunning ? 'accent' : 'ok',
    );
    await canvas;
    return selection === sessionSelection;
  } catch (err) {
    if (selection === sessionSelection) {
      setComposerLoading(false);
      setComposerBusy(false);
      setStreamStatus('Error', 'err');
      showToast(`Failed to load session ${id}: ${err.message}`);
    }
  }
}

async function handleSendPrompt(sessionId, prompt, opts) {
  const selection = sessionSelection;
  const navigation = navigationRevision;
  const isActive = () => selection === sessionSelection && sessionId === state.activeSessionId;
  if (!isActive()) throw new Error('The selected chat changed. Send again in the intended chat.');
  const source = state.eventSource;
  setStreamStatus('Connecting...', 'accent');
  const ready = await api.waitForSessionEvents(source);
  if (!isActive() || state.eventSource !== source || navigation !== navigationRevision) {
    if (isActive() && state.eventSource === source) setStreamStatus('Ready', 'ok');
    throw new Error('The research view changed before Send. Try again in the intended chat.');
  }
  if (!ready) { setStreamStatus('Disconnected', 'warn'); throw new Error('Live updates are unavailable. Try Send again once the connection returns.'); }
  turnRevision += 1;
  const submitted = { sessionId, prompt };
  submittedTurn = submitted;
  resetLiveTurnState();
  appendUserMessage(prompt, { optimistic: true });
  setComposerRoute(opts.provider || null);
  setComposerBusy(true);
  setStreamStatus('Thinking...', 'accent');
  if (isPipelineAllowedForMode(state.activeSessionMode)) startLivePipeline(opts);
  sendingSessionId = sessionId;
  stopRequestedDuringSend = false;
  try {
    await api.sendMessage(sessionId, { prompt, ...opts });
    const shouldStop = stopRequestedDuringSend;
    sendingSessionId = null;
    stopRequestedDuringSend = false;
    if (isActive()) confirmOptimisticUserMessage();
    rememberForSession(sessionId, { provider: opts.provider, model: opts.model });
    rememberEffortForSession(sessionId, opts.reasoning_effort);
    refreshSessionList();
    if (shouldStop) void api.stopTurn(sessionId).catch(() => {});
  } catch (err) {
    sendingSessionId = null;
    stopRequestedDuringSend = false;
    if (submittedTurn === submitted) submittedTurn = null;
    if (isActive()) {
      removeOptimisticUserMessage();
      setComposerBusy(false);
      setStreamStatus('Ready', 'ok');
      finishLivePipeline('error', null);
    }
    throw err;
  }
}

function handleSteerTurn(sessionId, text) { return handleSteerTurnAction(runtimeCtx(), sessionId, text); }
function handleStopTurn() { return handleStopTurnAction(runtimeCtx()); }

async function handleAttachWorkspace(workspaceRoot) {
  if (!state.activeSessionId) {
    const createdId = await createAndSelectSession({ workspace_root: workspaceRoot }, { adoptDraft: true });
    if (createdId) {
      markExplicitWorkspace(createdId, workspaceRoot);
      if (state.activeSessionId === createdId) syncWorkspaceIndicators(state.activeWorkspaceRoot || workspaceRoot, true);
      showToast(`Attached workspace: ${workspaceRoot}`);
    }
    return;
  }
  const id = state.activeSessionId;
  const selection = sessionSelection;
  try {
    const sess = await api.setSessionWorkspace(id, workspaceRoot);
    const effectiveWs = (sess && sess.workspace_root) || workspaceRoot;
    markExplicitWorkspace(id, effectiveWs);
    if (selection !== sessionSelection) {
      await refreshSessionList();
      return;
    }
    syncWorkspaceIndicators(effectiveWs, true);
    refreshEmptyHeroIfVisible();
    await Promise.all([refreshSessionList(), refreshWorkspaceFiles(id)]);
    showToast(`Attached workspace: ${effectiveWs}`);
  } catch (err) {
    showToast(`Could not attach workspace: ${err.message}`);
  }
}
