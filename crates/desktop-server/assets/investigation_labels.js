// Shared human-readable node label formatter and safe TeX/Markdown statement renderer
// for Investigate mode (Package 5B: zero internal n-/m- ids in visible UI; rendered statements by default).

import { renderLatexPreview, renderRichBlock } from './rich_render.js';
import { createMathState } from './math_katex.js';
import { MATH_ENVS } from './math_scan.js';

const INTERNAL_NODE_ID_RE = /^(?:[nm]-(?:\d+|[A-Za-z0-9_-]{2,})|outline-\d+)$/;
const EMBEDDED_PAREN_ID_RE = /\s*\(\s*([nm]-(?:\d+|[A-Za-z0-9_-]{2,})|outline-\d+)\s*\)/g;
const MATH_HYPHEN_SUFFIXES = new Set([
  'dimensional', 'dim', 'th', 'ary', 'fold', 'tuple', 'gon', 'body', 'point',
  'sphere', 'manifold', 'vector', 'space', 'form', 'cell', 'ball', 'cube',
  'torus', 'simplex', 'chain', 'cycle', 'cocycle', 'step', 'order', 'term',
  'value', 'valued', 'regular', 'connected', 'transitive', 'colorable',
  'chromatic', 'element', 'variable', 'player', 'way', 'bit', 'byte', 'level',
  'layer', 'stage', 'state', 'graph', 'tree', 'path', 'cut', 'set', 'ring',
  'module', 'group', 'algebra', 'category', 'functor', 'metric', 'norm',
  'linear', 'multilinear', 'convex', 'smooth', 'analytic', 'periodic',
  'harmonic', 'orthogonal', 'unitary', 'symmetric', 'invariant', 'equivariant',
]);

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

function isEmbeddedInternalToken(token) {
  if (!token) return false;
  if (/^outline-\d+$/.test(token)) return true;
  if (!/^[nm]-/.test(token)) return false;
  const suffix = token.slice(2);
  if (MATH_HYPHEN_SUFFIXES.has(suffix.toLowerCase())) return false;
  return /\d/.test(suffix) || /[-_]/.test(suffix) || suffix.length >= 6;
}

export function sanitizeVisibleLabel(raw, fallback = 'Statement') {
  const s = String(raw ?? '').trim();
  if (!s || isInternalNodeId(s)) return fallback;
  const stripped = s
    .replace(EMBEDDED_PAREN_ID_RE, (full, token) => (isEmbeddedInternalToken(token) ? '' : full))
    .replace(/\s{2,}/g, ' ')
    .trim();
  if (!stripped || isInternalNodeId(stripped)) return fallback;
  return stripped;
}

export function humanNodeLabel(node, fallback = 'Statement') {
  if (!node || typeof node !== 'object') return fallback;
  const display = sanitizeVisibleLabel(node.display_label, '');
  if (display) return display;
  const label = sanitizeVisibleLabel(node.label, '');
  if (label) return label;

  const kind = String(node.kind || '').trim().toLowerCase();
  const num = node.number != null ? String(node.number).trim() : '';
  const safeTitle = sanitizeVisibleLabel(node.title, '');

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
  const gist = sanitizeVisibleLabel(node.gist || node.reading?.gist?.current?.value || '', '');
  if (gist) {
    return gist.length > 72 ? `${gist.slice(0, 69)}...` : gist;
  }
  return fallback;
}

export function positionToolbarMenuPopover(details, popover) {
  if (!details?.open || !popover?.style || typeof details.getBoundingClientRect !== 'function') return;
  const margin = 8;
  const vw = typeof globalThis.window?.innerWidth === 'number' ? globalThis.window.innerWidth : 0;
  const panel = details.closest?.('#investigation-panel');
  const panelRect = typeof panel?.getBoundingClientRect === 'function' ? panel.getBoundingClientRect() : null;
  const boundLeft = Math.max(margin, panelRect ? panelRect.left + margin : margin);
  const boundRight = vw > 0
    ? Math.min(vw - margin, panelRect ? panelRect.right - margin : vw - margin)
    : (panelRect ? panelRect.right - margin : 0);
  if (boundRight <= boundLeft) return;

  popover.style.left = 'auto';
  popover.style.right = '0';
  const availWidth = Math.max(200, Math.floor(boundRight - boundLeft));
  popover.style.maxWidth = `${Math.min(360, availWidth)}px`;

  const dRect = details.getBoundingClientRect();
  const pRect = typeof popover.getBoundingClientRect === 'function' ? popover.getBoundingClientRect() : null;
  const popWidth = pRect?.width || 290;

  if (dRect.right - popWidth < boundLeft) {
    if (dRect.left + popWidth <= boundRight) {
      popover.style.left = '0';
      popover.style.right = 'auto';
    } else {
      const targetLeft = Math.max(boundLeft, boundRight - popWidth);
      popover.style.right = 'auto';
      popover.style.left = `${Math.round(targetLeft - dRect.left)}px`;
    }
  } else if (dRect.right > boundRight) {
    const targetLeft = Math.max(boundLeft, boundRight - popWidth);
    popover.style.right = 'auto';
    popover.style.left = `${Math.round(targetLeft - dRect.left)}px`;
  }
}

export function wireToolbarMenu(details, summary, popover) {
  if (!details || typeof details.addEventListener !== 'function') return;
  details.addEventListener('keydown', (ev) => {
    if (ev?.key === 'Escape' && details.open) {
      ev.preventDefault?.();
      ev.stopPropagation?.();
      details.open = false;
      summary?.focus?.();
    }
  });
  summary?.addEventListener?.('click', () => {
    if (typeof queueMicrotask === 'function') {
      queueMicrotask(() => positionToolbarMenuPopover(details, popover));
    }
  });
  let onOutside = null;
  const detachOutside = () => {
    if (onOutside && typeof document !== 'undefined' && typeof document.removeEventListener === 'function') {
      document.removeEventListener('pointerdown', onOutside, true);
    }
    onOutside = null;
  };
  details.addEventListener('toggle', () => {
    if (!details.open) { detachOutside(); return; }
    const sibs = details.parentNode?.querySelectorAll?.('.inv-toolbar-menu[open]') || [];
    for (const other of sibs) {
      if (other !== details) other.open = false;
    }
    positionToolbarMenuPopover(details, popover);
    if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
      detachOutside();
      onOutside = (ev) => {
        if (!details.open || !details.isConnected) { detachOutside(); return; }
        if (typeof details.contains === 'function' && ev?.target && details.contains(ev.target)) return;
        details.open = false;
      };
      document.addEventListener('pointerdown', onOutside, true);
    }
  });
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

const MAPVIEW_MATH_STATES = new WeakMap();
const MACRO_NAME_RE = /^\\[A-Za-z]+$/;

// Per-paper KaTeX state seeded from mapview.macros (`\def`/`\newcommand` in the paper; audit F9/F21).
// Never merged into the shared default state: papers redefine builtins such as \frac, \d or \t.
export function mathStateForMapview(mapview) {
  const list = Array.isArray(mapview?.macros) ? mapview.macros : [];
  if (list.length === 0 || typeof mapview !== 'object') return undefined;
  let state = MAPVIEW_MATH_STATES.get(mapview);
  if (!state) {
    const extra = {};
    for (const m of list) {
      const name = typeof m?.name === 'string' ? m.name.trim() : '';
      if (MACRO_NAME_RE.test(name) && typeof m?.body === 'string') extra[name] = m.body;
    }
    state = createMathState(extra);
    MAPVIEW_MATH_STATES.set(mapview, state);
  }
  return state;
}

export function renderStatementProse(el, text, opts = {}) {
  const raw = String(text ?? '');
  const katexImpl = opts.katex ?? globalThis.window?.katex;
  const hasKatex = typeof katexImpl?.renderToString === 'function';
  const state = opts.state;
  if (hasTexStructuralMarkup(raw)) {
    renderLatexPreview(el, normalizeTexStatement(raw), { katex: katexImpl, state });
    return true;
  }
  if (hasKatex) {
    renderRichBlock(el, raw, { katex: katexImpl, state });
    return true;
  }
  el.textContent = raw;
  return false;
}
