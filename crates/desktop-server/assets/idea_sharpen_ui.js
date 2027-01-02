// Explore "Sharpened idea" card renderer (split from idea.js to keep both <= 600 lines).
// Zero innerHTML writes.
import { SHARPENED_IDEA_TITLE, formatProviderName } from './idea_state.js';
import { createBadge } from './ui_badge.js';

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = String(text);
  return node;
}

const PERSPECTIVE_KIND_LABELS = Object.freeze({
  other_names: 'Other names',
  exact: 'Exact',
  broader: 'Broader',
  analogous: 'Analogous',
});

function formatPerspectiveKind(raw) {
  const k = String(raw || '').trim().toLowerCase();
  if (!k) return 'Exact';
  return PERSPECTIVE_KIND_LABELS[k] || k.replace(/_/g, ' ').replace(/^\w/, (c) => c.toUpperCase());
}

/**
 * Render the `"Sharpened idea"` card (`00-overview.md` 3.2 row 18 — never show `"brief"` on
 * screen): restatement, assumptions, checkable parts, terms/aliases, editable perspective queries,
 * and clarifying questions with defaults. Zero `innerHTML`.
 */
export function renderSharpenedIdeaCard(sharpened, opts = {}) {
  if (!sharpened || typeof sharpened !== 'object') return null;
  const answersMap = { ...(sharpened.answers || {}), ...(opts.answers || {}) };
  const draft = opts.draft && typeof opts.draft === 'object' ? opts.draft : null;
  const onDraftChange = typeof opts.onDraftChange === 'function' ? opts.onDraftChange : null;
  const onSave = typeof opts.onSave === 'function' ? opts.onSave : null;
  const onPlan = typeof opts.onPlan === 'function' ? opts.onPlan : null;

  const section = el('details', 'idea-setup-card');
  section.setAttribute('data-idea-section', 'sharpened-idea');
  section.setAttribute('aria-label', SHARPENED_IDEA_TITLE);
  const startOpen = !opts.collapsedByDefault;
  section.open = startOpen;
  if (startOpen) section.setAttribute('open', '');

  const head = el('summary', 'idea-card-head idea-card-summary');
  head.append(
    el('span', 'idea-card-title', SHARPENED_IDEA_TITLE),
    createBadge({ text: '(model)', icon: 'info', tone: 'info', border: 'dashed' }),
  );
  section.append(head);

  const restateInput = el('textarea', 'idea-textarea');
  restateInput.rows = 2;
  restateInput.value = draft && draft.restatement !== undefined
    ? String(draft.restatement)
    : String(sharpened.restatement || '');
  restateInput.setAttribute('aria-label', 'Restatement');
  restateInput.setAttribute('data-sharpen-field', 'restatement');
  restateInput.addEventListener('input', () => {
    onDraftChange?.({ restatement: restateInput.value });
  });
  section.append(el('span', 'idea-field-label', 'Restatement (model)'), restateInput);

  const assumptions = Array.isArray(sharpened.assumptions) ? sharpened.assumptions : [];
  if (assumptions.length > 0) {
    const ul = el('ul', 'idea-not-searched');
    for (const a of assumptions) ul.append(el('li', '', String(a)));
    section.append(el('span', 'idea-field-label', 'Assumptions'), ul);
  }

  const subclaims = Array.isArray(sharpened.subclaims) ? sharpened.subclaims : [];
  if (subclaims.length > 0) {
    const list = el('div', 'idea-query-list');
    list.setAttribute('data-sharpen-section', 'subclaims');
    for (const sc of subclaims) {
      const row = el('div', 'idea-query-chip');
      row.setAttribute('data-subclaim-id', String(sc.id || ''));
      row.append(
        createBadge({ text: String(sc.id || 'sc'), icon: 'quote', tone: 'info' }),
        el('span', '', String(sc.text || '')),
        el('span', 'idea-card-meta', sc.idea_quote ? `"${sc.idea_quote}"` : ''),
      );
      list.append(row);
    }
    section.append(el('span', 'idea-field-label', 'Checkable parts'), list);
  }

  const terms = Array.isArray(sharpened.terms) ? sharpened.terms : [];
  if (terms.length > 0) {
    const row = el('div', 'idea-chip-row');
    for (const tg of terms) {
      const aliases = Array.isArray(tg.aliases) && tg.aliases.length > 0
        ? ` (${tg.aliases.join(', ')})`
        : '';
      row.append(el('span', 'idea-chip', `${tg.term || ''}${aliases}`));
    }
    section.append(el('span', 'idea-field-label', 'Terms and aliases'), row);
  }

  const perspectives = Array.isArray(sharpened.perspectives) ? sharpened.perspectives : [];
  const editedPerspectives = perspectives.map((p) => ({
    id: String(p.id || ''),
    kind: String(p.kind || 'exact'),
    question: String(p.question || ''),
    queries: (Array.isArray(p.queries) ? p.queries : []).map((q) => ({
      provider: String(q.provider || 'arxiv'),
      q: String(q.q || ''),
    })),
  }));
  if (editedPerspectives.length > 0) {
    const pWrap = el('div', 'idea-query-list');
    pWrap.setAttribute('data-sharpen-section', 'perspectives');
    for (const p of editedPerspectives) {
      const card = el('div', 'idea-preview-box');
      card.setAttribute('data-perspective-id', p.id);
      card.append(el('strong', '', `${p.id} · ${formatPerspectiveKind(p.kind)}: ${p.question}`));
      for (let qIdx = 0; qIdx < p.queries.length; qIdx += 1) {
        const q = p.queries[qIdx];
        const qKey = `${p.id}::${qIdx}::${q.provider}`;
        if (draft?.queries && Object.prototype.hasOwnProperty.call(draft.queries, qKey)) {
          q.q = String(draft.queries[qKey]);
        }
        const qRow = el('div', 'idea-query-chip');
        const qInput = el('input', 'text-input');
        qInput.type = 'text';
        qInput.value = q.q;
        const provLabel = formatProviderName(q.provider);
        qInput.setAttribute('aria-label', `${p.id} ${provLabel} query`);
        qInput.setAttribute('data-sharpen-query-key', qKey);
        qInput.addEventListener('input', () => {
          q.q = qInput.value;
          onDraftChange?.({ queryKey: qKey, queryValue: qInput.value });
        });
        qRow.append(el('span', 'idea-query-provider', provLabel), qInput);
        card.append(qRow);
      }
      pWrap.append(card);
    }
    section.append(el('span', 'idea-field-label', 'Search perspectives and editable queries'), pWrap);
  }

  const questions = Array.isArray(sharpened.questions) ? sharpened.questions : (Array.isArray(sharpened.clarifying_questions) ? sharpened.clarifying_questions : []);
  const currentAnswers = { ...answersMap };
  if (questions.length > 0) {
    const qWrap = el('div', 'idea-query-list');
    qWrap.setAttribute('data-sharpen-section', 'questions');
    for (const q of questions) {
      const qid = String(q.id || '');
      const selected = (draft?.answers && Object.prototype.hasOwnProperty.call(draft.answers, qid))
        ? String(draft.answers[qid])
        : (currentAnswers[qid] ?? String(q.answer ?? q.default ?? ''));
      currentAnswers[qid] = selected;
      const qRow = el('div', 'idea-query-chip');
      const sel = el('select', 'compact-select idea-select');
      sel.setAttribute('aria-label', String(q.question || qid));
      sel.setAttribute('data-question-id', qid);
      for (const opt of Array.isArray(q.options) ? q.options : []) {
        const o = el('option', '', String(opt));
        o.value = String(opt);
        if (String(opt) === selected) o.selected = true;
        sel.append(o);
      }
      sel.value = selected;
      sel.addEventListener('change', () => {
        currentAnswers[qid] = sel.value;
        onDraftChange?.({ answerId: qid, answerValue: sel.value });
      });
      qRow.append(el('span', '', String(q.question || '')), sel);
      qWrap.append(qRow);
    }
    section.append(el('span', 'idea-field-label', 'Clarifying questions (defaults applied)'), qWrap);
  }

  if (onSave || onPlan) {
    const actions = el('div', 'idea-controls-row');
    if (onSave) {
      const saveBtn = el('button', 'pill-btn sm', 'Save edits');
      saveBtn.type = 'button';
      saveBtn.setAttribute('data-action', 'save-sharpen-edits');
      saveBtn.addEventListener('click', () => {
        const payload = {};
        const trimmedRestate = String(restateInput.value || '').trim();
        if (trimmedRestate) payload.restatement = trimmedRestate;
        if (editedPerspectives.length > 0) payload.perspectives = editedPerspectives;
        if (Object.keys(currentAnswers).length > 0) payload.answers = currentAnswers;
        onSave(payload);
      });
      actions.append(saveBtn);
    }
    if (onPlan) {
      const planBtn = el('button', 'pill-btn sm primary', 'Prepare search plan');
      planBtn.type = 'button';
      planBtn.setAttribute('data-action', 'prepare-plan');
      planBtn.addEventListener('click', () => onPlan());
      actions.append(planBtn);
    }
    section.append(actions);
  }

  return section;
}
