// Unified offline Markdown + LaTeX rendering API for blocks, compact inline labels,
// incremental streaming turns, and LaTeX manuscript previews.
// All rendered HTML is produced exclusively from escaped Markdown/TeX/KaTeX primitives
// with zero raw HTML passthrough and graceful .math-source-fallback on malformed or split formulas.
import { escapeHtml } from './code_highlight.js';
import { markdownToRenderedHtml, renderInlineMarkdown, stripComments } from './markdown.js';
import {
  MATH_ENVS, extractMath, findClosingDelim, findClosingInlineDollar, findMatchingEnvEnd,
} from './math_scan.js';
import { clearMathCache, renderFormulaHtml, resetMathMacros } from './math_katex.js';
import { installEqrefNavigation } from './math_equations.js';
import { latexDocumentToRenderedHtml } from './tex_preview.js';
import { displayMathSource } from './math.js';

export { clearMathCache, displayMathSource, resetMathMacros };

const LAST_RENDER = new WeakMap();
const CURRENCY_TAIL_RE = /^\d+(?:[.,]\d+)?(?:\s+[A-Za-z]|[\s.,;:!?)}\]]*$|[.,;:!?)}\]](?:\s|$)|-\$\d)/;
const PLAIN_INLINE_RE = /[`*$\\\[\]_~<>]|https?:\/\//;
const FENCE_LINE_RE = /^[ \t]*(?:(?:[-*+]|\d+[.)])[ \t]+)?(`{3,}|~{3,})([^\r\n]*)$/;

function normalizeInput(text) {
  return String(text ?? '').replace(/\u0000/g, '').replace(/\r\n?/g, '\n');
}

function resolveKatex(opts) {
  return opts?.katex ?? globalThis.window?.katex;
}

function mountSafeHtml(el, html) {
  el.innerHTML = html;
}

function isFenceCloser(line, fence) {
  const m = /^[ \t]*(`{3,}|~{3,})[ \t]*$/.exec(line);
  return Boolean(m && m[1][0] === fence.char && m[1].length >= fence.len);
}

function findClosedDoubleDollar(text, pos) {
  const seg = text.slice(pos);
  const headMatch = /\n[ \t]{0,3}#{1,6}(?:[ \t]|$)/.exec(seg);
  const limit = headMatch ? pos + headMatch.index : text.length;
  let cur = pos;
  while (cur < limit) {
    const idx = text.indexOf('$$', cur);
    if (idx === -1 || idx >= limit) return -1;
    let bs = 0;
    for (let k = idx - 1; k >= 0 && text[k] === '\\'; k--) bs += 1;
    if (bs % 2 === 0) return idx;
    cur = idx + 2;
  }
  return -1;
}

function isCurrencyTail(afterDollar) {
  return CURRENCY_TAIL_RE.test(afterDollar);
}

/**
 * Scans `text` outside fenced and inline code to detect an unclosed trailing math delimiter
 * during incremental streaming. Returns `{ prefix, pending, display }` or `null`.
 */
export function splitStreamingTail(rawText) {
  const text = normalizeInput(rawText);
  let i = 0;
  let atLineStart = true;
  let inFence = null;

  while (i < text.length) {
    if (atLineStart) {
      const nl = text.indexOf('\n', i);
      const line = nl === -1 ? text.slice(i) : text.slice(i, nl);
      const stripped = line.replace(/^(?:[ \t]*>[ \t]?)+/, '');
      if (inFence) {
        if (isFenceCloser(stripped, inFence)) inFence = null;
        i = nl === -1 ? text.length : nl + 1;
        continue;
      }
      const open = FENCE_LINE_RE.exec(stripped);
      if (open && (open[1][0] === '~' || !open[2].includes('`'))) {
        inFence = { char: open[1][0], len: open[1].length };
        i = nl === -1 ? text.length : nl + 1;
        continue;
      }
    }

    const ch = text[i];
    if (ch === '\n') { i += 1; atLineStart = true; continue; }
    atLineStart = false;

    if (ch === '`') {
      let ticks = 1;
      while (text[i + ticks] === '`') ticks += 1;
      const marker = '`'.repeat(ticks);
      let close = text.indexOf(marker, i + ticks);
      while (close !== -1 && (text[close - 1] === '`' || text[close + ticks] === '`')) {
        close = text.indexOf(marker, close + 1);
      }
      if (close === -1 || text.slice(i + ticks, close).includes('\n\n')) {
        return null;
      }
      i = close + ticks;
      continue;
    }

    if (ch === '\\') {
      const next = text[i + 1];
      if (next === '\\' || next === '$') { i += 2; continue; }
      if (next === '[') {
        const end = findClosingDelim(text, '\\]', i + 2);
        if (end !== -1) { i = end + 2; continue; }
        const tail = text.slice(i);
        if (!/\n[ \t]{0,3}#{1,6}(?:[ \t]|$)/.test(tail)) {
          return { prefix: text.slice(0, i), pending: tail, display: true };
        }
        i += 2;
        continue;
      }
      if (next === '(') {
        const end = findClosingDelim(text, '\\)', i + 2);
        if (end !== -1 && !text.slice(i + 2, end).includes('\n\n')) { i = end + 2; continue; }
        if (!text.slice(i + 2).includes('\n\n')) {
          return { prefix: text.slice(0, i), pending: text.slice(i), display: false };
        }
        i += 2;
        continue;
      }
      if (text.startsWith('\\begin{', i)) {
        const bEnd = text.indexOf('}', i + 7);
        const env = bEnd !== -1 ? text.slice(i + 7, bEnd) : '';
        if (MATH_ENVS.has(env)) {
          const end = findMatchingEnvEnd(text, env, bEnd + 1, true);
          if (end !== -1) { i = end; continue; }
          const tail = text.slice(i);
          if (!/\n[ \t]{0,3}#{1,6}(?:[ \t]|$)/.test(tail)) {
            return { prefix: text.slice(0, i), pending: tail, display: true };
          }
        }
      }
      i += 1;
      continue;
    }

    if (ch === '$' && text[i + 1] === '$') {
      const end = findClosedDoubleDollar(text, i + 2);
      if (end !== -1) { i = end + 2; continue; }
      const tail = text.slice(i);
      if (!/\n[ \t]{0,3}#{1,6}(?:[ \t]|$)/.test(tail) && !tail.slice(2).includes('\n\n')) {
        return { prefix: text.slice(0, i), pending: tail, display: true };
      }
      i += 2;
      continue;
    }

    if (ch === '$' && text[i + 1] !== '$') {
      const end = findClosingInlineDollar(text, i + 1, true);
      if (end !== -1) { i = end + 1; continue; }
      const after = text.slice(i + 1);
      if (after.length > 0 && !/^\s/.test(after) && !after.includes('\n\n') && !isCurrencyTail(after)) {
        return { prefix: text.slice(0, i), pending: text.slice(i), display: false };
      }
      i += 1;
      continue;
    }

    i += 1;
  }
  return null;
}

/** Full Markdown + LaTeX block renderer returning sanitized HTML with graceful error fallback. */
export function richBlockToHtml(text, opts = {}) {
  const src = normalizeInput(text);
  if (!src) return '';
  return markdownToRenderedHtml(src, {
    katex: resolveKatex(opts),
    state: opts.state,
    inlineOnly: Boolean(opts.inlineOnly),
    fallbackOnError: true,
  });
}

/** Single-line / compact inline Markdown + LaTeX renderer returning sanitized inline HTML. */
export function richInlineToHtml(text, opts = {}) {
  const raw = stripComments(normalizeInput(text));
  if (!raw) return '';
  const normalized = opts.preserveLineBreaks ? raw : raw.replace(/\n+/g, ' ');
  const mathTokens = [];
  const marked = extractMath(normalized, mathTokens, {
    protectInlineCode: true,
    allowSingleDollar: true,
    captureGlue: true,
    dropFailedEscapes: false,
    preserveRaw: true,
    midSentenceEnv: true,
  });
  const parseOpts = { rendered: true };
  const template = renderInlineMarkdown(marked, mathTokens, parseOpts, true);
  const ctx = {
    katex: resolveKatex(opts),
    state: opts.state,
    inlineOnly: true,
    fallbackOnError: true,
  };
  return template.replace(/\u0000M(\d+)\u0000/g, (_, idx) => {
    const tok = mathTokens[Number(idx)];
    return tok ? renderFormulaHtml(tok, ctx) : '';
  });
}

/** Incremental streaming renderer returning sanitized HTML without mid-stream error flicker. */
export function richStreamToHtml(text, opts = {}) {
  const src = normalizeInput(text);
  if (!src) return '';
  const split = splitStreamingTail(src);
  if (!split) {
    return opts.inline ? richInlineToHtml(src, opts) : richBlockToHtml(src, opts);
  }
  const fallbackCode = `<code class="math-source-fallback math-streaming">${escapeHtml(split.pending)}</code>`;
  if (opts.inline) {
    const prefixHtml = split.prefix ? richInlineToHtml(split.prefix, opts) : '';
    return `${prefixHtml}${fallbackCode}`;
  }
  if (split.display) {
    const prefixHtml = split.prefix.trim() ? richBlockToHtml(split.prefix, opts) : '';
    const blockFallback = `<div class="math-display math-block">${fallbackCode}</div>`;
    return prefixHtml ? `${prefixHtml}\n${blockFallback}` : blockFallback;
  }
  let sentinel = '\uE000RICHSTREAMFALLBACK\uE001';
  while (split.prefix.includes(sentinel)) sentinel += '0';
  const combined = richBlockToHtml(`${split.prefix}${sentinel}`, opts);
  return combined.replace(sentinel, () => fallbackCode);
}

/** Renders full Markdown + LaTeX blocks into `el` and installs delegated `\\eqref` navigation. */
export function renderRichBlock(el, text, opts = {}) {
  if (!el) return '';
  const src = normalizeInput(text);
  const katexImpl = resolveKatex(opts);
  const html = richBlockToHtml(src, opts);
  mountSafeHtml(el, html);
  LAST_RENDER.set(el, { mode: 'block', text: src, katex: katexImpl });
  installEqrefNavigation(el);
  return html;
}

/** Renders compact inline Markdown + LaTeX into `el` (titles, labels, step summaries, status notes). */
export function renderRichInline(el, text, opts = {}) {
  if (!el) return '';
  const src = normalizeInput(text);
  const katexImpl = resolveKatex(opts);
  const prev = LAST_RENDER.get(el);
  if (prev && prev.mode === 'inline' && prev.text === src && prev.katex === katexImpl && prev.preserve === Boolean(opts.preserveLineBreaks)) {
    return prev.html;
  }
  if (!PLAIN_INLINE_RE.test(src) && !opts.preserveLineBreaks) {
    const collapsed = src.replace(/\n+/g, ' ');
    el.textContent = collapsed;
    const escaped = escapeHtml(collapsed);
    LAST_RENDER.set(el, { mode: 'inline', text: src, katex: katexImpl, preserve: false, html: escaped });
    return escaped;
  }
  const html = richInlineToHtml(src, opts);
  mountSafeHtml(el, html);
  LAST_RENDER.set(el, { mode: 'inline', text: src, katex: katexImpl, preserve: Boolean(opts.preserveLineBreaks), html });
  return html;
}

/** Incrementally renders streaming Markdown + LaTeX into `el` without flickering red error boxes. */
export function renderRichStream(el, text, opts = {}) {
  if (!el) return '';
  const src = normalizeInput(text);
  const katexImpl = resolveKatex(opts);
  const inline = Boolean(opts.inline);
  const prev = LAST_RENDER.get(el);
  if (prev && prev.mode === 'stream' && prev.text === src && prev.katex === katexImpl && prev.inline === inline) {
    return prev.html;
  }
  const html = richStreamToHtml(src, opts);
  mountSafeHtml(el, html);
  LAST_RENDER.set(el, { mode: 'stream', text: src, katex: katexImpl, inline, html });
  if (!inline) installEqrefNavigation(el);
  return html;
}

/** Renders a live LaTeX manuscript (`.tex`) or Markdown (`.md`) buffer preview into `el`. */
export function renderLatexPreview(el, source, opts = {}) {
  if (!el) return '';
  const src = normalizeInput(source);
  if (!src.trim()) {
    if (typeof document !== 'undefined' && typeof document.createElement === 'function' && typeof el.replaceChildren === 'function') {
      const p = document.createElement('p');
      p.style.color = 'var(--ink-muted)';
      p.textContent = 'Empty TeX buffer.';
      el.replaceChildren(p);
    } else {
      mountSafeHtml(el, '<p style="color:var(--ink-muted)">Empty TeX buffer.</p>');
    }
    LAST_RENDER.delete(el);
    return '';
  }
  if (typeof opts.path === 'string' && /\.md$/i.test(opts.path)) {
    return renderRichBlock(el, src, opts);
  }
  const html = latexDocumentToRenderedHtml(src, {
    katex: resolveKatex(opts),
    state: opts.state,
    fallbackOnError: true,
  });
  if (!html) {
    mountSafeHtml(el, '<p style="color:var(--ink-muted)">Empty TeX buffer.</p>');
    LAST_RENDER.delete(el);
    return '';
  }
  mountSafeHtml(el, html);
  LAST_RENDER.set(el, { mode: 'latex', text: src, katex: resolveKatex(opts) });
  installEqrefNavigation(el);
  return html;
}
