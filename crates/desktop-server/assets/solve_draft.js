// Solve unverified-draft & actionable stop-cause panel.
// Shown when a Solve run stopped/paused without a finished result sheet (or has prior leg prose
// while running), across live runs, reloads, partially completed runs, and historical ledgers.
// Zero `innerHTML` writes; every untrusted string uses `textContent` or safe KaTeX rich rendering.

import { renderRichBlock, renderRichInline } from './rich_render.js';
import { BORDER_DASHED, createBadge, formatModelText } from './ui_badge.js';

export const UNVERIFIED_DRAFT_LABEL = 'Unverified draft';
export const UNVERIFIED_DRAFT_NOTICE =
  'Model prose below has not been recorded as proof steps or checked by the host.';

function el(doc, tag, className, text) {
  const node = doc.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function renderRich(node, text, katex, block = false) {
  const kx = katex ?? globalThis.window?.katex;
  if (typeof kx?.renderToString === 'function') (block ? renderRichBlock : renderRichInline)(node, text, { katex: kx });
  else node.textContent = String(text ?? '');
}

function formatCharCount(n) {
  const count = Math.max(0, Math.floor(Number(n) || 0));
  return `${count.toLocaleString('en-US')} char${count === 1 ? '' : 's'}`;
}

function renderReplyBody(doc, reply, katex) {
  const body = el(doc, 'div', 'solve-draft-reply-body rich-prose');
  body.setAttribute('data-testid', 'solve-draft-reply-body');
  const formatted = formatModelText(String(reply?.text || '').trim(), { isVerdict: false });
  renderRich(body, formatted, katex, true);
  return body;
}

function renderReplyMeta(reply) {
  const leg = Number(reply?.leg) > 0 ? `Leg ${Math.floor(Number(reply.leg))}` : 'Model reply';
  const chars = formatCharCount(reply?.chars ?? String(reply?.text || '').length);
  const trunc = reply?.truncated ? ' · clipped for display' : '';
  return `${leg} · ${chars}${trunc} · unverified model prose`;
}

export function renderSolveUnverifiedDraft(doc, draft, opts = {}) {
  if (!draft || typeof draft !== 'object') return null;

  const stop = draft.stop_cause && typeof draft.stop_cause === 'object' ? draft.stop_cause : null;
  const activity = draft.activity && typeof draft.activity === 'object' ? draft.activity : null;
  const replies = Array.isArray(draft.replies)
    ? draft.replies.filter((r) => r && typeof r.text === 'string' && r.text.trim())
    : [];
  const hasStopText = Boolean(String(stop?.headline || '').trim());
  if (!hasStopText && replies.length === 0) return null;

  const sec = el(doc, 'section', 'solve-unverified-draft');
  sec.setAttribute('data-testid', 'solve-unverified-draft');
  if (stop?.code) sec.setAttribute('data-stop-code', String(stop.code));

  const head = el(doc, 'div', 'solve-draft-head');
  const titleText = String(draft.status_label || '').trim() || UNVERIFIED_DRAFT_LABEL;
  head.append(
    el(doc, 'h3', 'solve-draft-title', titleText),
    createBadge({ text: UNVERIFIED_DRAFT_LABEL, icon: 'warn', tone: 'warn', border: BORDER_DASHED }),
  );
  sec.append(head);

  const noticeText = String(draft.notice || '').trim() || UNVERIFIED_DRAFT_NOTICE;
  const notice = el(doc, 'p', 'solve-draft-notice', noticeText);
  notice.setAttribute('data-testid', 'solve-draft-notice');
  sec.append(notice);

  if (stop && hasStopText) {
    const stopBox = el(doc, 'div', 'solve-stop-cause');
    stopBox.setAttribute('data-testid', 'solve-stop-cause');
    stopBox.append(el(doc, 'strong', 'solve-stop-cause-headline', String(stop.headline).trim()));
    const detailText = String(stop.detail || '').trim();
    if (detailText) {
      stopBox.append(el(doc, 'p', 'solve-stop-cause-detail', detailText));
    }
    const actSummary = String(activity?.summary || '').trim();
    if (actSummary) {
      const actEl = el(doc, 'p', 'solve-draft-activity', `Activity: ${actSummary}.`);
      actEl.setAttribute('data-testid', 'solve-draft-activity');
      stopBox.append(actEl);
    }
    const nextAction = String(stop.next_action || '').trim();
    if (nextAction || (stop.can_raise_budget && typeof opts.onEditSetup === 'function')) {
      const actionRow = el(doc, 'div', 'solve-stop-cause-actions');
      if (nextAction) actionRow.append(el(doc, 'span', 'solve-stop-cause-next', nextAction));
      if (stop.can_raise_budget && typeof opts.onEditSetup === 'function') {
        const editBtn = el(doc, 'button', 'pill-btn sm', 'Edit setup');
        editBtn.type = 'button';
        editBtn.setAttribute('data-action', 'draft-edit-setup');
        editBtn.addEventListener('click', () => opts.onEditSetup());
        actionRow.append(editBtn);
      }
      stopBox.append(actionRow);
    }
    sec.append(stopBox);
  }

  if (replies.length > 0) {
    const [primary, ...earlier] = replies;
    const primaryCard = el(doc, 'article', 'solve-draft-reply');
    primaryCard.setAttribute('data-testid', 'solve-draft-reply');
    primaryCard.setAttribute('data-leg', String(primary.leg ?? ''));
    primaryCard.setAttribute('data-source', String(primary.source || ''));
    primaryCard.append(
      el(doc, 'div', 'solve-draft-reply-meta', renderReplyMeta(primary)),
      renderReplyBody(doc, primary, opts.katex),
    );
    sec.append(primaryCard);

    for (const prev of earlier) {
      const det = el(doc, 'details', 'solve-draft-earlier');
      det.open = true;
      det.setAttribute('open', '');
      det.setAttribute('data-testid', 'solve-draft-earlier');
      det.setAttribute('data-leg', String(prev.leg ?? ''));
      det.setAttribute('data-source', String(prev.source || ''));
      const legLabel = Number(prev.leg) > 0 ? `Leg ${Math.floor(Number(prev.leg))}` : 'Earlier reply';
      det.append(
        el(doc, 'summary', 'solve-draft-earlier-summary',
          `Earlier leg draft — ${legLabel} (${formatCharCount(prev.chars ?? prev.text.length)})`),
        renderReplyBody(doc, prev, opts.katex),
      );
      sec.append(det);
    }

    const omitted = Math.max(0, Math.floor(Number(draft.omitted_replies) || 0));
    if (omitted > 0) {
      sec.append(el(doc, 'p', 'solve-muted', `${omitted} older model ${omitted === 1 ? 'reply' : 'replies'} omitted.`));
    }
  }

  return sec;
}
