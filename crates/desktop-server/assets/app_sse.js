// Live SSE stream controller, reconnect reconciliation, pending approval recovery,
// and auxiliary workbench module wiring (extracted from app.js).
import * as api from '/assets/api.js';
import { initInvestigation, showInvestigationSession, refreshInvestigation } from '/assets/investigation.js';
import { renderMathTextInto } from '/assets/math.js';
import {
  appendAssistantMessage, appendWarningLine, finalizeLiveAssistant, finalizeLiveOnError, finalizeLiveThinking,
  handleRoundReset, handleTextDelta, handleThinkingDelta, handleToolTrace, refreshEmptyHeroIfVisible,
  renderApprovalCard, renderSessionStream, resetLiveTurnState, resolveApprovalCard, setStreamStatus,
} from '/assets/stream.js';
import { getComposerOptions, reuseComposerPrompt, setComposerBusy, setComposerPrompt, setComposerRoute } from '/assets/composer.js';
import { applySession, getModelChoice, initModelPicker, loadModels, noModelReason, setComposerEffort } from '/assets/model_picker.js';
import { initConnect, openConnect } from '/assets/connect.js';
import { initEffortPicker, setAllowedEfforts, setReasoningEffort } from '/assets/effort_picker.js';
import { renderGuide } from '/assets/guide.js';
import { initSubagents, loadSubagents } from '/assets/subagents.js';
import { initLatexCanvas, refreshWorkspaceFiles } from '/assets/canvas_latex.js';
import { initDagCanvas, refreshDag } from '/assets/canvas_dag.js';
import { askInExplain, initSourcesAndSidetalk, loadSessionSources, openSessionSource } from '/assets/canvas_sources.js';
import { promoteProjectStep } from '/assets/projects.js';
import { addSessionSourceToLibrary } from '/assets/project_library.js';
import { appendSteerBadge, renderCheckpointCard, resolveCheckpointCard } from '/assets/hitl.js';
import {
  finishLivePipeline, refreshConnectionBadge, refreshConventionsState, setDrawerOpen,
  setRigorPreset, updateCanvasTabCounts, updatePipelineFromEvent,
} from '/assets/workbench.js';
import { formatBuiltinToolWarning, renderSessionGrantsPill, showToast } from '/assets/session_rail.js';

export function initAuxPanels(ctx) {
  initConnect({
    onNotify: showToast,
    onRefreshModels: () => loadModels(true),
    onTabOpened: (tab) => {
      if (tab === 'subagents') loadSubagents();
      else if (tab === 'guide') renderGuide();
      else if (tab === 'models') globalThis.__reSearchModelSettings?.loadModelSettings?.(false);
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
      setReasoningEffort(eff, { silent: true, persist: false });
    },
    onModelSelected: (c) => {
      if (Array.isArray(c?.efforts)) setAllowedEfforts(c.efforts);
      if (c && c.effort !== undefined) setReasoningEffort(c.effort, { silent: true, persist: false });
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
    useQuestion: (question) => reuseComposerPrompt(question),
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
    onDagCount: (n) => {
      ctx.state.tabCounts.dag = n;
      updateCanvasTabCounts(ctx.state.tabCounts);
    },
    onForkCreated: async (newId, open) => {
      const navigation = ctx.getNavigationRevision();
      await ctx.refreshSessionList();
      if (open && navigation === ctx.getNavigationRevision() && !ctx.projectsVisible()) {
        ctx.state.railFilterMode = 'active';
        await ctx.selectSession(newId, { focus: true });
      }
      showToast(`Forked session ${newId}`);
    },
    onExplainStep: (entry) => {
      ctx.activateTab('tab-sidetalk');
      const deps = Array.isArray(entry.depends_on) && entry.depends_on.length ? ` (building on ${entry.depends_on.join(', ')})` : '';
      askInExplain(`Explain proof step ${entry.entry_id}${deps} in detail: give the intuition, fill in all intermediate steps, and justify why it follows from its assumptions.`);
    },
    onPromoteStep: (entry) => promoteProjectStep(ctx.state.activeSessionId, ctx.state.activeProjectId, entry),
    onNarrativeReady: (md) => { appendAssistantMessage(md); showToast('Proof narrative added to stream.'); },
    onNotify: showToast,
  });
  initSourcesAndSidetalk({
    onNotify: showToast,
    onSelectStepRef: ctx.inspectStepInCanvas,
    onConventionsPromoted: (resp) => refreshConventionsState(resp && resp.pinned_conventions),
    onPromoteToComposer: (txt) => setComposerPrompt(txt, true),
    onAddToProjectLibrary: addSessionSourceToLibrary,
    onCountsChange: ({ sources, sidetalk }) => {
      Object.assign(ctx.state.tabCounts, { sources, sidetalk });
      updateCanvasTabCounts(ctx.state.tabCounts);
    },
  });
}

export async function handleArchiveSessionAction(ctx, sess, nextArchived) {
  try {
    await api.archiveSession(sess.id, nextArchived);
    await ctx.refreshSessionList();
    showToast(nextArchived ? `Archived "${sess.title || sess.id}"` : `Restored "${sess.title || sess.id}"`);
    if (nextArchived && ctx.getActiveSessionId() === sess.id && ctx.state.railFilterMode === 'active') {
      const next = ctx.getSessions().find((s) => !s.archived);
      if (next && !ctx.projectsVisible()) await ctx.selectSession(next.id);
      else ctx.resetToBlankState();
    } else if (ctx.getActiveSessionId() === sess.id && !ctx.projectsVisible()) {
      await ctx.selectSession(sess.id);
    }
  } catch (err) {
    showToast(`Archive failed: ${err.message}`);
  }
}

export async function handleSteerTurnAction(ctx, sessionId, text) {
  if (ctx.getActiveSessionId() !== sessionId) throw new Error('The selected chat changed.');
  await api.postSteer(sessionId, text);
}

export async function handleStopTurnAction(ctx) {
  const id = ctx.getActiveSessionId();
  if (!id) return false;
  if (ctx.isSendingTurn?.(id)) {
    ctx.requestStopDuringSend?.();
    setStreamStatus('Stopping...', 'warn');
    return true;
  }
  const selection = ctx.getSelection();
  const revision = ctx.getTurnRevision();
  try {
    setStreamStatus('Stopping...', 'warn');
    await api.stopTurn(id);
    return true;
  } catch (err) {
    if (selection === ctx.getSelection() && revision === ctx.getTurnRevision()) {
      setStreamStatus('Running...', 'accent');
      showToast(`Could not stop the turn. ${err.message}`);
    }
    return false;
  }
}

export async function handleRevokeGrantsAction(ctx) {
  const id = ctx.getActiveSessionId();
  const selection = ctx.getSelection();
  if (!id) return;
  try {
    await api.revokeSessionGrants(id);
    if (selection === ctx.getSelection()) renderSessionGrantsPill(ctx.el.grantsPill, []);
    showToast('Session tool approvals reset — next tool call will ask again.');
  } catch (err) {
    showToast(`Could not reset approvals: ${err.message}`);
  }
}

export function checkpointOpts(ctx, id) {
  return {
    onResolved: () => { if (ctx.getActiveSessionId() === id) setStreamStatus('Running...', 'accent'); },
    onNotify: showToast,
  };
}

export function showPendingApproval(d) {
  setComposerBusy(true);
  setStreamStatus('Awaiting Approval', 'warn');
  const explore = globalThis.__reSearchModeStages?.getExploreController?.();
  if (d?.session && explore?.getState?.()?.sessionId === d.session) {
    explore.handleSseEvent('approval_requested', d);
    return;
  }
  const card = renderApprovalCard(d);
  if (card && d.caller === 'user:canvas') {
    if (window.innerWidth <= 1120) setDrawerOpen('canvas', false);
    card.querySelector('button')?.focus({ preventScroll: true });
    card.scrollIntoView({ block: 'nearest' });
  }
}

export function recoverSaveApproval(ctx, id, approvals) {
  if (id !== ctx.getActiveSessionId()) return;
  for (const item of approvals) {
    if (item.caller === 'user:canvas' && !document.querySelector(`.approval-card[data-call-id="${CSS.escape(item.call_id)}"]`)) {
      showPendingApproval(item);
    }
  }
}

export function presentTurnError(ctx, reason, prompt) {
  const detail = String(reason || 'Unknown failure');
  const stopped = /stopped by (?:the )?user/i.test(detail);
  setStreamStatus(stopped ? 'Stopped' : 'Error', stopped ? 'warn' : 'err');
  finishLivePipeline(stopped ? 'stopped' : 'error', null);
  if (!ctx.isPipelineAllowed()) {
    const bar = document.getElementById('pipeline-bar');
    if (bar) bar.hidden = true;
  }
  appendWarningLine(
    stopped ? 'Turn stopped.' : `Turn failed. ${detail}`,
    prompt ? { label: 'Reuse prompt', onClick: () => reuseComposerPrompt(prompt) } : null,
  );
}

export async function refreshSessionRoute(ctx, id) {
  if (ctx.getActiveSessionId() !== id) return;
  const selection = ctx.getSelection();
  try {
    const sess = await api.getSession(id);
    if (selection === ctx.getSelection()) {
      applySession(id, sess);
      setComposerRoute(sess.route || null);
    }
  } catch { /* ignore */ }
}

export function connectSessionSse(ctx, id) {
  ctx.closeSse();
  const selection = ctx.getSelection();
  let interrupted = false;
  let recoveredRevision = -1;
  let latestPrompt = '';
  const invRefreshDebounceMs = Number.isFinite(Number(ctx.investigationRefreshDebounceMs))
    ? Number(ctx.investigationRefreshDebounceMs) : 1000;
  let invRefreshTimer = null;
  const isAct = () => selection === ctx.getSelection() && ctx.getActiveSessionId() === id && ctx.getEventSource() === source;
  const cancelInvRefresh = () => {
    if (invRefreshTimer) { clearTimeout(invRefreshTimer); invRefreshTimer = null; }
  };
  const scheduleInvRefresh = () => {
    cancelInvRefresh();
    invRefreshTimer = setTimeout(() => {
      invRefreshTimer = null;
      if (isAct()) refreshInvestigation(id);
    }, invRefreshDebounceMs);
  };
  const updatePipeline = (kind, payload) => {
    if (ctx.isPipelineAllowed()) updatePipelineFromEvent(kind, payload);
  };
  const finishPipeline = (outcome, stats) => {
    if (ctx.isPipelineAllowed()) {
      finishLivePipeline(outcome, stats);
    } else {
      finishLivePipeline(outcome, null);
      const bar = document.getElementById('pipeline-bar');
      if (bar) bar.hidden = true;
    }
  };

  const source = api.openSessionEvents(id, {
    open: async () => {
      if (!isAct() || !interrupted) return;
      interrupted = false;
      const revision = ctx.getTurnRevision();
      const titleRevision = ctx.getTitleRevision();
      try {
        const sess = await api.getSession(id);
        if (!isAct() || interrupted || revision !== ctx.getTurnRevision()) return;
        ctx.applyModeChrome(sess.mode);
        showInvestigationSession(id, sess);
        if (titleRevision === ctx.getTitleRevision()) {
          const nextTitle = sess.title || id;
          if (ctx.el.sessionTitle?.dataset) ctx.el.sessionTitle.dataset.rawTitle = String(nextTitle).trim();
          renderMathTextInto(ctx.el.sessionTitle, nextTitle);
        }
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
        renderSessionGrantsPill(ctx.el.grantsPill, sess.session_grants || []);
        const last = (sess.events || []).findLast((e) => [
          'session.start', 'session.resume', 'session.abort', 'session.end',
        ].includes(e.kind));
        if (last?.kind === 'session.abort') {
          presentTurnError(ctx, last.payload?.reason, sess.messages?.findLast((m) => m.role === 'user')?.text);
        } else {
          setStreamStatus('Ready', 'ok');
          finishPipeline('ok', sess.stats);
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
      const closedState = typeof EventSource !== 'undefined' ? EventSource.CLOSED : 2;
      if (source.readyState === closedState) {
        setStreamStatus('Disconnected', 'warn');
        const probe = typeof ctx.fetch === 'function' ? ctx.fetch : (typeof fetch === 'function' ? fetch : null);
        if (probe) {
          const tok = typeof api.getCsrfToken === 'function' ? api.getCsrfToken() : '';
          const headers = tok ? { 'X-ReSearch-Token': tok } : {};
          void Promise.resolve(probe(`/api/sessions/${encodeURIComponent(id)}`, { credentials: 'same-origin', headers }))
            .then((resp) => {
              if (!isAct() || resp?.status !== 401) return;
              const msg = 'Session token expired — reopen from re-search desktop';
              setStreamStatus(msg, 'err');
              showToast(msg);
            })
            .catch(() => {});
        }
      } else {
        setStreamStatus('Reconnecting...', 'warn');
      }
    },
    text_delta: (d) => { if (!isAct()) return; setComposerBusy(true); setStreamStatus('Streaming...', 'accent'); updatePipeline('solver_stream', d); handleTextDelta(d); },
    thinking_delta: (d) => { if (!isAct()) return; setComposerBusy(true); handleThinkingDelta(d); },
    round_reset: (d) => { if (!isAct()) return; setStreamStatus('Revising...', 'accent'); updatePipeline('round_reset', d); handleRoundReset(); },
    tool_trace: (d) => { if (!isAct()) return; updatePipeline('tool_trace', d); handleToolTrace(d); },
    approval_requested: (d) => {
      if (!isAct()) return;
      showPendingApproval(d);
      document.dispatchEvent(new CustomEvent('research:approvals', { detail: { sessionId: id, waiting: true } }));
    },
    approval_resolved: async (d) => {
      if (!isAct() || !d || d.auto_approved) return;
      const explore = globalThis.__reSearchModeStages?.getExploreController?.();
      if (explore?.getState?.()?.sessionId === id) explore.handleSseEvent('approval_resolved', d);
      resolveApprovalCard(d.call_id, d.approved, Boolean(d.approve_for_session));
      const waiting = d.pending_approvals ? 'Awaiting Approval' : d.pending_checkpoints ? 'Awaiting Input' : '';
      const running = d.running !== false;
      setComposerBusy(Boolean(waiting) || running);
      setStreamStatus(waiting || (running ? 'Running...' : 'Ready'), waiting ? 'warn' : running ? 'accent' : 'ok');
      document.dispatchEvent(new CustomEvent('research:approvals', { detail: { sessionId: id, waiting: Boolean(d.pending_approvals) } }));
      if (d.approve_for_session) {
        try {
          const s = await api.getSession(id);
          if (isAct()) renderSessionGrantsPill(ctx.el.grantsPill, s.session_grants || []);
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
    dag_updated: (d) => { if (!isAct()) return; updatePipeline('dag_updated', d); refreshDag(id); },
    session_event: (d) => {
      if (!isAct()) return;
      if (d?.kind === 'session.title' && typeof d.data?.title === 'string') {
        ctx.bumpTitleRevision();
        const session = ctx.getSessions().find((candidate) => candidate.id === id);
        if (session) session.title = d.data.title;
        if (ctx.el.sessionTitle?.dataset) ctx.el.sessionTitle.dataset.rawTitle = String(d.data.title).trim();
        renderMathTextInto(ctx.el.sessionTitle, d.data.title);
        ctx.renderSessionList();
        ctx.refreshSessionList();
      }
      if (d?.kind === 'session.start' || d?.kind === 'session.resume') {
        recoveredRevision = -1;
        latestPrompt = d.data?.prompt || '';
        // F22: a new leg (Continue, repair round) shows the rail's Run badge. The live event proves the run,
        // so mark the row locally (re-arms the rail poll) instead of fetching /api/sessions mid-turn.
        globalThis.__reSearchSessionRail?.setRunning?.(id, true);
      }
      if (d?.kind === 'literature.fetched' || d?.kind === 'source.ingested') loadSessionSources(id);
      if (d?.kind?.startsWith('investigation.') || d?.kind === 'source.ingested') {
        cancelInvRefresh();
        refreshInvestigation(id);
      } else if (d?.kind === 'model.request') {
        scheduleInvRefresh();
      }
      if (d?.kind?.startsWith('idea.') || d?.kind?.startsWith('evidence.')) {
        globalThis.__reSearchModeStages?.getExploreController?.()?.handleSseEvent?.({
          kind: d.kind,
          payload: d.payload ?? d.data ?? {},
        });
      }
      updatePipeline('session_event', d);
      if (d && d.kind === 'vendor.builtin_tool') appendWarningLine(formatBuiltinToolWarning(d.data || {}));
    },
    turn_complete: async (d) => {
      if (!isAct() || recoveredRevision === ctx.getTurnRevision()) return;
      cancelInvRefresh();
      ctx.bumpTurnRevision();
      ctx.clearSubmittedTurnIf(id);
      latestPrompt = '';
      finalizeLiveThinking();
      try {
        const sess = await api.getSession(id);
        if (!isAct()) return;
        ctx.applyModeChrome(sess.mode);
        const msgs = Array.isArray(sess?.messages) ? sess.messages : [];
        showInvestigationSession(id, sess);
        const lastMsg = msgs.length > 0 ? msgs[msgs.length - 1] : null;
        renderSessionGrantsPill(ctx.el.grantsPill, sess.session_grants || []);
        if (d && d.text) {
          finalizeLiveAssistant(d.text, lastMsg?.role === 'assistant' ? lastMsg : null, sess);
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
        finishPipeline('ok', sess && sess.stats);
      } catch {
        if (!isAct()) return;
        finalizeLiveAssistant((d && d.text) || '');
        resetLiveTurnState();
        finishPipeline('ok', null);
      }
      if (isAct()) {
        setComposerBusy(false);
        setStreamStatus('Ready', 'ok');
        await Promise.all([ctx.refreshSessionList(), refreshWorkspaceFiles(id), refreshDag(id), loadSessionSources(id)]);
      } else await ctx.refreshSessionList();
    },
    turn_error: (d) => {
      if (!isAct() || recoveredRevision === ctx.getTurnRevision()) return;
      cancelInvRefresh();
      ctx.bumpTurnRevision();
      finalizeLiveThinking();
      finalizeLiveOnError();
      resetLiveTurnState();
      setComposerBusy(false);
      const prompt = ctx.consumeSubmittedPrompt(id) || latestPrompt;
      presentTurnError(ctx, d?.error || d?.message, prompt);
      latestPrompt = '';
      ctx.refreshSessionList();
      refreshSessionRoute(ctx, id);
      refreshInvestigation(id);
    },
  });
  ctx.setEventSource(source);
}
