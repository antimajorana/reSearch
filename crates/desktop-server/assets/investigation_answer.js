// Answer card for question-first Investigation turns.
import { renderRichBlock, renderRichInline, richBlockToHtml, richInlineToHtml } from '/assets/rich_render.js';
import { linkLineCitations } from '/assets/paper_cites.js';

const HAS_MATH_RE = /\$|\\[\[(]|\\begin\{/;
const HAS_RICH_INLINE_RE = /[`*$\\\[\]_~]|https?:\/\//;
const NON_ANSWER_STATUSES = new Set(['running', 'stopped', 'failed', 'interrupted']);

function harvestOlderMacros(older) {
  for (const item of older) {
    const q = item?.question ? String(item.question) : '';
    if (q && HAS_MATH_RE.test(q)) richInlineToHtml(q);
    if (!NON_ANSWER_STATUSES.has(item?.status)) {
      const text = item?.text ? String(item.text) : '';
      if (text && HAS_MATH_RE.test(text)) richBlockToHtml(text);
    }
  }
}

function renderQuestion(node, text) {
  const raw = String(text ?? '');
  if (HAS_RICH_INLINE_RE.test(raw)) renderRichInline(node, raw);
  else node.textContent = raw.replace(/\n+/g, ' ');
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function renderSource(parent, row, openCite) {
  const ranges = row.source?.received;
  if (!Array.isArray(ranges)) return;
  const details = el('details', 'investigation-answer-note investigation-meta');
  details.append(el('summary', '', 'Source lines sent to the model'));
  if (!row.source.extraction_available) {
    details.append(el('p', '', 'The pinned text extraction could not be verified.'));
  }
  if (!ranges.length) details.append(el('p', '', 'No verified lines were recorded for this answer.'));
  else {
    details.append(el('p', '', row.source.path));
    if (Array.isArray(row.source.allowed_page_ranges)) {
      const allowed = row.source.allowed_page_ranges;
      if (!allowed.length) details.append(el('p', '', 'The selected PDF page ranges could not be verified.'));
      else if (ranges.some(([a, b]) => !allowed.some(([lo, hi]) => lo <= a && b <= hi))) {
        details.append(el('p', '', 'Some tool results included text outside the selected PDF pages.'));
      }
    }
    for (const [start, end] of ranges) {
      const button = el('button', 'pill-btn sm', start === end ? 'L' + start : 'L' + start + '–' + end);
      button.type = 'button';
      button.addEventListener('click', () => openCite?.(start, end, row.source));
      details.append(button);
    }
  }
  parent.append(details);
}

function renderRowBody(parent, row, openCite) {
  if (row?.status === 'running') {
    parent.append(el('p', 'investigation-meta', 'Working on your question…'));
    return;
  }
  if (row?.status === 'stopped') {
    parent.append(el('p', 'investigation-meta', 'Stopped before the answer was written. Ask again below.'));
    return;
  }
  if (row?.status === 'failed') {
    parent.append(el('p', 'investigation-meta', row.error || 'The model could not answer this question.'));
    return;
  }
  if (row?.status === 'interrupted') {
    parent.append(el('p', 'investigation-meta', row.error || 'Stopped before the answer was written. Ask again below.'));
    return;
  }
  if (!row?.text?.trim()) {
    parent.append(el('p', 'investigation-meta', 'No answer was saved. You can ask again below.'));
    return;
  }
  const body = el('div', 'investigation-answer-body rich-prose');
  renderRichBlock(body, String(row?.text || ''));
  linkLineCitations(body, row?.cites, (start, end) => openCite?.(start, end, row?.source));
  parent.append(body);
  const note = !row.cites?.length
    ? 'No traceable line citations. Check this answer against the paper.'
    : row.cites.some(cite => !cite.read)
      ? 'Some cited lines were not confirmed as read. Open the citations to check them.'
      : 'Written by the model. Check the cited lines.';
  parent.append(el('p', 'investigation-answer-note investigation-meta', note));
  const allowed = row.source?.allowed_page_ranges;
  if (Array.isArray(allowed) && row.cites?.length) {
    if (!allowed.length) parent.append(el('p', 'investigation-meta', 'Citation scope could not be checked against the selected PDF pages.'));
    else if (row.cites.some(cite => !allowed.some(([a, b]) => a <= cite.start && cite.end <= b))) {
      parent.append(el('p', 'investigation-meta', 'Some citations extend outside the selected PDF pages.'));
    }
  }
  if (row.scope?.status === 'resolved' && row.scope.label) {
    parent.append(el('p', 'investigation-meta', row.scope.label));
  } else if (row.scope?.explicit && row.scope.reason) {
    parent.append(el('p', 'investigation-meta', row.scope.reason));
  }
  renderSource(parent, row, openCite);
}

export function createAnswerCard(host, { onFindMainResults, onOpenConversation, openCite, onDraft } = {}) {
  let signature = '';
  let earlierOpen = false;
  let pendingMap = false;
  let epoch = 0;

  function reset() {
    epoch += 1;
    signature = '';
    earlierOpen = false;
    pendingMap = false;
    if (!host) return;
    host.hidden = true;
    host.replaceChildren();
  }

  function update(answers, { hasMap = false, running = false, sourceId = null, primaryPath = null } = {}) {
    if (!host) return;
    const rows = Array.isArray(answers) ? answers : [];
    const next = JSON.stringify([rows, hasMap, running, sourceId, primaryPath, pendingMap]);
    if (next === signature) return;
    signature = next;
    host.replaceChildren();
    if (!rows.length) {
      host.hidden = true;
      return;
    }
    host.hidden = false;
    const newest = rows.at(-1);
    const older = rows.slice(0, -1);
    if (older.length) harvestOlderMacros(older);

    host.append(el('h2', '', 'Answer'));
    if (newest?.question) {
      const q = el('p', 'investigation-answer-question');
      renderQuestion(q, newest.question);
      host.append(q);
    }
    renderRowBody(host, newest, openCite);

    const actions = el('div', 'investigation-actions');
    const retry = !newest?.text?.trim() || NON_ANSWER_STATUSES.has(newest?.status);
    if (onDraft && newest?.question && !running && newest.status !== 'running') {
      const needsLines = !newest.cites?.length || newest.cites.some(cite => !cite.read);
      const ask = el('button', 'pill-btn sm', retry ? 'Edit and retry' : needsLines ? 'Find supporting lines' : 'Explain the steps');
      ask.type = 'button';
      ask.addEventListener('click', () => onDraft(retry ? newest.question : needsLines
        ? `Locate and read the passages relevant to this question. Cite the exact lines for each claim, and say which parts the paper leaves open.\n\n${newest.question}`
        : `Walk me through the key steps for this question. Explain each assumption and distinguish the paper’s argument from your own reasoning.\n\n${newest.question}`));
      actions.append(ask);
    }
    if (!retry && onDraft && !running && newest.question) {
      const correct = el('button', 'pill-btn sm', 'Correct interpretation');
      correct.type = 'button';
      correct.addEventListener('click', () => onDraft(
        'Reconsider the previous answer against the cited passages. Preserve the earlier answer and explain what changes in light of this correction:\n\n'
      ));
      actions.append(correct);
    }
    if (!hasMap) {
      const mapBtn = el('button', 'pill-btn sm primary', 'Find main results');
      mapBtn.type = 'button';
      mapBtn.disabled = running || pendingMap;
      mapBtn.addEventListener('click', async () => {
        if (pendingMap || mapBtn.disabled || typeof onFindMainResults !== 'function') return;
        const start = epoch;
        pendingMap = true;
        mapBtn.disabled = true;
        try {
          await onFindMainResults(String(newest?.question || ''));
        } finally {
          if (start === epoch) {
            pendingMap = false;
            mapBtn.disabled = running;
          }
        }
      });
      actions.append(mapBtn);
    }
    const chatBtn = el('button', 'pill-btn sm', 'Open in Conversation');
    chatBtn.type = 'button';
    chatBtn.addEventListener('click', () => onOpenConversation?.());
    actions.append(chatBtn);
    host.append(actions);

    if (older.length) {
      const details = el('details', 'investigation-earlier-answers');
      details.open = earlierOpen;
      details.append(el('summary', '', `Earlier questions (${older.length})`));
      let rendered = false;
      const renderOlder = () => {
        if (rendered) return;
        rendered = true;
        for (const item of [...older].reverse()) {
          const article = el('article', 'investigation-earlier-item');
          if (item?.question) {
            const q = el('p', 'investigation-answer-question');
            renderQuestion(q, item.question);
            article.append(q);
          }
          renderRowBody(article, item, openCite);
          details.append(article);
        }
      };
      if (details.open) renderOlder();
      details.addEventListener('toggle', () => {
        earlierOpen = Boolean(details.open);
        if (details.open) renderOlder();
      });
      host.append(details);
    }
  }

  return { reset, update };
}
