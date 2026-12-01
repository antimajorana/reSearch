// Extracted pure constants and card-shell helpers for investigation_context.js
// (zero-behaviour split to keep modules <= 600 lines).

import { PROVENANCE_STYLES, createBadge } from './ui_badge.js';
import { renderRichInline } from './rich_render.js';
import { renderStatementProse } from './investigation_labels.js';

const OUTER_THEOREM_ENV_RE = /^\s*\\begin\{([a-zA-Z]+)\*?\}(?:\s*\[[^\]]*\])?\s*([\s\S]*?)\s*\\end\{\1\*?\}\s*$/;
const OUTER_THEOREM_ENVS = new Set([
  'theorem', 'lemma', 'proposition', 'corollary', 'definition', 'remark', 'example',
  'conjecture', 'assumption', 'claim', 'note', 'proof', 'abstract',
  'thm', 'lem', 'prop', 'cor', 'defn', 'def', 'rem', 'conj', 'ex', 'exmp', 'assump', 'pf',
]);

// Named constants for owner-accepted decisions (2026-11-25: 00-overview.md 2.10, 8.1-8.2; investigate.md 6.9, 6.16, 6.21, 13 #6/#8).
export const CITED_STATUSES = Object.freeze({
  found: 'found',
  candidates: 'candidates',
  paper_found_locator_not_found: 'paper_found_locator_not_found',
  no_tex: 'no_tex',
  unresolved: 'unresolved',
});
export const OUTSIDE_PAPER_HEADER_PREFIX = PROVENANCE_STYLES.outside_paper.headerPrefix;
export const DEFAULT_FETCH_BUDGET_LIMIT = 8;
export const FETCH_BUDGET_INCREMENT = 8;
export const BUDGET_EXCEEDED_CODE = 'fetch_budget_exceeded';
export const BUDGET_EXCEEDED_TITLE = 'External paper fetch limit reached';
export const NO_TEX_NEEDS_FILE_REASON = 'needs_file';
export const NO_TEX_EMPTY_TEXT_REASON = 'empty_text_layer';
export const INSPECT_IN_CITED_LABEL = 'Inspect in cited paper';
export const OPEN_NEW_SESSION_LABEL = 'Open full paper in new Investigate session';
export const RETURN_TO_CLAIM_LABEL = '← Return to original claim';
export const ATTACH_FILE_LABEL = 'Attach PDF / TeX';
export const RAISE_BUDGET_LABEL = `Allow more (+${FETCH_BUDGET_INCREMENT})`;

export function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = String(text);
  return node;
}

export function nonNegInt(val, fallback) {
  const n = Number(val);
  return Number.isFinite(n) && n >= 0 ? Math.floor(n) : fallback;
}

export function formatFetchBudgetText(used, limit) {
  return `${nonNegInt(used, 0)} / ${nonNegInt(limit, DEFAULT_FETCH_BUDGET_LIMIT)} external papers fetched`;
}

export function formatShortRef(result) {
  const raw = result?.short_ref || result?.bib_key || result?.bib?.key || result?.resolved?.key || 'Cited paper';
  return String(raw).trim() || 'Cited paper';
}

export function formatOutsideHeader(result) {
  return `${OUTSIDE_PAPER_HEADER_PREFIX}: ${formatShortRef(result)}`;
}

export function stripOuterTheoremWrapper(raw) {
  let out = String(raw ?? '').trim();
  for (let i = 0; i < 4; i += 1) {
    const m = OUTER_THEOREM_ENV_RE.exec(out);
    if (!m || !OUTER_THEOREM_ENVS.has(m[1].toLowerCase())) break;
    out = m[2].trim();
  }
  return out.replace(/\\label\{[^{}]*\}\s*/g, '').trim();
}

export function renderSafeInline(target, text, { allowMath = true, katex = undefined } = {}) {
  const content = String(text ?? '');
  const katexImpl = katex ?? globalThis.window?.katex;
  if (!allowMath || typeof katexImpl?.renderToString !== 'function') {
    target.textContent = content;
    return;
  }
  renderRichInline(target, content, { katex: katexImpl });
}

export function renderSafeText(target, text, { allowMath = true, katex = undefined, stripEnv = false } = {}) {
  const content = String(text ?? '');
  if (!allowMath) { target.textContent = content; return; }
  const prepared = stripEnv ? stripOuterTheoremWrapper(content) : content;
  renderStatementProse(target, prepared, { katex });
}

export function createOutsideCardShell(result, status) {
  const prov = PROVENANCE_STYLES.outside_paper;
  const card = el('article', 'inv-cited-card inv-cited-card--outside');
  card.setAttribute('data-provenance', prov.key);
  card.setAttribute('data-border', prov.border);
  card.setAttribute('data-status', String(status || ''));
  const header = el('div', 'inv-cited-header');
  header.appendChild(createBadge({
    text: formatOutsideHeader(result),
    icon: prov.icon,
    tone: prov.tone,
    border: prov.border,
  }));
  if (result?.locator) {
    header.appendChild(el('span', 'inv-cited-locator', `Locator: ${String(result.locator)}`));
  }
  card.appendChild(header);
  return card;
}

export function appendBibBlock(card, result, opts = {}) {
  const bib = result?.bib && typeof result.bib === 'object' ? result.bib : {};
  const key = String(result?.bib_key ?? bib.key ?? '').trim();
  const title = String(bib.title ?? result?.title ?? '').trim();
  const raw = String(bib.raw ?? result?.bib_raw ?? '').trim();
  const arxivId = String(bib.arxiv_id ?? result?.resolved?.ids?.arxiv ?? '').trim();
  const doi = String(bib.doi ?? result?.resolved?.ids?.doi ?? '').trim();
  if (!key && !title && !raw && !arxivId && !doi) return;
  const allowMath = !result?.ocr && result?.render_math !== false;
  const box = el('div', 'inv-cited-bib');
  if (key) box.appendChild(el('div', 'inv-cited-bib-key', `[${key}]`));
  if (title) {
    const titleEl = el('div', 'inv-cited-bib-title');
    renderSafeInline(titleEl, title, { allowMath, katex: opts.katex });
    box.appendChild(titleEl);
  }
  if (arxivId || doi) {
    const ids = [arxivId ? `arXiv:${arxivId}` : '', doi ? `DOI:${doi}` : ''].filter(Boolean).join(' · ');
    box.appendChild(el('div', 'inv-cited-bib-ids', ids));
  }
  if (raw) {
    const rawEl = el('p', 'inv-cited-bib-raw');
    renderSafeInline(rawEl, raw, { allowMath, katex: opts.katex });
    box.appendChild(rawEl);
  }
  card.appendChild(box);
}

export function extractBudgetExceeded(errOrRes) {
  if (!errOrRes || typeof errOrRes !== 'object') return null;
  const body = errOrRes.payload && typeof errOrRes.payload === 'object' ? errOrRes.payload : errOrRes;
  if (body.code === BUDGET_EXCEEDED_CODE || errOrRes.code === BUDGET_EXCEEDED_CODE || errOrRes.status === 429) {
    return {
      budget: body.fetch_budget || errOrRes.fetch_budget || null,
      message: body.message || body.error || errOrRes.message || '',
    };
  }
  return null;
}

export function appendOpenNewSessionButton(actionsRow, result, opts) {
  if (typeof opts.onOpenNewSession !== 'function') return;
  const btn = el('button', 'inv-node-action-btn inv-cited-new-session-btn', OPEN_NEW_SESSION_LABEL);
  btn.type = 'button';
  btn.setAttribute('data-action', 'open-new-session');
  btn.addEventListener('click', () => opts.onOpenNewSession(result));
  actionsRow.appendChild(btn);
}

export function renderErrorCard(slot, message) {
  const card = el('article', 'inv-cited-card inv-cited-card--error');
  card.setAttribute('data-status', 'error');
  card.appendChild(el('p', 'inv-cited-reason', String(message || 'Cited lookup failed.')));
  slot.replaceChildren(card);
  return card;
}
