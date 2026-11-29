// Center conversational stream: session transcript controller, incremental Markdown+KaTeX
// streaming lifecycle, structured tool trace updates, and inline approval cards.
import * as api from '/assets/api.js';
import { escapeHtml, highlightPython, highlightUnifiedDiff } from '/assets/math.js';
import { renderRichBlock, renderRichInline, renderRichStream } from '/assets/rich_render.js';
import { linkStepCitations } from '/assets/step_cites.js';
import { extractTextLineCites, linkLineCitations } from '/assets/paper_cites.js';
import { buildStructuredTraceCard } from '/assets/trace_cards.js';
import {
  attachAssistantFooterCards, buildAssistantMessageRow, buildEmptyHero, buildLiveAssistantRow,
  buildThinkingAccordion, buildUserMessageRow, buildWarningRow, initWorkedExample,
} from '/assets/stream_turns.js';

let streamEl = null;
let statusPillEl = null;
let currentSessionId = null;
let currentSessionPayload = null;
let onPromptPick = null;
let onNotify = null;
let onInspectStep = null;
let onOpenLineCite = null;
let attachClaimTrace = null;
let onRecoveryAction = null;
let onOpenConnect = null;
let onOpenProjects = null;
let onOpenInvestigation = null;
let getSetupInfo = null;
let liveStreamText = '';
let liveRenderPending = false;
let followStreamEnd = true;
const liveThinking = new WeakMap();

export function initStream(opts = {}) {
  streamEl = document.getElementById('message-stream');
  streamEl?.addEventListener('scroll', () => {
    followStreamEnd = streamEl.scrollHeight - streamEl.clientHeight - streamEl.scrollTop <= 24;
  }, { passive: true });
  statusPillEl = document.getElementById('stream-status-pill');
  onPromptPick = opts.onPromptPick || null;
  onNotify = opts.onNotify || null;
  onInspectStep = opts.onInspectStep || null;
  onOpenLineCite = opts.onOpenLineCite || null;
  attachClaimTrace = opts.attachClaimTrace || null;
  onRecoveryAction = opts.onRecoveryAction || null;
  onOpenConnect = opts.onOpenConnect || null;
  onOpenProjects = opts.onOpenProjects || null;
  onOpenInvestigation = opts.onOpenInvestigation || null;
  getSetupInfo = opts.getSetupInfo || null;
  initWorkedExample();
}

export function setStreamStatus(text, tone = '') {
  if (!statusPillEl) return;
  statusPillEl.textContent = text;
  statusPillEl.className = `badge${tone ? ' ' + tone : ''}`;
}

function getInnerContainer() {
  if (!streamEl) return null;
  let inner = streamEl.querySelector('.stream-inner');
  if (!inner) {
    streamEl.replaceChildren();
    inner = document.createElement('div');
    inner.className = 'stream-inner';
    streamEl.appendChild(inner);
  }
  return inner;
}

export function scrollToBottom() {
  if (streamEl && followStreamEnd) streamEl.scrollTop = streamEl.scrollHeight;
}

function renderEmptyHero(inner) {
  inner.appendChild(buildEmptyHero({
    getSetupInfo, onOpenConnect, onOpenInvestigation, onOpenProjects, onPromptPick,
  }));
}

function clearHeroIfPresent() {
  const inner = getInnerContainer();
  if (!inner) return null;
  const hero = inner.querySelector('.empty-hero');
  if (hero) hero.remove();
  return inner;
}

function resolvePrimarySourceRef(sess) {
  const mode = String(sess?.mode || '').trim().toLowerCase();
  if (!sess || (mode !== 'investigate' && mode !== 'investigation')) return null;
  const sources = Array.isArray(sess.sources) ? sess.sources : [];
  const pinnedId = sess.investigation?.source_id;
  const source = sources.find((s) => s?.source_id === pinnedId) || sources[0];
  const path = source?.primary_path || source?.files?.[0];
  return source?.source_id && path ? { source_id: source.source_id, path } : null;
}

function resolveLineCiteCites(sess, text, msgMeta) {
  const src = resolvePrimarySourceRef(sess);
  if (!src) return null;
  if (Array.isArray(msgMeta?.cites)) return { src, cites: msgMeta.cites };
  const answers = Array.isArray(sess?.investigation?.answers) ? sess.investigation.answers : [];
  const matched = answers.find((a) =>
    (msgMeta?.seq != null && a?.request_seq != null && Number(a.request_seq) === Number(msgMeta.seq))
    || (msgMeta?.seq != null && a?.seq != null && Number(a.seq) === Number(msgMeta.seq))
    || (a?.text && (a.text === text || (text.length > 24000 && text.startsWith(a.text)))));
  if (Array.isArray(matched?.cites)) return { src, cites: matched.cites };
  return { src, cites: extractTextLineCites(text) };
}

function applyCiteLinkers(body, text, msgMeta = null) {
  if (!body) return;
  linkStepCitations(body, onInspectStep);
  if (onOpenLineCite) {
    const resolved = resolveLineCiteCites(currentSessionPayload, text, msgMeta);
    if (resolved?.cites?.length) {
      linkLineCitations(body, resolved.cites, (start, end) => onOpenLineCite(currentSessionId, resolved.src, start, end));
    }
  }
}

export function renderSessionStream(sessionId, sessionPayload) {
  const scrollTop = streamEl?.scrollTop ?? 0;
  if (sessionId !== currentSessionId) followStreamEnd = true;
  currentSessionId = sessionId;
  currentSessionPayload = sessionPayload && typeof sessionPayload === 'object' ? sessionPayload : null;
  liveStreamText = '';
  liveRenderPending = false;
  const inner = getInnerContainer();
  if (!inner) return;
  inner.replaceChildren();

  const messages = Array.isArray(sessionPayload?.messages) ? sessionPayload.messages : [];
  const traces = Array.isArray(sessionPayload?.traces) ? sessionPayload.traces : [];
  const pending = Array.isArray(sessionPayload?.pending_approvals) ? sessionPayload.pending_approvals : [];
  const pendingCps = Array.isArray(sessionPayload?.pending_checkpoints) ? sessionPayload.pending_checkpoints : [];

  if (messages.length === 0 && traces.length === 0 && pending.length === 0 && pendingCps.length === 0) {
    renderEmptyHero(inner);
    return;
  }

  for (const msg of messages) {
    if ((msg.role || 'assistant') === 'user') {
      appendUserMessage(msg.text || msg.content || '');
    } else if (msg.role === 'warning') {
      appendWarningLine(msg.text || '');
    } else {
      appendAssistantMessage(msg.text || msg.content || '', msg.thinking || '', msg.tool_traces || [], msg);
    }
  }

  for (const req of pending) renderApprovalCard(req);
  if (followStreamEnd) scrollToBottom();
  else streamEl.scrollTop = scrollTop;
}

export function refreshEmptyHeroIfVisible() {
  const inner = getInnerContainer();
  const hero = inner?.querySelector('.empty-hero');
  if (!hero) return;
  const focused = hero.contains(document.activeElement) ? document.activeElement.textContent : null;
  inner.replaceChildren();
  renderEmptyHero(inner);
  if (focused) {
    const buttons = Array.from(inner.querySelectorAll('button'));
    (buttons.find((button) => button.textContent === focused) || buttons[0])?.focus({ preventScroll: true });
  }
}

export function appendUserMessage(text, { optimistic = false } = {}) {
  const inner = clearHeroIfPresent();
  if (!inner) return;
  inner.appendChild(buildUserMessageRow(text, { optimistic }));
  scrollToBottom();
}

export function confirmOptimisticUserMessage() {
  if (!streamEl) return;
  for (const row of streamEl.querySelectorAll('.msg-row.user[data-optimistic="true"]')) {
    delete row.dataset.optimistic;
  }
}

export function removeOptimisticUserMessage() {
  if (!streamEl) return;
  for (const row of streamEl.querySelectorAll('.msg-row.user[data-optimistic="true"]')) {
    row.remove();
  }
  const inner = streamEl.querySelector('.stream-inner');
  if (inner && inner.children.length === 0) renderEmptyHero(inner);
}

// A warning line in the transcript (for example a vendor CLI's built-in tool
// running outside re:Search's tools). Rendered safely via renderRichInline.
export function appendWarningLine(text, action = null) {
  const inner = clearHeroIfPresent();
  if (!inner) return;
  inner.appendChild(buildWarningRow(text, action));
  scrollToBottom();
}

export function appendAssistantMessage(text, thinkingText = '', toolTraces = [], msgMeta = null) {
  const inner = clearHeroIfPresent();
  if (!inner) return;
  const resolved = onOpenLineCite ? resolveLineCiteCites(currentSessionPayload, text, msgMeta) : null;
  const row = buildAssistantMessageRow(text, thinkingText, toolTraces, msgMeta, {
    sessionId: currentSessionId,
    onInspectStep,
    attachClaimTrace,
    onRecoveryAction,
    lineCiteCites: resolved?.cites || null,
    onOpenLineCite: resolved ? ((start, end) => onOpenLineCite(currentSessionId, resolved.src, start, end)) : null,
  });
  inner.appendChild(row);
  scrollToBottom();
}

function ensureLiveThinkingAccordion() {
  const inner = clearHeroIfPresent();
  if (!inner) return null;
  let acc = inner.querySelector('.thinking-accordion[data-live="true"]');
  if (!acc) {
    acc = buildThinkingAccordion('', [], onInspectStep);
    acc.dataset.live = 'true';
    acc.open = true;
    inner.appendChild(acc);
  }
  return acc;
}

export function handleThinkingDelta(data) {
  const delta = (data && (data.delta || data.text || '')) || '';
  if (!delta) return;
  const acc = ensureLiveThinkingAccordion();
  const notes = acc?.querySelector('.thinking-notes');
  if (!notes) return;
  let pending = liveThinking.get(notes);
  if (!pending) {
    pending = { text: notes.textContent, tail: null, timer: null };
    liveThinking.set(notes, pending);
  }
  pending.text += delta;
  if (!pending.tail) pending.tail = notes.appendChild(document.createTextNode(''));
  pending.tail.appendData(delta);
  clearTimeout(pending.timer);
  pending.timer = setTimeout(() => {
    if (notes.isConnected) renderThinkingNotes(notes);
  }, 180);
  scrollToBottom();
}

function renderThinkingNotes(notes) {
  const pending = liveThinking.get(notes);
  if (!pending?.tail) return;
  clearTimeout(pending.timer);
  renderRichInline(notes, pending.text, { preserveLineBreaks: true });
  pending.tail = null;
  scrollToBottom();
}

function ensureLiveAssistantBubble() {
  const inner = clearHeroIfPresent();
  if (!inner) return null;
  let row = inner.querySelector('.msg-row.assistant[data-live="true"]');
  if (!row) {
    row = buildLiveAssistantRow();
    inner.appendChild(row);
  }
  return row;
}

export function handleTextDelta(data) {
  const delta = (data && (data.delta || data.text || '')) || '';
  if (!delta) return;
  liveStreamText += delta;
  const row = ensureLiveAssistantBubble();
  if (!row || liveRenderPending) return;
  liveRenderPending = true;
  const renderNow = () => {
    liveRenderPending = false;
    if (!streamEl) return;
    const liveRow = streamEl.querySelector('.msg-row.assistant[data-live="true"]');
    if (!liveRow) return;
    const body = liveRow.querySelector('.msg-assistant-body');
    if (body) renderRichStream(body, liveStreamText);
    scrollToBottom();
  };
  if (typeof window !== 'undefined' && typeof window.requestAnimationFrame === 'function') {
    window.requestAnimationFrame(renderNow);
  } else {
    renderNow();
  }
}

export function resetLiveTurnState() {
  liveStreamText = '';
  liveRenderPending = false;
  if (!streamEl) return;
  for (const node of streamEl.querySelectorAll('.msg-row.assistant[data-live="true"], .thinking-accordion[data-live="true"]')) {
    delete node.dataset.live;
  }
}

export function handleRoundReset() {
  liveStreamText = '';
  liveRenderPending = false;
  if (!streamEl) return;
  for (const row of streamEl.querySelectorAll('.msg-row.assistant[data-live="true"]')) {
    row.remove();
  }
}

export function finalizeLiveAssistant(finalText, msgMeta = null, sessionPayload = null) {
  if (sessionPayload && typeof sessionPayload === 'object') currentSessionPayload = sessionPayload;
  const text = (finalText && String(finalText).trim()) ? String(finalText) : liveStreamText;
  liveStreamText = '';
  liveRenderPending = false;
  if (!streamEl) return;
  const liveRow = streamEl.querySelector('.msg-row.assistant[data-live="true"]');
  if (liveRow) {
    delete liveRow.dataset.live;
    if (text && text.trim()) {
      const body = liveRow.querySelector('.msg-assistant-body');
      if (body) {
        renderRichBlock(body, text);
        applyCiteLinkers(body, text, msgMeta);
      }
      if (msgMeta?.seq && msgMeta.text === text) attachClaimTrace?.(liveRow, text, msgMeta, currentSessionId);
      attachAssistantFooterCards(liveRow, msgMeta, { onInspectStep, onRecoveryAction });
      scrollToBottom();
    } else {
      liveRow.remove();
    }
    return;
  }
  if (text && text.trim()) {
    appendAssistantMessage(text, '', [], msgMeta);
  }
}

export function finalizeLiveOnError() {
  const partial = liveStreamText;
  liveStreamText = '';
  liveRenderPending = false;
  if (!streamEl) return;
  const liveRow = streamEl.querySelector('.msg-row.assistant[data-live="true"]');
  if (liveRow) {
    delete liveRow.dataset.live;
    if (!partial || !partial.trim()) {
      liveRow.remove();
    } else {
      const body = liveRow.querySelector('.msg-assistant-body');
      if (body) {
        renderRichBlock(body, partial);
        applyCiteLinkers(body, partial, null);
      }
    }
  }
}

export function handleToolTrace(data) {
  if (streamEl) {
    const liveRow = streamEl.querySelector('.msg-row.assistant[data-live="true"]');
    if (liveRow) {
      if (liveStreamText && liveStreamText.trim()) {
        const body = liveRow.querySelector('.msg-assistant-body');
        if (body) {
          renderRichBlock(body, liveStreamText);
          applyCiteLinkers(body, liveStreamText, null);
        }
      } else {
        liveRow.remove();
      }
      delete liveRow.dataset.live;
      liveStreamText = '';
      liveRenderPending = false;
    }
  }
  const acc = ensureLiveThinkingAccordion();
  if (!acc || !data) return;
  const list = acc.querySelector('.trace-list');
  const key = data.call_id || '';
  const existing = key ? list.querySelector(`[data-trace-key="${CSS.escape(key)}"]`) : null;
  const merged = { ...data };
  if (existing) {
    if ((!merged.tool || merged.tool === 'tool') && existing.dataset.toolName) {
      merged.tool = existing.dataset.toolName;
    }
    if (merged.args === undefined && existing.dataset.argsStr) {
      merged.args = existing.dataset.argsStr;
    }
  }
  const item = buildStructuredTraceCard(merged, { onInspectStep });
  if (existing) existing.replaceWith(item);
  else list.appendChild(item);
  const summarySpan = acc.querySelector('summary > span');
  if (summarySpan) {
    summarySpan.textContent = `Activity & reasoning (${list.children.length} tool call${list.children.length === 1 ? '' : 's'})`;
  }
  scrollToBottom();
}

export function finalizeLiveThinking() {
  if (!streamEl) return;
  for (const acc of streamEl.querySelectorAll('.thinking-accordion[data-live="true"]')) {
    renderThinkingNotes(acc.querySelector('.thinking-notes'));
    delete acc.dataset.live;
    if (followStreamEnd) acc.open = false;
  }
  scrollToBottom();
}

export function renderApprovalCard(req) {
  const inner = clearHeroIfPresent();
  if (!inner || !req) return;
  const callId = String(req.call_id || '');
  const existing = callId ? inner.querySelector(`.approval-card[data-call-id="${CSS.escape(callId)}"]`) : null;
  if (existing) return existing;

  const toolId = String(req.tool_id || req.tool || 'tool');
  const digest = String(req.digest || '');
  const scope = String(req.scope || 'once');
  const effect = String(req.effect || '');
  const allowSessionApprove = Boolean(req.allow_session_approve);
  const containmentBadge =
    req.contained || scope === 'worker-session'
      ? '<span class="badge ok">CONTAINED AppContainer</span>'
      : effect === 'network-read'
        ? '<span class="badge accent">Literature Read</span>'
        : effect === 'write-workspace'
          ? '<span class="badge accent">Workspace Edit</span>'
          : '<span class="badge warn">ONCE Approval</span>';

  const sessionHint = allowSessionApprove
    ? 'Tip: "Approve for Session" allows this capability for the rest of the chat.'
    : '';

  const editPreview = req.edit_preview || null;
  let previewHtml = '';
  if (editPreview && editPreview.unified_diff) {
    previewHtml = highlightUnifiedDiff(editPreview.unified_diff);
  } else {
    let argsObj = req.args;
    if (!argsObj && typeof req.canonical_args === 'string') {
      try { argsObj = JSON.parse(req.canonical_args); } catch { argsObj = null; }
    }
    if (argsObj && typeof argsObj.code === 'string') {
      previewHtml = highlightPython(argsObj.code);
    } else {
      previewHtml = `<span class="diff-line">${escapeHtml(req.canonical_args || JSON.stringify(argsObj || {}, null, 2))}</span>`;
    }
  }

  const card = document.createElement('div');
  card.className = 'approval-card';
  card.dataset.callId = callId;
  card.dataset.digest = digest;
  card.innerHTML = `
    <div class="approval-head">
      <div class="approval-meta">
        <strong>Approval Required: <code>${escapeHtml(toolId)}</code></strong>
        ${containmentBadge}
        ${editPreview && editPreview.rel_path ? `<span class="badge">${escapeHtml(editPreview.rel_path)}</span>` : ''}
      </div>
      <span class="digest-pill" title="${escapeHtml(digest)}">SHA-256 ${escapeHtml(digest.slice(0, 14))}…</span>
    </div>
    <div class="approval-preview">${previewHtml}</div>
    ${sessionHint ? `<div class="approval-session-hint">${escapeHtml(sessionHint)}</div>` : ''}
    <div class="approval-actions">
      <button type="button" class="pill-btn sm approval-decline-btn">Decline</button>
      ${
        allowSessionApprove
          ? '<button type="button" class="pill-btn sm approval-once-btn" title="Approve this single tool call only">Approve Once</button>' +
            '<button type="button" class="pill-btn sm primary approval-session-btn" title="Approve all calls of this capability in this chat session">Approve for Session</button>'
          : '<button type="button" class="pill-btn sm primary approval-approve-btn">Approve &amp; Run</button>'
      }
    </div>
  `;

  const declineBtn = card.querySelector('.approval-decline-btn');
  const onceBtn = card.querySelector('.approval-once-btn');
  const sessBtn = card.querySelector('.approval-session-btn');
  const approveBtn = card.querySelector('.approval-approve-btn');
  const allBtns = [declineBtn, onceBtn, sessBtn, approveBtn].filter(Boolean);

  const submitDecision = async (approved, approveForSession = false) => {
    if (!currentSessionId) return;
    for (const b of allBtns) b.disabled = true;
    try {
      await api.respondApproval(currentSessionId, callId, {
        digest,
        approved,
        approve_for_session: approveForSession,
      });
      resolveApprovalCard(callId, approved, approveForSession);
    } catch (err) {
      for (const b of allBtns) b.disabled = false;
      if (typeof onNotify === 'function') onNotify(`Approval error: ${err.message}`);
    }
  };
  declineBtn.addEventListener('click', () => submitDecision(false, false));
  if (onceBtn) onceBtn.addEventListener('click', () => submitDecision(true, false));
  if (sessBtn) sessBtn.addEventListener('click', () => submitDecision(true, true));
  if (approveBtn) approveBtn.addEventListener('click', () => submitDecision(true, false));

  inner.appendChild(card);
  scrollToBottom();
  return card;
}

export function resolveApprovalCard(callId, approved, approveForSession = false) {
  if (!streamEl) return;
  const card = streamEl.querySelector(`.approval-card[data-call-id="${CSS.escape(String(callId || ''))}"]`);
  if (!card) return;
  const actions = card.querySelector('.approval-actions');
  if (actions) {
    const badge = document.createElement('span');
    badge.className = approved ? 'badge ok' : 'badge err';
    badge.textContent = approved
      ? (approveForSession ? 'Approved for session' : 'Approved')
      : 'Declined';
    actions.replaceChildren(badge);
  }
}
