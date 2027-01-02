// Explore session page shell (package X4).
// Renders verbatim Idea card, 7-stage rail mapped through F9 run states, shared F6 run_bar.js
// cost line, no-model notice, empty/failure states, candidate list, and "Where I looked" skeleton.
// Zero innerHTML writes. Rule S8: zero "verified", "new", "novel", or "proved" strings in DOM.
import { createExploreConversation } from './idea_conversation.js';
import { decideIdeaApproval, getExploreSession, postIdeaOp } from './api_idea.js';
import {
  appendMathText, createAttachPdfHelper, mountExploreExportBar, renderExploreNotes, renderExploreApprovals,
  renderExploreConversationView, renderExploreViewToggle,
  renderIdleStartButton, stripOuterLatexWrapper,
} from './idea_actions.js';
import { executeExploreHandoff, fetchExploreHandoffsSafe, openChildSessionDefault, renderIdeaDirectionsSection } from './idea_directions.js';
import { openExplorePageImage, openExploreSource, renderIdeaMapSection } from './idea_map.js';
import { renderCandidateCards, renderCandidateList, renderSearchPlanApproval, renderWhereILooked } from './idea_search.js';
import { renderSharpenedIdeaCard } from './idea_sharpen_ui.js';
import {
  NO_MODEL_NOTICE, createInitialIdeaState, highlightSubclaimQuotes, ideaReducer, sanitizeRunReason,
  selectEmptyState, selectFilteredCandidates, selectRunBarModel, selectStageRail,
} from './idea_state.js';
import { createThreeStepModelPicker } from './model_picker_3step.js';
import { createRunBar } from './run_bar.js';
import { createBadge } from './ui_badge.js';

export { renderSharpenedIdeaCard };

const activeExplorePickers = new WeakMap();
const activeExploreExports = new WeakMap();

const STOPWORDS = new Set([
  'that', 'this', 'with', 'from', 'have', 'were', 'been', 'will', 'their', 'about', 'into',
  'when', 'what', 'which', 'where', 'than', 'then', 'them', 'they', 'some', 'such', 'only',
  'also', 'does', 'using', 'used', 'under', 'over', 'between', 'across', 'expect',
]);

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = String(text);
  return node;
}

export function extractHighlightTerms(view) {
  const structured = [];
  if (Array.isArray(view?.brief?.terms)) {
    for (const entry of view.brief.terms) {
      if (entry?.term) structured.push(String(entry.term));
      if (Array.isArray(entry?.aliases)) {
        for (const a of entry.aliases) structured.push(String(a));
      }
    }
  }
  if (Array.isArray(view?.terms)) {
    for (const t of view.terms) structured.push(String(typeof t === 'string' ? t : t?.text || ''));
  }
  if (structured.length > 0) {
    return Array.from(new Set(structured.map((s) => s.trim()).filter((s) => s.length >= 2))).slice(0, 16);
  }
  const text = String(view?.statement?.text || '');
  if (!text) return [];
  const words = text.split(/[^A-Za-z0-9_-]+/).map((w) => w.trim()).filter((w) => {
    if (w.length < 2 || STOPWORDS.has(w.toLowerCase())) return false;
    return w.length >= 4 || (w === w.toUpperCase() && /[A-Z]/.test(w));
  });
  return Array.from(new Set(words)).slice(0, 16);
}

/** Render the Explore session view cleanly into `hostEl` using safe DOM APIs only. */
export function renderExploreSession(hostEl, state, callbacks = {}) {
  if (!hostEl) return null;
  const view = state?.view || {};
  const shell = el('div', 'idea-session-shell');
  shell.setAttribute('data-idea-shell', 'true');

  // 1. Stage rail: Idea - Sharpen - Search - Triage - Read - Map - Directions (`explore.md` 3 & QA-05).
  const rawStagesById = new Map((Array.isArray(view.stages) ? view.stages : []).map((s) => [String(s?.id || ''), s]));
  const rail = el('nav', 'idea-stage-rail');
  rail.setAttribute('aria-label', 'Explore stages');
  rail.setAttribute('data-idea-section', 'stage-rail');
  for (const stage of selectStageRail(state)) {
    const rawRec = rawStagesById.get(stage.id);
    const isOfflineSearch =
      stage.id === 'search'
      && (Boolean(view.offline) || rawRec?.stored_state === 'offline')
      && (!stage.runStateKey || stage.runStateKey === 'done');
    const pill = el('div', 'idea-stage-pill');
    pill.setAttribute('data-stage-id', stage.id);
    pill.setAttribute('data-stage-state', isOfflineSearch ? 'offline' : (stage.runStateKey || 'idle'));
    const badgeSpec = isOfflineSearch
      ? { text: String(rawRec?.run_state_label || 'Offline'), icon: 'pause', tone: 'muted' }
      : { text: stage.runStateLabel, icon: stage.icon, tone: stage.tone };
    pill.append(el('strong', '', stage.label), createBadge(badgeSpec));
    rail.append(pill);
  }
  shell.append(rail);

  // 1b. Explore | Conversation view toggle (QA-46).
  const activeView = callbacks.activeView === 'conversation' ? 'conversation' : 'explore';
  if (typeof callbacks.onSwitchView === 'function' || activeView === 'conversation') {
    shell.append(renderExploreViewToggle(activeView, callbacks.onSwitchView));
  }

  const pending = state?.pendingApprovals || [];
  renderExploreApprovals(shell, pending, callbacks.onDecide, Boolean(view.offline));

  // 2. Shared F6 run_bar.js cost line + idle Start button (`explore.md` 3 & QA-47).
  const runBarHost = el('div', 'idea-run-bar-host');
  runBarHost.setAttribute('data-idea-section', 'run-bar');
  const rbModel = selectRunBarModel(state);
  createRunBar(runBarHost, rbModel, { onStop: callbacks.onStop, onContinue: callbacks.onContinue, onRetry: callbacks.onRetry });
  const startBtn = renderIdleStartButton(rbModel, view, {
    hasModel: Boolean(state?.hasModel),
    hasSelectedModel: Boolean(callbacks.modelChoice?.provider && callbacks.modelChoice?.model),
    busy: Boolean(state?.busy),
    onStart: callbacks.onContinue,
  });
  if (startBtn) runBarHost.append(startBtn);
  const noMatches = view.offline && view.sharpened_idea && !view.candidates?.length && !view.next_stage;
  if (activeView === 'explore' && noMatches && rbModel.state === 'idle') {
    const row = el('div', 'idea-controls-row');
    row.append(el('span', 'idea-card-meta', 'No library matches. You can still work through the idea with your model.'));
    const discuss = el('button', 'pill-btn primary sm', 'Test the idea');
    discuss.type = 'button';
    discuss.addEventListener('click', () => callbacks.onSwitchView?.('conversation',
      'Use my sharpened idea and assumptions to work through one concrete example. What could disprove the claim, and what should I check next?'));
    row.append(discuss);
    shell.append(row, el('div', 'idea-card-meta', rbModel.costLine));
  } else if (activeView === 'explore') {
    shell.append(runBarHost);
    if (view.sharpen_notes) renderExploreNotes(shell, view.sharpen_notes, callbacks);
  } else {
    shell.append(el('div', 'idea-card-meta', rbModel.costLine));
  }
  // F20: a failed Start/Continue shows next to the run bar, in both views.
  if (state?.error) {
    const errBanner = el('div', 'idea-banner idea-banner--err');
    errBanner.setAttribute('data-idea-banner', 'error');
    errBanner.setAttribute('role', 'alert');
    errBanner.append(createBadge({ text: 'Error', icon: 'error', tone: 'err' }), el('span', '', sanitizeRunReason(state.error)));
    shell.append(errBanner);
  }

  activeExplorePickers.get(hostEl)?.destroy?.();
  activeExplorePickers.delete(hostEl);
  const modelBarHost = el('div', 'idea-model-bar');
  modelBarHost.setAttribute('data-idea-section', 'model-picker');
  const picker = createThreeStepModelPicker(modelBarHost, {
    testIdPrefix: 'explore-session-model', allowEmpty: true, allowCli: true, modelValueMode: 'key',
    ...(callbacks.providers !== undefined ? { providers: callbacks.providers } : {}),
    value: callbacks.modelChoice || { provider: '', model: '', effort: '' },
    onChange: (sel) => { if (typeof callbacks.onModelChange === 'function') callbacks.onModelChange(sel); },
  });
  activeExplorePickers.set(hostEl, picker);
  shell.append(modelBarHost);

  activeExploreExports.get(hostEl)?.destroy?.();
  activeExploreExports.delete(hostEl);
  // 3. No-model banner (`explore.md` 3).
  if (!state?.hasModel) {
    const notice = el('div', 'idea-banner idea-banner--notice');
    notice.setAttribute('data-idea-banner', 'no-model');
    notice.setAttribute('role', 'status');
    notice.append(createBadge({ text: 'No model', icon: 'info', tone: 'info' }), el('span', '', String(view.no_model_notice || NO_MODEL_NOTICE)));
    shell.append(notice);
  }

  if (activeView === 'conversation') {
    const convUi = renderExploreConversationView(shell, {
      sessionId: state?.sessionId, onSwitchView: callbacks.onSwitchView,
      messages: callbacks.messages ?? view.conversation,
      chatCitations: callbacks.chatCitations ?? view.chat_citations,
      streamingText: callbacks.streamingText, chatBusy: Boolean(callbacks.chatBusy), chatError: callbacks.chatError,
      draftText: callbacks.draftText, onDraftChange: callbacks.onDraftChange,
      hasModel: Boolean(state?.hasModel),
      hasSelectedModel: Boolean(callbacks.modelChoice?.provider && callbacks.modelChoice?.model),
      selectedNodeLabel: callbacks.selectedNodeLabel,
      onSend: callbacks.onSendMessage, onOpenSource: callbacks.onOpenSource, onOpenPageImage: callbacks.onOpenPageImage, katex: callbacks.katex,
    });
    callbacks.onChatMount?.(convUi);
    hostEl.replaceChildren(shell);
    return shell;
  }

  // 4. Notice / error / empty-or-failure state banner (`explore.md` 3).
  if (state?.notice) {
    const noteBanner = el('div', 'idea-banner idea-banner--notice');
    noteBanner.setAttribute('data-idea-banner', 'status-notice');
    noteBanner.setAttribute('role', 'status');
    noteBanner.append(createBadge({ text: 'Status', icon: 'info', tone: 'info' }), el('span', '', sanitizeRunReason(state.notice)));
    shell.append(noteBanner);
  }

  const emptyState = selectEmptyState(state);
  if (emptyState && !(noMatches && rbModel.state === 'idle' && emptyState.code === 'offline_library_only')) {
    const toneClass = emptyState.code === 'all_services_failed' || emptyState.code === 'stage_failed' ? 'idea-banner--err' : 'idea-banner--warn';
    const banner = el('div', `idea-banner ${toneClass}`);
    banner.setAttribute('data-empty-state', emptyState.code);
    banner.setAttribute('role', 'status');
    const left = el('div', 'idea-candidate-badges');
    left.append(
      createBadge({ text: emptyState.code === 'offline_library_only' ? 'Offline' : 'Notice', icon: emptyState.canRetry ? 'error' : 'warn', tone: emptyState.canRetry ? 'err' : 'warn' }),
      el('span', '', emptyState.message),
    );
    banner.append(left);
    if (emptyState.canRetry && typeof callbacks.onRetry === 'function') {
      const retryBtn = el('button', 'pill-btn sm', 'Retry');
      retryBtn.type = 'button';
      retryBtn.addEventListener('click', () => callbacks.onRetry());
      banner.append(retryBtn);
    }
    shell.append(banner);
  }

  // 5. Verbatim Idea card with stripped outer wrapper, inline math, and highlighted subclaim quotes (QA-58, 3-17.5).
  const stmt = view.statement;
  const sharpened = view.sharpened_idea || view.brief || null;
  const ideaCard = el('section', 'idea-verbatim-card');
  ideaCard.setAttribute('data-idea-section', 'idea-card');
  const ideaHead = el('div', 'idea-card-head');
  ideaHead.append(el('h3', 'idea-card-title', `Idea (rev ${Number(stmt?.rev || 1)})`), createBadge({ text: 'you', icon: 'user', tone: 'neutral' }));
  ideaCard.append(ideaHead);
  if (!stmt?.text && state?.busy) {
    const loadingEl = el('p', 'idea-card-meta idea-loading-note', 'Loading idea statement…');
    loadingEl.setAttribute('role', 'status');
    ideaCard.append(loadingEl);
  } else {
    const ideaTextEl = el('p', 'idea-verbatim-text');
    const rawIdeaText = stmt?.text ? stripOuterLatexWrapper(stmt.text) : 'No idea statement recorded.';
    for (const seg of highlightSubclaimQuotes(rawIdeaText, sharpened?.subclaims)) {
      const holder = seg.subclaimId ? document.createElement('mark') : document.createElement('span');
      if (seg.subclaimId) {
        holder.className = 'idea-quote-mark';
        holder.setAttribute('data-subclaim-id', seg.subclaimId);
        holder.title = seg.subclaimId;
      }
      appendMathText(holder, seg.text, callbacks.katex);
      ideaTextEl.appendChild(holder);
    }
    ideaCard.append(ideaTextEl);
  }
  if (view.map_stale) ideaCard.append(createBadge({ text: 'Map stale after revision', icon: 'warn', tone: 'warn' }));
  shell.append(ideaCard);

  // 5b. "Sharpened idea" card (NEVER the word "brief" on screen — `00-overview.md` 3.2 row 18).
  const hasSynthesis = Boolean(
    (Array.isArray(view.map?.nodes) && view.map.nodes.length > 0)
    || (Array.isArray(view.verdicts?.verdicts) && view.verdicts.verdicts.length > 0)
    || (Array.isArray(view.directions) && view.directions.length > 0),
  );
  if (sharpened) {
    const sharpenedCard = renderSharpenedIdeaCard(sharpened, {
      answers: view.question_answers,
      draft: callbacks.sharpenDraft,
      onDraftChange: callbacks.onSharpenDraftChange,
      collapsedByDefault: hasSynthesis && !callbacks.sharpenDraft,
      onSave: callbacks.onSaveAnswer,
      onPlan: view.offline ? null : callbacks.onPlan,
    });
    if (sharpenedCard) shell.append(sharpenedCard);
  }

  // 5c. Search plan approval card via shared read-only `approval_card.js` (package X7).
  const effectiveApproval = pending.length ? null : view.plan_approval;
  if (effectiveApproval) {
    const planCard = renderSearchPlanApproval(effectiveApproval, { onAllowGrant: callbacks.onAllowGrant, onDenyGrant: callbacks.onDenyGrant });
    if (planCard) shell.append(planCard);
  }

  // 6. Candidate list (`idea_search.js`) + hidden Attach PDF helper (QA-59).
  let effectiveAttachPdf = callbacks.onAttachPdf;
  if (!effectiveAttachPdf && typeof callbacks.onAttachPdfPayload === 'function') {
    const attachHelper = createAttachPdfHelper(shell, { onAttach: callbacks.onAttachPdfPayload });
    effectiveAttachPdf = (paperKey) => attachHelper.trigger(paperKey);
    callbacks.onAttachHelperMount?.(attachHelper);
  }
  const candidates = selectFilteredCandidates(state);
  const terms = extractHighlightTerms(view);
  const onSaveReadingList = callbacks.onSaveReadingList
    || (callbacks.onSaveAnswer ? (reading_list) => callbacks.onSaveAnswer({ reading_list }) : null);
  const onTogglePauseBeforeReading = callbacks.onTogglePauseBeforeReading
    || (callbacks.onSaveAnswer ? (pause_before_reading) => callbacks.onSaveAnswer({ pause_before_reading }) : null);
  shell.append(
    renderCandidateList(candidates, {
      highlightTerms: terms, filters: state?.filters, onFilterChange: callbacks.onFilterChange,
      triage: view.triage, papers: view.papers, maxPapers: view.budget?.max_papers,
      pauseBeforeReading: Boolean(view.pause_before_reading),
      onSaveReadingList, onTogglePauseBeforeReading,
      onAttachPdf: effectiveAttachPdf, onCitedSince: callbacks.onCitedSince,
    }),
  );

  // 7. Live "Where I looked" panel (`idea_search.js`, QA-51).
  const wil = view.where_i_looked;
  const hasRetryableProvider = Array.isArray(wil?.providers) && wil.providers.some((p) => p?.retryable);
  const hasCiteNet = Boolean(wil?.citation_expansion?.seeds || wil?.citation_net?.unread_core_citations?.length
    || wil?.citation_net?.cited_since_runs?.length || wil?.round2?.eligible
    || (wil?.round2?.status && wil.round2.status !== 'idle') || wil?.round2?.thin_statements?.length);
  const collapseWhere = hasSynthesis && !hasRetryableProvider && !hasCiteNet;
  const whereEl = renderWhereILooked(wil, {
    hideHeading: collapseWhere, onRetryService: callbacks.onRetryService, onCitedSince: callbacks.onCitedSince,
    onRunRound2: callbacks.onRunRound2, onSearchMoreNode: callbacks.onSearchMoreNode,
  });
  if (collapseWhere) {
    const whereDetails = el('details', 'idea-where-disclosure');
    const whereSummary = el('summary', 'idea-card-head idea-card-summary');
    whereSummary.append(el('span', 'idea-card-title', 'Where I looked'));
    whereDetails.append(whereSummary, whereEl);
    shell.append(whereDetails);
  } else {
    shell.append(whereEl);
  }

  // 8. Map & verdict UI + 9. Directions cards & F7 hand-over buttons.
  shell.append(renderIdeaMapSection(view, callbacks));
  shell.append(renderIdeaDirectionsSection(view, callbacks));
  if (state?.sessionId) {
    activeExploreExports.set(hostEl, mountExploreExportBar(shell, {
      sessionId: state.sessionId, fetchFn: callbacks.fetchFn, urlApi: callbacks.urlApi, scheduleRevoke: callbacks.scheduleRevoke,
    }));
  }

  hostEl.replaceChildren(shell);
  return shell;
}

/** Stateful Explore session controller coordinating REST ops, focus-safe filters, Conversation, and SSE updates. */
export function createExploreSessionController(hostEl, deps = {}) {
  const fetchSession = deps.getExploreSession || getExploreSession;
  const runOp = deps.postIdeaOp || postIdeaOp;
  const sendApproval = deps.decideIdeaApproval || decideIdeaApproval;
  let state = createInitialIdeaState({ hasModel: Boolean(deps.hasModel) });
  let modelChoice = { provider: String(deps.modelChoice?.provider || ''), model: String(deps.modelChoice?.model || ''), effort: String(deps.modelChoice?.effort || '') };
  let loadSeq = 0;
  let selectedMapNodeId = null;
  let selectedMapNodeLabel = null;
  let handoffsView = null;
  let sharpenDraft = null;
  let activeAttachHelper = null;
  const chat = createExploreConversation(deps, {
    render, onEvent: handleSseEvent, reload: loadSession, fetchSession,
    modelPayload: () => ({ ...modelPayload(), ...(selectedMapNodeId ? { node_id: selectedMapNodeId } : {}) }),
  });

  function patchCandidateCardsOnly() {
    const countEl = hostEl?.querySelector?.('[data-idea-candidate-count="true"]');
    const oldCards = hostEl?.querySelector?.('[data-idea-candidate-cards="true"]');
    const section = hostEl?.querySelector?.('[data-idea-section="candidates"]');
    if (!section || !oldCards) return false;
    const filtered = selectFilteredCandidates(state);
    if (countEl) countEl.textContent = `Candidates (${filtered.length})`;
    const freshCards = renderCandidateCards(filtered, extractHighlightTerms(state.view), {
      triage: state.view?.triage, papers: state.view?.papers, maxPapers: state.view?.budget?.max_papers,
      onSaveReadingList: (reading_list) => void invokeOp('answer', { reading_list }),
      onAttachPdf: deps.onAttachPdf || ((pk) => activeAttachHelper?.trigger?.(pk)),
      onCitedSince: deps.onCitedSince || ((p) => void invokeOp('cited-since', p || {})),
    });
    const idx = Array.isArray(section.children) ? section.children.indexOf(oldCards) : -1;
    if (typeof oldCards.replaceWith === 'function') { oldCards.replaceWith(freshCards); return true; }
    if (idx >= 0 && Array.isArray(section.children)) { section.children.splice(idx, 1, freshCards); return true; }
    return false;
  }

  function dispatch(action, { candidatesOnly = false } = {}) {
    if (action?.type === 'SET_IDEA_VIEW' && action.sessionId && action.sessionId !== state.sessionId) {
      selectedMapNodeId = null;
      selectedMapNodeLabel = null;
      handoffsView = null;
      sharpenDraft = null;
    }
    const next = ideaReducer(state, action);
    if (next === state) return;
    state = next;
    if (sharpenDraft) {
      const curRev = Number(state.view?.statement?.rev || 1);
      const curSh = state.view?.sharpened_idea || state.view?.brief;
      const curBase = String(curSh?.restatement || '');
      if (!curSh || curRev !== sharpenDraft.ideaRev || curBase !== sharpenDraft.baseRestatement) {
        sharpenDraft = null;
      }
    }
    if (candidatesOnly && patchCandidateCardsOnly()) return;
    render();
  }

  function updateSharpenDraft(patch) {
    if (!patch || typeof patch !== 'object') return;
    const curSh = state.view?.sharpened_idea || state.view?.brief;
    if (!curSh) return;
    const ideaRev = Number(state.view?.statement?.rev || 1);
    const baseRestatement = String(curSh.restatement || '');
    if (!sharpenDraft || sharpenDraft.ideaRev !== ideaRev || sharpenDraft.baseRestatement !== baseRestatement) {
      sharpenDraft = { ideaRev, baseRestatement, queries: {}, answers: {} };
    }
    if (patch.restatement !== undefined) sharpenDraft.restatement = String(patch.restatement);
    if (patch.queryKey !== undefined) sharpenDraft.queries[patch.queryKey] = String(patch.queryValue ?? '');
    if (patch.answerId !== undefined) sharpenDraft.answers[patch.answerId] = String(patch.answerValue ?? '');
  }

  function runHandoff(payload) {
    const sid = state.sessionId;
    if (!sid) return Promise.resolve(null);
    return executeExploreHandoff({
      sessionId: sid, payload, invokeOp, getExploreHandoffsFn: deps.getExploreHandoffs,
      onHandoffsUpdated: (next) => { if (state.sessionId === sid) { handoffsView = next; render(); } },
      onOpenChildSession: deps.onOpenChildSession || openChildSessionDefault,
    });
  }

  function captureActiveField() {
    const active = typeof document !== 'undefined' ? document.activeElement : null;
    if (!active) return null;
    const qKey = typeof active.getAttribute === 'function' ? active.getAttribute('data-sharpen-query-key') : null;
    const chatInput = hostEl?.querySelector?.('.idea-chat-input');
    const restateInput = hostEl?.querySelector?.('[data-sharpen-field="restatement"]');
    let selector = null;
    if (chatInput && active === chatInput) selector = '.idea-chat-input';
    else if (restateInput && active === restateInput) selector = '[data-sharpen-field="restatement"]';
    else if (qKey) selector = `input[data-sharpen-query-key="${qKey.replace(/"/g, '\\"')}"]`;
    if (!selector) return null;
    return { selector, range: [active.selectionStart, active.selectionEnd] };
  }

  function render() {
    const focusSnap = captureActiveField();
    renderExploreSession(hostEl, state, {
      ...(deps.providers !== undefined ? { providers: deps.providers } : {}),
      modelChoice, sharpenDraft, onSharpenDraftChange: updateSharpenDraft, ...chat.props(),
      onDecide: async (req, approved, forSession) => {
        const sid = state.sessionId;
        if (!sid || (req.session && req.session !== sid)) return;
        await sendApproval(sid, req.call_id, {
          digest: req.digest, approved, approve_for_session: approved && forSession && req.allow_session_approve === true,
        });
        if (state.sessionId === sid) handleSseEvent('approval_resolved', req);
      },
      onAttachHelperMount: (helper) => { activeAttachHelper = helper; },
      onAttachPdf: deps.onAttachPdf, onAttachPdfPayload: (attach_pdf) => void invokeOp('read', { attach_pdf }),
      onCitedSince: deps.onCitedSince || ((payload) => void invokeOp('cited-since', payload || {})),
      onRunRound2: deps.onRunRound2 || (() => void invokeOp('round2', {})), // F20: `provider` there is a literature service
      onSearchMoreNode: deps.onSearchMoreNode || ((node_id) => void invokeOp('more', { node_id })),
      fetchFn: deps.fetchFn, urlApi: deps.urlApi, scheduleRevoke: deps.scheduleRevoke, katex: deps.katex,
      onModelChange: (sel) => {
        modelChoice = { provider: String(sel?.provider || ''), model: String(sel?.model || ''), effort: String(sel?.effort || '') };
        if (typeof deps.onModelChange === 'function') deps.onModelChange({ ...modelChoice });
      },
      onFilterChange: (patch) => dispatch({ type: 'SET_FILTER', patch }, { candidatesOnly: true }),
      onStop: () => void invokeOp('stop'), onContinue: () => void handleContinueClick(), onRetry: () => void handleRetryClick(),
      onSaveAnswer: async (payload) => { const res = await invokeOp('answer', payload); if (res) { sharpenDraft = null; render(); } },
      onPlan: () => void invokeOp('plan', {}),
      onRetryService: (provider) => void invokeOp('search', { provider }), onNote: (payload) => void invokeOp('note', payload),
      onRemap: (payload) => void invokeOp('map', payload || {}), initialSelectedNodeId: selectedMapNodeId, selectedNodeLabel: selectedMapNodeLabel,
      onSelectNode: (node) => { selectedMapNodeId = node?.id || null; selectedMapNodeLabel = node?.label || null; deps.onSelectNode?.(node); },
      onOpenSource: deps.onOpenSource || ((target) => void openExploreSource(state.sessionId, target)),
      onOpenPageImage: deps.onOpenPageImage || ((target) => void openExplorePageImage(hostEl, state.sessionId, target)),
      handoffs: handoffsView, onOpenChildSession: deps.onOpenChildSession || openChildSessionDefault,
      onOpenInSolve: deps.onOpenInSolve || (({ direction_id }) => void runHandoff({ action: 'open_in_solve', direction_id })),
      onInvestigatePaper: deps.onInvestigatePaper || (({ paper_key, node_id }) => void runHandoff({ action: 'investigate_paper', paper_key, node_id })),
      onAllowGrant: async (grant) => {
        if (grant?.call_id && state.sessionId) {
          const res = await sendApproval(state.sessionId, grant.call_id, { approved: true, digest: grant.digest || '', approve_for_session: grant.kind === 'session_capability' });
          return { approved: Boolean(res?.ok !== false && res?.approved !== false) };
        }
        void invokeOp('search', {});
        return { approved: false };
      },
      onDenyGrant: async (grant) => {
        if (grant?.call_id && state.sessionId) { await sendApproval(state.sessionId, grant.call_id, { approved: false, digest: grant.digest || '' }); return; }
        await invokeOp('stop', {});
      },
    });
    if (focusSnap) {
      const field = hostEl?.querySelector?.(focusSnap.selector);
      field?.focus?.({ preventScroll: true });
      if (focusSnap.range[0] != null && focusSnap.range[1] != null) field?.setSelectionRange?.(...focusSnap.range);
    }
  }

  function modelPayload() {
    if (!modelChoice.provider || !modelChoice.model) return {};
    return { provider: modelChoice.provider, model: modelChoice.model, ...(modelChoice.effort ? { reasoning_effort: modelChoice.effort } : {}) };
  }

  async function handleContinueClick() {
    const rb = selectRunBarModel(state);
    const atCap = rb.state === 'paused' && (state.view?.budget?.state === 'stopped_at_cap'
      || (state.view?.stages || []).some((s) => s.stored_state === 'stopped_at_cap'));
    return invokeOp('continue', atCap ? { extra_queries: 6, extra_papers: 2, extra_model_calls: 6, ...modelPayload() } : modelPayload());
  }

  async function handleRetryClick() { return invokeOp('continue', modelPayload()); }

  async function invokeOp(op, payload = {}) {
    const sid = state.sessionId;
    if (!sid) return null;
    const seq = loadSeq;
    dispatch({ type: 'SET_ERROR', error: null });
    dispatch({ type: 'SET_NOTICE', notice: null });
    dispatch({ type: 'SET_BUSY', busy: true });
    try {
      const res = await runOp(sid, op, payload);
      if (seq !== loadSeq || state.sessionId !== sid) return null;
      if (res && res.idea) { chat.sync(sid, res, res.idea); dispatch({ type: 'SET_IDEA_VIEW', sessionId: sid, view: res.idea }); }
      return res;
    } catch (err) {
      if (seq !== loadSeq || state.sessionId !== sid) return null;
      if (err?.status >= 500 && op === 'continue') {
        // A failed exchange can still consume budget and save public model notes.
        const data = await fetchSession(sid).catch(() => null);
        if (seq !== loadSeq || state.sessionId !== sid) return null;
        if (data?.idea) {
          chat.sync(sid, data, data.idea);
          dispatch({ type: 'SET_IDEA_VIEW', sessionId: sid, view: data.idea });
          if (data.idea.run_bar?.state === 'failed') return null;
        }
      }
      if (err?.status === 501) dispatch({ type: 'SET_NOTICE', notice: err.message });
      else dispatch({ type: 'SET_ERROR', error: err?.message || `Operation ${op} failed` });
      return null;
    } finally {
      if (seq === loadSeq && state.sessionId === sid) dispatch({ type: 'SET_BUSY', busy: false });
    }
  }

  async function loadSession(sessionId, hasModel, snapshot = null) {
    const seq = ++loadSeq;
    if (hasModel !== undefined) state = ideaReducer(state, { type: 'SET_HAS_MODEL', hasModel });
    dispatch({ type: 'SET_BUSY', busy: true });
    try {
      const data = snapshot || await fetchSession(sessionId);
      if (seq !== loadSeq) return null;
      const meta = data?.meta || data;
      if (sessionId !== state.sessionId && meta?.default_provider && meta?.default_model) {
        modelChoice = { provider: String(meta.default_provider), model: String(meta.default_model), effort: String(meta.reasoning_effort || '') };
      }
      chat.sync(sessionId, data, data?.idea);
      dispatch({ type: 'SET_IDEA_VIEW', sessionId, view: data?.idea || null, pendingApprovals: data?.pending_approvals });
      void fetchExploreHandoffsSafe(sessionId, deps.getExploreHandoffs).then((next) => {
        if (!next || seq !== loadSeq || state.sessionId !== sessionId) return;
        const prevJson = JSON.stringify(handoffsView);
        const nextJson = JSON.stringify(next);
        const hasItems = Array.isArray(next?.handoffs) ? next.handoffs.length > 0 : Boolean(handoffsView);
        handoffsView = next;
        if (prevJson !== nextJson && hasItems) render();
      });
      return data;
    } catch (err) {
      if (seq !== loadSeq) return null;
      dispatch({ type: 'SET_ERROR', error: err?.message || 'Could not load Explore session' });
      return null;
    } finally {
      if (seq === loadSeq) dispatch({ type: 'SET_BUSY', busy: false });
    }
  }

  function setSessionView(sessionId, view, hasModel) {
    loadSeq += 1;
    if (hasModel !== undefined) state = ideaReducer(state, { type: 'SET_HAS_MODEL', hasModel });
    chat.sync(sessionId, null, view);
    dispatch({ type: 'SET_IDEA_VIEW', sessionId, view });
  }

  function handleSseEvent(kindOrEnvelope, maybePayload) {
    const kind = kindOrEnvelope && typeof kindOrEnvelope === 'object' ? kindOrEnvelope.kind : kindOrEnvelope;
    const payload = kindOrEnvelope && typeof kindOrEnvelope === 'object'
      ? (kindOrEnvelope.payload ?? kindOrEnvelope.data ?? {})
      : (maybePayload || {});
    if (!kind || (payload.session && payload.session !== state.sessionId)) return;
    if (kind === 'idea.chat_citations') {
      chat.addCitations(payload);
      return;
    }
    const previous = state;
    dispatch({ type: 'APPLY_SSE_EVENT', kind, payload });
    if (kind === 'approval_requested' && state !== previous) {
      hostEl.querySelector?.('.approval-card[data-call-id]')?.scrollIntoView?.({ block: 'nearest' });
    }
  }

  function destroy() {
    loadSeq += 1;
    chat.destroy();
    activeExplorePickers.get(hostEl)?.destroy?.();
    activeExplorePickers.delete(hostEl);
    activeExploreExports.get(hostEl)?.destroy?.();
    activeExploreExports.delete(hostEl);
  }

  return {
    loadSession, setSessionView, handleSseEvent, invokeOp, destroy,
    resetFilters: () => dispatch({ type: 'RESET_FILTERS' }),
    getModelChoice: () => ({ ...modelChoice }),
    getState: () => state,
  };
}
