// Shared human-readable node label formatter and safe TeX/Markdown statement renderer
// for Investigate mode (Package 5B: zero internal n-/m- ids in visible UI; rendered statements by default).

import { renderLatexPreview, renderRichBlock } from './rich_render.js';
import { MATH_ENVS } from './math_scan.js';

const INTERNAL_NODE_ID_RE = /^(?:[nm]-[A-Za-z0-9_-]{2,}|outline-\d+)$/;

const KIND_LABELS = Object.freeze({
  theorem: 'Theorem',
  lemma: 'Lemma',
  proposition: 'Proposition',
  corollary: 'Corollary',
  conjecture: 'Conjecture',
  claim: 'Claim',
  definition: 'Definition',
  assumption: 'Assumption',
  algorithm: 'Algorithm',
  equation: 'Eq.',
  section: 'Section',
  example: 'Example',
  remark: 'Remark',
  figure: 'Figure',
  table: 'Table',
  proof: 'Proof',
  front_matter: 'Front matter',
  bibliography: 'Bibliography',
});

const KNOWN_TEX_STRUCT_ENVS = new Set([
  'abstract', 'theorem', 'lemma', 'proposition', 'corollary', 'definition',
  'remark', 'example', 'proof', 'conjecture', 'assumption', 'claim', 'note',
  'itemize', 'enumerate',
]);

const TEX_ENV_ALIASES = Object.freeze({
  thm: 'theorem',
  lem: 'lemma',
  prop: 'proposition',
  cor: 'corollary',
  defn: 'definition',
  def: 'definition',
  rem: 'remark',
  conj: 'conjecture',
  ex: 'example',
  exmp: 'example',
  assump: 'assumption',
  pf: 'proof',
});

const TEX_STRUCTURAL_RE = /\\begin\{[a-zA-Z*]+\}|\\(?:section|subsection|subsubsection|paragraph|label|eqref|ref|cite|textbf|textit|emph|texttt)\b/;

export function isInternalNodeId(raw) {
  const s = String(raw ?? '').trim();
  return Boolean(s) && INTERNAL_NODE_ID_RE.test(s);
}

export function sanitizeVisibleLabel(raw, fallback = 'Statement') {
  const s = String(raw ?? '').trim();
  if (!s || isInternalNodeId(s)) return fallback;
  return s;
}

export function humanNodeLabel(node, fallback = 'Statement') {
  if (!node || typeof node !== 'object') return fallback;
  const display = String(node.display_label ?? '').trim();
  if (display && !isInternalNodeId(display)) return display;
  const label = String(node.label ?? '').trim();
  if (label && !isInternalNodeId(label)) return label;

  const kind = String(node.kind || '').trim().toLowerCase();
  const num = node.number != null ? String(node.number).trim() : '';
  const title = node.title != null ? String(node.title).trim() : '';
  const safeTitle = title && !isInternalNodeId(title) ? title : '';

  if (kind === 'front_matter') return safeTitle || 'Front matter';
  if (kind === 'bibliography') return safeTitle || 'Bibliography';
  if (kind === 'section') {
    if (num && safeTitle) return `Section ${num}: ${safeTitle}`;
    if (num) return `Section ${num}`;
    return safeTitle || 'Section';
  }
  if (kind === 'equation') {
    if (num) return `Eq. (${num})`;
    return safeTitle || 'Equation';
  }
  const word = KIND_LABELS[kind] || (kind ? kind[0].toUpperCase() + kind.slice(1).replace(/_/g, ' ') : '');
  if (word) {
    if (num && safeTitle) return `${word} ${num}: ${safeTitle}`;
    if (num) return `${word} ${num}`;
    if (safeTitle) return `${word}: ${safeTitle}`;
    return word;
  }
  if (safeTitle) return safeTitle;
  const gist = String(node.gist || node.reading?.gist?.current?.value || '').trim();
  if (gist && !isInternalNodeId(gist)) {
    return gist.length > 72 ? `${gist.slice(0, 69)}...` : gist;
  }
  return fallback;
}

export function hasTexStructuralMarkup(raw) {
  return TEX_STRUCTURAL_RE.test(String(raw ?? ''));
}

export function normalizeTexStatement(raw) {
  const src = String(raw ?? '');
  return src.replace(/\\(begin|end)\{([a-zA-Z]+)\*?\}/g, (full, cmd, envName) => {
    const lower = envName.toLowerCase();
    if (MATH_ENVS.has(envName) || MATH_ENVS.has(lower)) return full;
    if (KNOWN_TEX_STRUCT_ENVS.has(lower)) return `\\${cmd}{${lower}}`;
    if (Object.prototype.hasOwnProperty.call(TEX_ENV_ALIASES, lower)) {
      return `\\${cmd}{${TEX_ENV_ALIASES[lower]}}`;
    }
    return `\\${cmd}{note}`;
  });
}

export function renderStatementProse(el, text, opts = {}) {
  const raw = String(text ?? '');
  const katexImpl = opts.katex ?? globalThis.window?.katex;
  const hasKatex = typeof katexImpl?.renderToString === 'function';
  if (hasTexStructuralMarkup(raw)) {
    renderLatexPreview(el, normalizeTexStatement(raw), { katex: katexImpl });
    return true;
  }
  if (hasKatex) {
    renderRichBlock(el, raw, { katex: katexImpl });
    return true;
  }
  el.textContent = raw;
  return false;
}
