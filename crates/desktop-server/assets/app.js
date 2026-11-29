// Main entry controller: wires left rail (Active/Archived + Delete), session lifecycle,
// composer actions, Projects handoff, and delegates SSE/auxiliary panel setup to app_sse.js.
import * as api from '/assets/api.js';
import { showInvestigationSession } from '/assets/investigation.js';
import { fileNewSession, initFolders, openFolderDialog, sessionFolderName, sessionsInFolder } from '/assets/session_folders.js';
import { renderMathTextInto, resetMathMacros } from '/assets/math.js';
import { attachAnswerTrace } from '/assets/claim_trace.js';
import {
  appendUserMessage, confirmOptimisticUserMessage, initStream, refreshEmptyHeroIfVisible,
  removeOptimisticUserMessage, renderSessionStream, resetLiveTurnState, setStreamStatus,
} from '/assets/stream.js';
import {
  discardComposerDraft, initComposer, setComposerBusy, setComposerLoading, setComposerPrompt,
  setComposerRoute, setComposerSession, setComposerVisible, submitComposerPrompt,
} from '/assets/composer.js';
import { applySession, getModelChoice, loadModels, noModelReason, rememberForSession } from '/assets/model_picker.js';
import { openConnect } from '/assets/connect.js';
import { applySessionEffort, closeEffortWindow, rememberEffortForSession } from '/assets/effort_picker.js';
import { loadSubagents } from '/assets/subagents.js';
import { refreshWorkspaceFiles } from '/assets/canvas_latex.js';
import { refreshDag, selectNodeById } from '/assets/canvas_dag.js';
import { askInExplain, openSessionSource, refreshSourcesAndSidetalk, setProjectLibraryTarget } from '/assets/canvas_sources.js';
import { setFormalLibraryWorkspace } from '/assets/formal_library.js';
import { closeProjects, initProjects, openProjects } from '/assets/projects.js';
import { buildRecoveryPrompt } from '/assets/trace_cards.js';
import { renderCheckpointCard } from '/assets/hitl.js';
import {
  applySessionTelemetry, finishLivePipeline, getWorkbenchSnapshot, initWorkbench,
  refreshConventionsState, setDrawerOpen, startLivePipeline, updateCanvasTabCounts,
} from '/assets/workbench.js';
import { initSessionRail, renderSessionGrantsPill, renderSessionRailList, showToast, updateWorkspaceBadges } from '/assets/session_rail.js';
import {
  activateCanvasTab, applyTheme, checkHealth, checkpointOpts, connectSessionSse, initAuxPanels,
  presentTurnError, restoreTheme, wireCanvasTabs, wirePostMessageBridge,
} from '/assets/app_sse.js';

const state = {
  sessions: [],
  activeSessionId: null,
  activeProjectId: null,
  activeWorkspaceRoot: '',
  sessionQuery: '',
  railFilterMode: 'active',
  tabCounts: { dag: 0, sources: 0, sidetalk: 0 },
  eventSource: null,
  theme: 'light',
};

const el = {};
let sessionSelection = 0;
let turnRevision = 0;
let submittedTurn = null;
let sessionListRequest = 0;
let sessionTitleRevision = 0;
let navigationRevision = 0;
let canvasManuallySet = false;

const sseCtx = () => ({
  state,
  el,
  closeSse,
  getSessionSelection: () => sessionSelection,
  getTurnRevision: () => turnRevision,
  bumpTurnRevision: () => { turnRevision += 1; },
  getTitleRevision: () => sessionTitleRevision,
  bumpTitleRevision: () => { sessionTitleRevision += 1; },
  getNavigationRevision: () => navigationRevision,
  bumpNavigationRevision: () => { navigationRevision += 1; },
  clearSubmittedTurnIf: (id) => { if (submittedTurn?.sessionId === id) submittedTurn = null; },
  consumeSubmittedPrompt: (id) => {
    const p = submittedTurn?.sessionId === id ? submittedTurn.prompt : '';
    if (submittedTurn?.sessionId === id) submittedTurn = null;
    return p;
  },
  refreshSessionList,
  renderSessionList,
  selectSession,
  createAndSelectSession,
  ensureActiveSession,
  handleSendPrompt,
  projectsVisible,
  onProjectsVisibilityChange: (visible) => {
    navigationRevision += 1;
    setComposerVisible(!visible);
    if (visible && window.innerWidth <= 780) setDrawerOpen('rail', false);
  },
});

document.addEventListener('DOMContentLoaded', boot);

async function boot() {
  cacheElements();
  restoreTheme(el.themeToggle, state);
  wireShellControls();
  wireCanvasTabs(el.shell);
  wirePostMessageBridge(el.shell, el.themeToggle, state);
  window.addEventListener('pagehide', closeSse);
  window.addEventListener('beforeunload', closeSse);

  initSessionRail({ onFilterMode: (mode) => { state.railFilterMode = mode; renderSessionList(); } });

  const inspectStepInCanvas = (stepId) => {
    activateCanvasTab('tab-dag', el.shell);
    selectNodeById(stepId);
  };
  initAuxPanels(sseCtx());

  initStream({
    onPromptPick: (prompt) => setComposerPrompt(prompt, true),
    onNotify: showToast,
    onInspectStep: inspectStepInCanvas,
    attachClaimTrace: (row, text, meta, id) => attachAnswerTrace(row, text, meta.seq, id, {
      inspectStep: inspectStepInCanvas,
      openSource: (reader) => openSessionSource(id, reader.source_id, reader.path, reader),
    }),
    onRecoveryAction: (action, ctx) => {
      const prompt = buildRecoveryPrompt(action, ctx);
      if (action === 'explain') { activateCanvasTab('tab-sidetalk', el.shell); askInExplain(prompt); }
      else submitComposerPrompt(prompt);
    },
    onOpenConnect: openConnect,
    onOpenProjects: () => openProjects(state.activeProjectId),
    onOpenInvestigation: () => document.getElementById('new-investigation-btn').click(),
    getSetupInfo: getWorkbenchSnapshot,
  });

  initComposer({
    ensureSession: ensureActiveSession,
    onSendPrompt: handleSendPrompt,
    onSteerTurn: handleSteerTurn,
    onStopTurn: handleStopTurn,
    onAttachWorkspace: handleAttachWorkspace,
    onSourcesUpdated: (sid) => refreshSourcesAndSidetalk(sid),
    onNotify: showToast,
    getModelChoice,
    noModelReason,
    onNeedModel: openConnect,
  });

  const launchToken = await api.initAuth();
  if (!launchToken) {
    document.body.innerHTML =
      '<div style="max-width:34rem;margin:18vh auto;padding:0 1.5rem;font:16px/1.5 system-ui,sans-serif">' +
      '<h1 style="font-size:1.4rem">This tab has no launch token</h1>' +
      '<p>re:Search only talks to the tab it opened. Close this tab and start re:Search again ' +
      '(<code>re-search desktop</code> or the Start menu shortcut), or switch back to the window it opened.</p></div>';
    return;
  }

  initWorkbench({ onNotify: showToast, onConnectionsUpdated: () => refreshEmptyHeroIfVisible(), getActiveSessionId: () => state.activeSessionId });
  initProjects({
    getActiveProjectId: () => state.activeProjectId,
    getSessions: () => state.sessions,
    onNotify: showToast,
    onSessionsChanged: refreshSessionList,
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
      if (await opening && entryId && navigation === navigationRevision) {
        inspectStepInCanvas(entryId);
        document.getElementById('tab-dag')?.focus();
      }
    },
    onOpenSourceSession: async (id, sourceId) => {
      const opening = selectSession(id, { focus: true });
      const navigation = navigationRevision;
      if (await opening && sourceId && navigation === navigationRevision) {
        activateCanvasTab('tab-sources', el.shell);
        document.getElementById('tab-sources')?.focus();
        await openSessionSource(id, sourceId);
      }
    },
  });
  const navigation = navigationRevision;
  initFolders(renderSessionList, showToast);
  const background = Promise.all([checkHealth(el.healthBadge), loadModels(false), loadSubagents()]);
  await refreshSessionList();

  if (navigation === navigationRevision) {
    const firstActive = state.sessions.find((s) => !s.archived);
    if (!canvasManuallySet) setDrawerOpen('canvas', Boolean(firstActive) && window.innerWidth > 1120);
    if (firstActive) await selectSession(firstActive.id);
    else resetToBlankState();
  }
  await background;
}

function cacheElements() {
  const ids = {
    shell: 'app-shell', railToggle: 'rail-toggle', canvasToggle: 'canvas-toggle',
    railClose: 'rail-close-btn', canvasClose: 'canvas-close-btn',
    newBtn: 'new-research-btn', sessionSearch: 'session-search', sessionList: 'session-list',
    sessionTitle: 'active-session-title', wsPill: 'active-workspace-pill',
    wsBtn: 'workspace-attach-btn', grantsPill: 'session-grants-pill',
    topbarArchiveBtn: 'topbar-archive-btn', topbarDeleteBtn: 'topbar-delete-btn',
    healthBadge: 'health-badge', themeToggle: 'theme-toggle',
  };
  for (const [k, id] of Object.entries(ids)) el[k] = document.getElementById(id);
  el.sessionTitle?.setAttribute('tabindex', '-1');
}

function closeSse() {
  if (state.eventSource) { state.eventSource.close(); state.eventSource = null; }
}

function wireShellControls() {
  el.railToggle?.addEventListener('click', () => {
    const open = el.shell.getAttribute('data-rail-open') === 'false';
    setDrawerOpen('rail', open);
    if (open && window.innerWidth <= 780) el.newBtn?.focus();
  });
  el.railClose?.addEventListener('click', () => {
    setDrawerOpen('rail', false);
    el.railToggle?.focus();
  });
  el.canvasToggle?.addEventListener('click', () => {
    canvasManuallySet = true;
    const open = el.shell.getAttribute('data-canvas-open') === 'false';
    setDrawerOpen('canvas', open);
    if (open && window.innerWidth <= 1120) {
      document.querySelector('.canvas-tabs [aria-selected="true"]')?.focus();
    }
  });
  el.canvasClose?.addEventListener('click', () => {
    canvasManuallySet = true;
    setDrawerOpen('canvas', false);
    el.canvasToggle?.focus();
  });
  el.themeToggle?.addEventListener('click', () => applyTheme(state.theme === 'dark' ? 'light' : 'dark', el.themeToggle, state));
  el.newBtn?.addEventListener('click', async () => {
    if (el.newBtn.disabled) return;
    el.newBtn.disabled = true;
    state.railFilterMode = 'active';
    try {
      await createAndSelectSession();
    } finally {
      el.newBtn.disabled = false;
    }
  });
  el.sessionSearch?.addEventListener('input', () => { state.sessionQuery = el.sessionSearch.value.trim().toLowerCase(); renderSessionList(); });
  if (el.wsPill) { el.wsPill.style.cursor = 'pointer'; el.wsPill.addEventListener('click', () => el.wsBtn?.click()); }
  el.topbarArchiveBtn?.addEventListener('click', () => {
    const cur = state.sessions.find((s) => s.id === state.activeSessionId);
    if (cur) handleArchiveSession(cur, !cur.archived);
  });
  el.topbarDeleteBtn?.addEventListener('click', () => {
    const cur = state.sessions.find((s) => s.id === state.activeSessionId) ||
      (state.activeSessionId ? { id: state.activeSessionId, title: el.sessionTitle?.textContent } : null);
    if (cur) handleDeleteSession(cur);
  });
  el.grantsPill?.addEventListener('click', async () => {
    const id = state.activeSessionId;
    const selection = sessionSelection;
    if (!id) return;
    try {
      await api.revokeSessionGrants(id);
      if (selection === sessionSelection) renderSessionGrantsPill(el.grantsPill, []);
      showToast('Session tool approvals reset — next tool call will ask again.');
    } catch (err) {
      showToast(`Could not reset approvals: ${err.message}`);
    }
  });
}

async function refreshSessionList() {
  const request = ++sessionListRequest;
  try {
    const data = await api.listSessions();
    if (request !== sessionListRequest) return;
    state.sessions = Array.isArray(data) ? data : data.sessions || [];
    const active = state.sessions.find((session) => session.id === state.activeSessionId);
    if (active) {
      syncProjectMembership(active.project_id);
      renderMathTextInto(el.sessionTitle, active.title || active.id);
    }
  } catch {
    if (request !== sessionListRequest) return;
  }
  renderSessionList();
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
    filterMode: state.railFilterMode,
    onSelect: (id) => selectSession(id, { focus: true }),
    onArchive: handleArchiveSession,
    onDelete: handleDeleteSession,
    onFile: openFolderDialog,
    folderName: sessionFolderName,
  });
}

function syncWorkspaceIndicators(wsRoot) {
  state.activeWorkspaceRoot = wsRoot || '';
  updateWorkspaceBadges(el.wsPill, el.wsBtn, state.activeWorkspaceRoot);
  setFormalLibraryWorkspace(state.activeSessionId, state.activeWorkspaceRoot);
}

function resetToBlankState() {
  navigationRevision += 1;
  sessionSelection += 1;
  setComposerLoading(false);
  closeSse();
  state.activeSessionId = null;
  showInvestigationSession(null, null);
  setComposerSession(null);
  syncProjectMembership(null);
  resetLiveTurnState();
  refreshWorkspaceFiles(null);
  refreshDag(null);
  refreshSourcesAndSidetalk(null);
  if (el.sessionTitle) el.sessionTitle.textContent = 'New research';
  if (el.topbarArchiveBtn) el.topbarArchiveBtn.hidden = true;
  if (el.topbarDeleteBtn) el.topbarDeleteBtn.hidden = true;
  renderSessionGrantsPill(el.grantsPill, []);
  syncWorkspaceIndicators('');
  finishLivePipeline();
  applySessionTelemetry(null, false);
  refreshConventionsState();
  closeSessionPopovers();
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

async function handleArchiveSession(sess, nextArchived) {
  try {
    await api.archiveSession(sess.id, nextArchived);
    await refreshSessionList();
    showToast(nextArchived ? `Archived "${sess.title || sess.id}"` : `Restored "${sess.title || sess.id}"`);
    if (nextArchived && state.activeSessionId === sess.id && state.railFilterMode === 'active') {
      const next = state.sessions.find((s) => !s.archived);
      if (next && !projectsVisible()) await selectSession(next.id);
      else resetToBlankState();
    } else if (state.activeSessionId === sess.id) {
      if (!projectsVisible()) await selectSession(sess.id);
    }
  } catch (err) {
    showToast(`Archive failed: ${err.message}`);
  }
}

async function handleDeleteSession(sess) {
  const label = sess.title || sess.id;
  if (!window.confirm(`Delete chat "${label}"?\n\nYour attached local workspace files are never touched.`)) return;
  try {
    await api.deleteSession(sess.id);
    discardComposerDraft(sess.id);
    await refreshSessionList();
    showToast(`Deleted "${label}"`);
    if (state.activeSessionId === sess.id) {
      const next = state.sessions.find((s) => Boolean(s.archived) === (state.railFilterMode === 'archived')) ||
        state.sessions.find((s) => !s.archived);
      if (next && !projectsVisible()) await selectSession(next.id);
      else resetToBlankState();
    }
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

function projectsVisible() {
  return document.getElementById('project-overview')?.hidden === false;
}

function closeSessionPopovers() {
  closeEffortWindow(false);
  const conventions = document.getElementById('conventions-popover');
  if (conventions) conventions.hidden = true;
}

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
    closeSessionPopovers();
    resetLiveTurnState();
    const selected = state.sessions.find((s) => s.id === id);
    renderMathTextInto(el.sessionTitle, selected?.title || id);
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
  connectSessionSse(sseCtx(), id);

  try {
    const sess = await api.getSession(id);
    if (selection !== sessionSelection) return;
    showInvestigationSession(id, sess);
    setComposerLoading(false);
    syncProjectMembership(sess.project_id);
    if (titleRevision === sessionTitleRevision) renderMathTextInto(el.sessionTitle, sess.title || id);
    if (el.topbarArchiveBtn) {
      el.topbarArchiveBtn.hidden = false;
      el.topbarArchiveBtn.title = sess.archived ? 'Restore chat to Active' : 'Archive this chat';
      el.topbarArchiveBtn.setAttribute('aria-label', el.topbarArchiveBtn.title);
    }
    if (el.topbarDeleteBtn) el.topbarDeleteBtn.hidden = false;
    syncWorkspaceIndicators(sess.workspace_root || '');
    renderSessionGrantsPill(el.grantsPill, sess.session_grants || []);
    renderSessionStream(id, sess);
    const pendingCps = Array.isArray(sess.pending_checkpoints) ? sess.pending_checkpoints : [];
    const messageStreamEl = document.getElementById('message-stream');
    pendingCps.forEach((cp) => renderCheckpointCard(messageStreamEl, id, cp, checkpointOpts(sseCtx(), id)));
    applySession(id, sess);
    setComposerRoute(sess.route || null);
    applySessionEffort(id, sess);
    refreshConventionsState(typeof sess?.meta?.pinned_conventions === 'string' ? sess.meta.pinned_conventions : null);
    applySessionTelemetry(sess.stats, Array.isArray(sess.messages) && sess.messages.length > 0);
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
  if (!ready) {
    setStreamStatus('Disconnected', 'warn');
    throw new Error('Live updates are unavailable. Try Send again once the connection returns.');
  }
  turnRevision += 1;
  const submitted = { sessionId, prompt };
  submittedTurn = submitted;
  resetLiveTurnState();
  appendUserMessage(prompt, { optimistic: true });
  setComposerRoute(opts.provider || null);
  setComposerBusy(true);
  setStreamStatus('Thinking...', 'accent');
  startLivePipeline(opts);
  try {
    await api.sendMessage(sessionId, { prompt, ...opts });
    if (isActive()) confirmOptimisticUserMessage();
    rememberForSession(sessionId, { provider: opts.provider, model: opts.model });
    rememberEffortForSession(sessionId, opts.reasoning_effort);
    refreshSessionList();
  } catch (err) {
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

async function handleSteerTurn(sessionId, text) {
  if (state.activeSessionId !== sessionId) throw new Error('The selected chat changed.');
  await api.postSteer(sessionId, text);
}

async function handleStopTurn() {
  const id = state.activeSessionId;
  if (!id) return false;
  const selection = sessionSelection;
  const revision = turnRevision;
  try {
    setStreamStatus('Stopping...', 'warn');
    await api.stopTurn(id);
    return true;
  } catch (err) {
    if (selection === sessionSelection && revision === turnRevision) {
      setStreamStatus('Running...', 'accent');
      showToast(`Could not stop the turn. ${err.message}`);
    }
    return false;
  }
}

async function handleAttachWorkspace(workspaceRoot) {
  if (!state.activeSessionId) {
    const createdId = await createAndSelectSession({ workspace_root: workspaceRoot }, { adoptDraft: true });
    if (createdId) showToast(`Attached workspace: ${workspaceRoot}`);
    return;
  }
  const id = state.activeSessionId;
  const selection = sessionSelection;
  try {
    const sess = await api.setSessionWorkspace(id, workspaceRoot);
    if (selection !== sessionSelection) {
      await refreshSessionList();
      return;
    }
    syncWorkspaceIndicators((sess && sess.workspace_root) || workspaceRoot);
    refreshEmptyHeroIfVisible();
    await Promise.all([refreshSessionList(), refreshWorkspaceFiles(id)]);
    showToast(`Attached workspace: ${(sess && sess.workspace_root) || workspaceRoot}`);
  } catch (err) {
    showToast(`Could not attach workspace: ${err.message}`);
  }
}
