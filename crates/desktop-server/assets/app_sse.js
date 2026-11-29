// Auxiliary panels, theme/canvas helpers, and live SSE session stream wiring (split from app.js).
import * as api from '/assets/api.js';
import { initInvestigation, showInvestigationSession, refreshInvestigation } from '/assets/investigation.js';
import { renderMathTextInto } from '/assets/math.js';
import {
  appendAssistantMessage, appendWarningLine, finalizeLiveAssistant, finalizeLiveOnError,
  finalizeLiveThinking, handleRoundReset, handleTextDelta, handleThinkingDelta, handleToolTrace,
  refreshEmptyHeroIfVisible, renderApprovalCard, renderSessionStream, resetLiveTurnState,
  resolveApprovalCard, setStreamStatus,
} from '/assets/stream.js';
import { getComposerOptions, reuseComposerPrompt, setComposerBusy, setComposerPrompt, setComposerRoute } from '/assets/composer.js';
import { applySession, getModelChoice, initModelPicker, loadModels, noModelReason, setComposerEffort } from '/assets/model_picker.js';
import { initConnect, openConnect, wireTabKeys } from '/assets/connect.js';
import { initEffortPicker, setAllowedEfforts, setReasoningEffort } from '/assets/effort_picker.js';
import { renderGuide } from '/assets/guide.js';
import { initSubagents, loadSubagents } from '/assets/subagents.js';
import { initLatexCanvas, refreshWorkspaceFiles } from '/assets/canvas_latex.js';
import { initDagCanvas, onDagTabShown, refreshDag, selectNodeById } from '/assets/canvas_dag.js';
import { askInExplain, initSourcesAndSidetalk, loadSessionSources, openSessionSource } from '/assets/canvas_sources.js';
import { initFormalLibrary } from '/assets/formal_library.js';
import { promoteProjectStep } from '/assets/projects.js';
import { addSessionSourceToLibrary } from '/assets/project_library.js';
import { appendSteerBadge, renderCheckpointCard, resolveCheckpointCard } from '/assets/hitl.js';
import { finishLivePipeline, refreshConnectionBadge, refreshConventionsState, setDrawerOpen, setRigorPreset, updateCanvasTabCounts, updatePipelineFromEvent } from '/assets/workbench.js';
import { formatBuiltinToolWarning, renderSessionGrantsPill, showToast } from '/assets/session_rail.js';

export function checkpointOpts(ctx, id) {
  return {
    onResolved: () => { if (ctx.state.activeSessionId === id) setStreamStatus('Running...', 'accent'); },
    onNotify: showToast,
  };
}

export function restoreTheme(themeToggle, state) {
  applyTheme((window.localStorage.getItem('re-search-theme') || 'light') === 'dark' ? 'dark' : 'light', themeToggle, state);
}

export function applyTheme(theme, themeToggle, state) {
  state.theme = theme;
  document.documentElement.classList.add('theme-switching');
  document.documentElement.setAttribute('data-theme', theme);
  void document.documentElement.offsetHeight;
  document.documentElement.classList.remove('theme-switching');
  if (themeToggle) themeToggle.textContent = theme === 'dark' ? 'Light' : 'Dark';
  window.localStorage.setItem('re-search-theme', theme);
}

export function wireCanvasTabs(shellEl) {
  const tabs = Array.from(document.querySelectorAll('.canvas-tabs [role="tab"]'));
  for (const tab of tabs) {
    tab.addEventListener('click', () => activateCanvasTab(tab.id, shellEl));
  }
  wireTabKeys(tabs);
}

export function activateCanvasTab(activeTabId, shellEl) {
  const openingOverlay = window.innerWidth <= 1120 && shellEl?.getAttribute('data-canvas-open') === 'false';
  setDrawerOpen('canvas', true);
  for (const [tId, pId] of [['tab-latex', 'panel-latex'], ['tab-dag', 'panel-dag'], ['tab-sources', 'panel-sources'], ['tab-sidetalk', 'panel-sidetalk']]) {
    const tEl = document.getElementById(tId);
    const pEl = document.getElementById(pId);
    const active = tId === activeTabId;
    if (tEl) {
      tEl.classList.toggle('is-active', active);
      tEl.setAttribute('aria-selected', active ? 'true' : 'false');
      tEl.tabIndex = active ? 0 : -1;
    }
    pEl?.classList.toggle('is-active', active);
  }
  if (openingOverlay) document.getElementById(activeTabId)?.focus();
  if (activeTabId === 'tab-dag') onDagTabShown();
}

export async function checkHealth(healthBadge) {
  try {
    const h = await api.getHealth();
    if (healthBadge && h && h.ok) {
      healthBadge.textContent = `v${h.version || '0.0.1'}`;
      healthBadge.className = 'badge ok';
    }
  } catch {
    if (healthBadge) {
      healthBadge.textContent = 'Offline';
      healthBadge.className = 'badge warn';
    }
  }
}

export function wirePostMessageBridge(shellEl, themeToggle, state) {
  window.addEventListener('message', (ev) => {
    if (ev.origin && ev.origin !== window.location.origin && ev.origin !== 'null') return;
    const msg = ev.data;
    if (!msg || typeof msg !== 'object') return;
    if (msg.type === 're-search:select-tab' && msg.tab) activateCanvasTab(msg.tab, shellEl);
    else if (msg.type === 're-search:set-prompt' && typeof msg.prompt === 'string') setComposerPrompt(msg.prompt, false);
    else if (msg.type === 're-search:set-theme' && (msg.theme === 'light' || msg.theme === 'dark')) applyTheme(msg.theme, themeToggle, state);
  });
}

export function initAuxPanels(ctx) {
  const { state, el } = ctx;
  const inspectStepInCanvas = (stepId) => {
    activateCanvasTab('tab-dag', el.shell);
    selectNodeById(stepId);
  };

  initConnect({
    onNotify: showToast,
    onRefreshModels: () => loadModels(true),
    onTabOpened: (tab) => {
      if (tab === 'subagents') loadSubagents();
      else if (tab === 'guide') renderGuide();
    },
    onChanged: async () => {
      await Promise.all([loadModels(true), refreshConnectionBadge(false), refreshConventionsState()]);
      refreshEmptyHeroIfVisible();
    },
  });
  initEffortPicker({ getModelChoice, onEffortChanged: (eff) => setComposerEffort(eff) });
  initSubagents({
    onNotify: showToast,
    getModelChoice,
    onOpenSubagentsTab: () => openConnect('subagents'),
    onOrchestratorModelChanged: () => loadModels(false),
    onActivated: (sa) => {
      if (sa.rigor) setRigorPreset(sa.rigor);
      if (sa.reasoning_effort) setReasoningEffort(sa.reasoning_effort);
      showToast(`Active subagent: ${sa.name}`);
    },
  });
  renderGuide();
  initModelPicker({
    onNotify: showToast,
    onOpenConnect: () => openConnect('providers'),
    onEffortSync: (eff, efforts) => {
      setAllowedEfforts(efforts);
      setReasoningEffort(eff, { silent: true });
    },
    onModelSelected: (c) => {
      if (Array.isArray(c?.efforts)) setAllowedEfforts(c.efforts);
      if (c && c.effort !== undefined) setReasoningEffort(c.effort, { silent: true });
    },
  });

  initLatexCanvas({
    onNotify: showToast,
    ensureSession: ctx.ensureActiveSession,
    onPendingSave: (id, approvals) => recoverSaveApproval(ctx, id, approvals),
  });
  initInvestigation({
    create: () => ctx.createAndSelectSession({ mode: 'investigation' }),
    open: async (id) => {
      const navigation = ctx.getNavigationRevision();
      await ctx.refreshSessionList();
      if (navigation === ctx.getNavigationRevision()) await ctx.selectSession(id, { focus: true });
    },
    useQuestion: (question) => setComposerPrompt(question, true),
    requestOptions: () => {
      const choice = getModelChoice();
      if (choice) return getComposerOptions(choice);
      openConnect('providers');
      throw new Error(noModelReason() || 'Connect a model to run the investigation.');
    },
    send: ctx.handleSendPrompt,
    openSource: (id, anchor) => openSessionSource(id, anchor.source_id, anchor.path, anchor),
    setBusy: setComposerBusy,
    onNotify: showToast,
  });
  initDagCanvas({
    onDagCount: (n) => { state.tabCounts.dag = n; updateCanvasTabCounts(state.tabCounts); },
    onForkCreated: async (newId, open) => {
      const navigation = ctx.getNavigationRevision();
      await ctx.refreshSessionList();
      if (open && navigation === ctx.getNavigationRevision() && !ctx.projectsVisible()) {
        state.railFilterMode = 'active';
        await ctx.selectSession(newId, { focus: true });
      }
      showToast(`Forked session ${newId}`);
    },
    onExplainStep: (entry) => {
      activateCanvasTab('tab-sidetalk', el.shell);
      const deps = Array.isArray(entry.depends_on) && entry.depends_on.length ? ` (building on ${entry.depends_on.join(', ')})` : '';
      askInExplain(`Explain proof step ${entry.entry_id}${deps} in detail: give the intuition, fill in all intermediate steps, and justify why it follows from its assumptions.`);
    },
    onPromoteStep: (entry) => promoteProjectStep(state.activeSessionId, state.activeProjectId, entry),
    onNarrativeReady: (md) => { appendAssistantMessage(md); showToast('Proof narrative added to stream.'); },
    onNotify: showToast,
  });
  initSourcesAndSidetalk({
    onNotify: showToast,
    onSelectStepRef: inspectStepInCanvas,
    onConventionsPromoted: (resp) => refreshConventionsState(resp && resp.pinned_conventions),
    onPromoteToComposer: (txt) => setComposerPrompt(txt, true),
    onAddToProjectLibrary: addSessionSourceToLibrary,
    onCountsChange: ({ sources, sidetalk }) => {
      Object.assign(state.tabCounts, { sources, sidetalk });
      updateCanvasTabCounts(state.tabCounts);
    },
  });
  initFormalLibrary({ onNotify: showToast });

  return { inspectStepInCanvas };
}

export function showPendingApproval(d) {
  setComposerBusy(true);
  setStreamStatus('Awaiting Approval', 'warn');
  const card = renderApprovalCard(d);
  if (card && d.caller === 'user:canvas') {
    if (window.innerWidth <= 1120) setDrawerOpen('canvas', false);
    card.querySelector('button')?.focus({ preventScroll: true });
    card.scrollIntoView({ block: 'nearest' });
  }
}

export function recoverSaveApproval(ctx, id, approvals) {
  if (id !== ctx.state.activeSessionId) return;
  for (const item of approvals) {
    if (item.caller === 'user:canvas' && !document.querySelector(`.approval-card[data-call-id="${CSS.escape(item.call_id)}"]`)) showPendingApproval(item);
  }
}

export function presentTurnError(reason, prompt) {
  const detail = String(reason || 'Unknown failure');
  const stopped = /stopped by (?:the )?user/i.test(detail);
  setStreamStatus(stopped ? 'Stopped' : 'Error', stopped ? 'warn' : 'err');
  finishLivePipeline(stopped ? 'stopped' : 'error', null);
  appendWarningLine(stopped ? 'Turn stopped.' : `Turn failed. ${detail}`, prompt
    ? { label: 'Reuse prompt', onClick: () => reuseComposerPrompt(prompt) }
    : null);
}

export async function refreshSessionRoute(ctx, id) {
  if (ctx.state.activeSessionId !== id) return;
  const selection = ctx.getSessionSelection();
  try {
    const sess = await api.getSession(id);
    if (selection === ctx.getSessionSelection()) { applySession(id, sess); setComposerRoute(sess.route || null); }
  } catch { /* ignore */ }
}

export function connectSessionSse(ctx, id) {
  ctx.closeSse();
  const { state, el } = ctx;
  const selection = ctx.getSessionSelection();
  let interrupted = false;
  let recoveredRevision = -1;
  let latestPrompt = '';
  const isAct = () => selection === ctx.getSessionSelection() && state.activeSessionId === id && state.eventSource === source;
  const source = api.openSessionEvents(id, {
    open: async () => {
      if (!isAct() || !interrupted) return;
      interrupted = false;
      const revision = ctx.getTurnRevision();
      const titleRevision = ctx.getTitleRevision();
      try {
        const sess = await api.getSession(id);
        if (!isAct() || interrupted || revision !== ctx.getTurnRevision()) return;
        showInvestigationSession(id, sess);
        if (titleRevision === ctx.getTitleRevision()) renderMathTextInto(el.sessionTitle, sess.title || id);
        if (sess.running || sess.pending_approvals?.length || sess.pending_checkpoints?.length) {
          const approvals = sess.pending_approvals || [];
          const checkpoints = sess.pending_checkpoints || [];
          approvals.forEach(showPendingApproval);
          const messageStream = document.getElementById('message-stream');
          checkpoints.forEach((cp) => renderCheckpointCard(messageStream, id, cp, checkpointOpts(ctx, id)));
          setComposerBusy(true);
          setStreamStatus(
            approvals.length ? 'Awaiting Approval' : checkpoints.length ? 'Awaiting Input' : 'Running...',
            approvals.length || checkpoints.length ? 'warn' : 'accent',
          );
          return;
        }
        recoveredRevision = revision;
        resetLiveTurnState();
        renderSessionStream(id, sess);
        setComposerBusy(false);
        applySession(id, sess);
        setComposerRoute(sess.route || null);
        renderSessionGrantsPill(el.grantsPill, sess.session_grants || []);
        const last = (sess.events || []).findLast((e) => [
          'session.start', 'session.resume', 'session.abort', 'session.end',
        ].includes(e.kind));
        if (last?.kind === 'session.abort') {
          presentTurnError(last.payload?.reason, sess.messages?.findLast((m) => m.role === 'user')?.text);
        } else {
          setStreamStatus('Ready', 'ok');
          finishLivePipeline('ok', sess.stats);
        }
        ctx.clearSubmittedTurnIf(id);
        await Promise.all([ctx.refreshSessionList(), refreshWorkspaceFiles(id), refreshDag(id), loadSessionSources(id)]);
      } catch (err) {
        if (isAct() && revision === ctx.getTurnRevision()) showToast(`Could not refresh the chat. ${err.message}`);
      }
    },
    error: () => {
      if (!isAct()) return;
      interrupted = true;
      setStreamStatus(source.readyState === EventSource.CLOSED ? 'Disconnected' : 'Reconnecting...', 'warn');
    },
    text_delta: (d) => { if (!isAct()) return; setComposerBusy(true); setStreamStatus('Streaming...', 'accent'); updatePipelineFromEvent('solver_stream', d); handleTextDelta(d); },
    thinking_delta: (d) => { if (!isAct()) return; setComposerBusy(true); handleThinkingDelta(d); },
    round_reset: (d) => { if (!isAct()) return; setStreamStatus('Revising...', 'accent'); updatePipelineFromEvent('round_reset', d); handleRoundReset(); },
    tool_trace: (d) => { if (!isAct()) return; updatePipelineFromEvent('tool_trace', d); handleToolTrace(d); },
    approval_requested: (d) => {
      if (!isAct()) return;
      showPendingApproval(d);
      document.dispatchEvent(new CustomEvent('research:approvals', { detail: { sessionId: id, waiting: true } }));
    },
    approval_resolved: async (d) => {
      if (!isAct() || !d || d.auto_approved) return;
      resolveApprovalCard(d.call_id, d.approved, Boolean(d.approve_for_session));
      const waiting = d.pending_approvals ? 'Awaiting Approval' : d.pending_checkpoints ? 'Awaiting Input' : '';
      const running = d.running !== false;
      setComposerBusy(Boolean(waiting) || running);
      setStreamStatus(waiting || (running ? 'Running...' : 'Ready'), waiting ? 'warn' : running ? 'accent' : 'ok');
      document.dispatchEvent(new CustomEvent('research:approvals', { detail: { sessionId: id, waiting: Boolean(d.pending_approvals) } }));
      if (d.approve_for_session) {
        try {
          const s = await api.getSession(id);
          if (isAct()) renderSessionGrantsPill(el.grantsPill, s.session_grants || []);
        } catch { /* ignore */ }
      }
    },
    checkpoint_requested: (d) => {
      if (!isAct() || !d) return;
      setComposerBusy(true);
      setStreamStatus('Awaiting Input', 'warn');
      renderCheckpointCard(document.getElementById('message-stream'), id, d, checkpointOpts(ctx, id));
    },
    claim_review_started: () => {
      if (!isAct()) return;
      setComposerBusy(true);
      setStreamStatus('Reviewing claim…', 'accent');
    },
    claim_review_finished: (d) => {
      if (!isAct()) return;
      const waiting = d?.pending_approvals ? 'Awaiting Approval' : d?.pending_checkpoints ? 'Awaiting Input' : '';
      setComposerBusy(Boolean(waiting));
      setStreamStatus(waiting || 'Ready', waiting ? 'warn' : 'ok');
    },
    checkpoint_resolved: (d) => {
      if (!isAct() || !d) return;
      setStreamStatus('Running...', 'accent');
      resolveCheckpointCard(document.getElementById('message-stream'), d.checkpoint_id, d);
    },
    steer_queued: (d) => {
      if (isAct() && d) appendSteerBadge(document.getElementById('message-stream'), d.text);
    },
    dag_updated: (d) => { if (!isAct()) return; updatePipelineFromEvent('dag_updated', d); refreshDag(id); },
    session_event: (d) => {
      if (!isAct()) return;
      if (d?.kind === 'session.title' && typeof d.data?.title === 'string') {
        ctx.bumpTitleRevision();
        const session = state.sessions.find((candidate) => candidate.id === id);
        if (session) session.title = d.data.title;
        renderMathTextInto(el.sessionTitle, d.data.title);
        ctx.renderSessionList();
        ctx.refreshSessionList();
      }
      if (d?.kind === 'session.start' || d?.kind === 'session.resume') {
        recoveredRevision = -1;
        latestPrompt = d.data?.prompt || '';
      }
      if (d?.kind === 'literature.fetched' || d?.kind === 'source.ingested') loadSessionSources(id);
      if (d?.kind?.startsWith('investigation.') || d?.kind === 'source.ingested') refreshInvestigation(id);
      updatePipelineFromEvent('session_event', d);
      if (d && d.kind === 'vendor.builtin_tool') appendWarningLine(formatBuiltinToolWarning(d.data || {}));
    },
    turn_complete: async (d) => {
      if (!isAct() || recoveredRevision === ctx.getTurnRevision()) return;
      ctx.bumpTurnRevision();
      ctx.clearSubmittedTurnIf(id);
      latestPrompt = '';
      finalizeLiveThinking();
      try {
        const sess = await api.getSession(id);
        if (!isAct()) return;
        const msgs = Array.isArray(sess?.messages) ? sess.messages : [];
        showInvestigationSession(id, sess);
        const lastMsg = msgs.length > 0 ? msgs[msgs.length - 1] : null;
        renderSessionGrantsPill(el.grantsPill, sess.session_grants || []);
        if (d && d.text) {
          finalizeLiveAssistant(d.text, lastMsg?.role === 'assistant' ? lastMsg : null);
          resetLiveTurnState();
        } else if (lastMsg?.role === 'assistant') {
          resetLiveTurnState();
          renderSessionStream(id, sess);
        } else {
          finalizeLiveAssistant('');
          resetLiveTurnState();
        }
        applySession(id, sess);
        setComposerRoute(sess.route || null);
        finishLivePipeline('ok', sess && sess.stats);
      } catch {
        if (!isAct()) return;
        finalizeLiveAssistant((d && d.text) || '');
        resetLiveTurnState();
        finishLivePipeline('ok', null);
      }
      if (isAct()) {
        setComposerBusy(false);
        setStreamStatus('Ready', 'ok');
        await Promise.all([ctx.refreshSessionList(), refreshWorkspaceFiles(id), refreshDag(id), loadSessionSources(id)]);
      } else await ctx.refreshSessionList();
    },
    turn_error: (d) => {
      if (!isAct() || recoveredRevision === ctx.getTurnRevision()) return;
      ctx.bumpTurnRevision();
      finalizeLiveThinking();
      finalizeLiveOnError();
      resetLiveTurnState();
      setComposerBusy(false);
      const prompt = ctx.consumeSubmittedPrompt(id) || latestPrompt;
      presentTurnError(d?.error || d?.message, prompt);
      latestPrompt = '';
      ctx.refreshSessionList();
      refreshSessionRoute(ctx, id);
      refreshInvestigation(id);
    },
  });
  state.eventSource = source;
}
