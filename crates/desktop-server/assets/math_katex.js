// Ported in part from Kandinsky (github.com/antimajorana/kandinsky, 833a95f), the same author's project.
// KaTeX option builder, session/document macro tables, compatibility rewrites, caching, and error rendering.
import { escapeHtml } from './code_highlight.js';
import { normalizeEqnarrayBody } from './math_scan.js';
import { replaceEqrefsInTex } from './math_equations.js';

export const SEED_MACROS = Object.freeze({
  '\\R': '\\mathbb{R}',
  '\\C': '\\mathbb{C}',
  '\\N': '\\mathbb{N}',
  '\\Z': '\\mathbb{Z}',
  '\\ket': '\\left| #1\\right\\rangle',
  '\\bra': '\\left\\langle #1\\right|',
  '\\braket': '\\left\\langle #1\\right\\rangle',
  '\\Tr': '\\operatorname{Tr}',
  '\\mbox': '\\text{#1}',
});

const CACHE_LIMIT = 500;
const builtinDefined = new Map();

function macroSignature(val) {
  if (typeof val === 'string') return `s:${val}`;
  if (val && typeof val === 'object' && Array.isArray(val.tokens)) {
    const toks = val.tokens.map((t) => (t && typeof t.text === 'string' ? t.text : '')).join('\u0001');
    const delims = Array.isArray(val.delimiters)
      ? val.delimiters.map((d) => (Array.isArray(d) ? d.join('\u0002') : '')).join('\u0003')
      : '';
    return `t:${val.numArgs ?? 0}:${val.unexpandable ? 1 : 0}:${delims}:${toks}`;
  }
  return `o:${String(val)}`;
}

function buildSigs(macros) {
  const sigs = new Map();
  for (const [k, v] of Object.entries(macros)) sigs.set(k, macroSignature(v));
  return sigs;
}

export function createMathState(extraMacros = null) {
  const macros = { ...SEED_MACROS, ...(extraMacros || {}) };
  return { macros, sigs: buildSigs(macros), cache: new Map(), fp: 0 };
}

const defaultState = createMathState();

export function getDefaultMathState() {
  return defaultState;
}

export function resetMathMacros() {
  for (const k of Object.keys(defaultState.macros)) delete defaultState.macros[k];
  Object.assign(defaultState.macros, SEED_MACROS);
  defaultState.sigs = buildSigs(defaultState.macros);
  defaultState.cache.clear();
  defaultState.fp += 1;
}

export function clearMathCache(state = defaultState) {
  state.cache.clear();
}

export function katexOptions(display, state = defaultState) {
  return {
    displayMode: Boolean(display),
    output: 'html',
    strict: 'ignore',
    throwOnError: false,
    globalGroup: true,
    errorColor: 'var(--status-err)',
    macros: state.macros,
  };
}

export function isMacroDefined(name, katexImpl, state = defaultState) {
  if (Object.prototype.hasOwnProperty.call(state.macros, `\\${name}`)) return true;
  let hit = builtinDefined.get(name);
  if (hit === undefined && katexImpl && typeof katexImpl.renderToString === 'function') {
    try {
      katexImpl.renderToString(`\\newcommand{\\${name}}{}`, { throwOnError: true, strict: 'ignore', macros: {} });
      hit = false;
    } catch (e) {
      hit = /attempting to redefine|already defined/i.test(String(e?.message ?? e));
    }
    builtinDefined.set(name, hit);
  }
  return Boolean(hit);
}

export function rewriteNewcommands(tex, katexImpl, state = defaultState) {
  const seen = new Set();
  return tex.replace(/\\(re)?newcommand\*?\s*\{?\\([A-Za-z]+)\}?/g, (_m, _re, name) => {
    const exists = seen.has(name) || isMacroDefined(name, katexImpl, state);
    seen.add(name);
    return `\\${exists ? 'renewcommand' : 'newcommand'}{\\${name}}`;
  });
}

function findClosingBrace(str, openIdx) {
  if (str[openIdx] !== '{') return -1;
  let depth = 1;
  for (let i = openIdx + 1; i < str.length; i += 1) {
    if (str[i] === '\\') { i += 1; continue; }
    if (str[i] === '{') depth += 1;
    else if (str[i] === '}' && --depth === 0) return i;
  }
  return -1;
}

function repairTextBody(body) {
  let out = '';
  let nestedMath = null;
  for (let i = 0; i < body.length; ) {
    const ch = body[i];
    if (ch === '\\') {
      const next = body[i + 1];
      if (next === undefined) { out += '\\'; i += 1; continue; }
      if (next === '(' && !nestedMath) { nestedMath = '('; out += '\\('; i += 2; continue; }
      if (next === ')' && nestedMath === '(') { nestedMath = null; out += '\\)'; i += 2; continue; }
      if (nestedMath && body.startsWith('\\text', i) && !/[A-Za-z]/.test(body[i + 5] || '')) {
        let j = i + 5;
        while (j < body.length && (body[j] === ' ' || body[j] === '\t')) j += 1;
        const close = body[j] === '{' ? findClosingBrace(body, j) : -1;
        if (close !== -1) {
          out += `${body.slice(i, j + 1)}${repairTextBody(body.slice(j + 1, close))}}`;
          i = close + 1;
          continue;
        }
      }
      out += ch + next;
      i += 2;
      continue;
    }
    if (ch === '$') {
      if (!nestedMath) nestedMath = '$';
      else if (nestedMath === '$') nestedMath = null;
      out += '$';
      i += 1;
      continue;
    }
    if (!nestedMath && ch === '_') { out += '\\_'; i += 1; continue; }
    if (!nestedMath && ch === '^') { out += '\\^{}'; i += 1; continue; }
    out += ch;
    i += 1;
  }
  return out;
}

export function repairTextCmd(tex) {
  const s = String(tex ?? '');
  let out = '';
  for (let i = 0; i < s.length; ) {
    if (s[i] === '\\') {
      if (s.startsWith('\\text', i) && !/[A-Za-z]/.test(s[i + 5] || '')) {
        let j = i + 5;
        while (j < s.length && (s[j] === ' ' || s[j] === '\t')) j += 1;
        const close = s[j] === '{' ? findClosingBrace(s, j) : -1;
        if (close !== -1) {
          out += `${s.slice(i, j + 1)}${repairTextBody(s.slice(j + 1, close))}}`;
          i = close + 1;
          continue;
        }
      }
      out += s[i] + (s[i + 1] ?? '');
      i += 2;
      continue;
    }
    out += s[i];
    i += 1;
  }
  return out;
}

export function stripTagCommands(tex) {
  const s = String(tex ?? '');
  let out = '';
  for (let i = 0; i < s.length; ) {
    if (s[i] === '\\') {
      if (s.startsWith('\\tag', i) && !/[A-Za-z]/.test(s[i + 4] || '')) {
        let j = i + 4;
        if (s[j] === '*') j += 1;
        while (j < s.length && /\s/.test(s[j])) j += 1;
        if (s[j] === '{') {
          const close = findClosingBrace(s, j);
          if (close !== -1) { i = close + 1; continue; }
        }
      }
      const noTag = /^\\(?:notag|nonumber)(?![A-Za-z])/.exec(s.slice(i));
      if (noTag) { i += noTag[0].length; continue; }
      out += s[i] + (s[i + 1] ?? '');
      i += 2;
      continue;
    }
    out += s[i];
    i += 1;
  }
  return out;
}

export function prepareInlineTex(rawTex) {
  let s = stripTagCommands(String(rawTex ?? '').replace(/\\label\{[^{}]*\}/g, ''));
  s = s.replace(/\\(?:begin|end)\{subequations\}/g, '')
    .replace(/\\(?:begin|end)\{equation\*?\}/g, '')
    .replace(/\\(begin|end)\{multline\*?\}/g, '\\$1{gathered}')
    .replace(/\\(begin|end)\{gather\*?\}/g, '\\$1{gathered}')
    .replace(/\\(begin|end)\{align\*?\}/g, '\\$1{aligned}')
    .replace(/\\(begin|end)\{flalign\*?\}/g, '\\$1{aligned}')
    .replace(/\\(begin|end)\{alignat\*?\}/g, '\\$1{alignedat}')
    .replace(/\\begin\{eqnarray\*?\}([\s\S]*?)\\end\{eqnarray\*?\}/g, (_, b) => `\\begin{aligned}${normalizeEqnarrayBody(b)}\\end{aligned}`);
  return s.trim();
}

export function normalizeDisplayEnvsForKatex(rawTex) {
  let s = String(rawTex ?? '').replace(/\\label\{[^{}]*\}/g, '');
  s = s.replace(/\\(?:begin|end)\{subequations\}/g, '')
    .replace(/\\(?:begin|end)\{equation\*?\}/g, '')
    .replace(/\\(begin|end)\{multline\*?\}/g, '\\$1{gathered}')
    .replace(/\\(begin|end)\{flalign\*?\}/g, '\\$1{align*}')
    .replace(/\\(begin|end)\{align\}/g, '\\$1{align*}')
    .replace(/\\(begin|end)\{gather\}/g, '\\$1{gather*}')
    .replace(/\\(begin|end)\{alignat\}/g, '\\$1{alignat*}')
    .replace(/\\begin\{eqnarray\*?\}([\s\S]*?)\\end\{eqnarray\*?\}/g, (_, b) => `\\begin{align*}${normalizeEqnarrayBody(b)}\\end{align*}`);
  return s.trim();
}

export function prepareTex(rawTex, {
  display = false, inlineOnly = false, katex = null, state = defaultState,
  eqPrep = null, eqRefs = null, eqNumbered = false,
} = {}) {
  let s = String(rawTex ?? '');
  if (typeof eqPrep === 'function') s = eqPrep(s);
  if (s.includes('\\eqref{')) s = replaceEqrefsInTex(s, eqRefs);
  if (inlineOnly || !display) s = prepareInlineTex(s);
  else if (!eqNumbered && typeof eqPrep !== 'function') s = normalizeDisplayEnvsForKatex(s);
  s = rewriteNewcommands(s, katex, state);
  s = repairTextCmd(s);
  return s;
}

function cleanupInternalMacros(state) {
  for (const k of Object.keys(state.macros)) {
    if (k.startsWith('\\@') || k.startsWith('@')) delete state.macros[k];
  }
}

export function syncMathMacros(state = defaultState) {
  cleanupInternalMacros(state);
  const changed = [];
  for (const [k, v] of Object.entries(state.macros)) {
    const sig = macroSignature(v);
    if (state.sigs.get(k) !== sig) {
      state.sigs.set(k, sig);
      changed.push(k);
    }
  }
  for (const k of [...state.sigs.keys()]) {
    if (!Object.prototype.hasOwnProperty.call(state.macros, k)) {
      state.sigs.delete(k);
      changed.push(k);
    }
  }
  if (changed.length > 0) state.fp += 1;
  return changed;
}

function usedBeforeDefinition(tex, macroKey) {
  const name = macroKey.startsWith('\\') ? macroKey.slice(1) : macroKey;
  if (!/^[A-Za-z]+$/.test(name)) return true;
  const defRe = new RegExp(`\\\\(?:[gxep]?def|let|(?:re)?newcommand\\*?)\\s*\\{?\\\\${name}(?![A-Za-z])`);
  const useRe = new RegExp(`\\\\${name}(?![A-Za-z])`);
  const defMatch = defRe.exec(tex);
  const useMatch = useRe.exec(tex);
  if (!defMatch || !useMatch) return false;
  return useMatch.index < defMatch.index;
}

function setCached(cache, key, val) {
  if (cache.size >= CACHE_LIMIT) {
    const oldest = cache.keys().next().value;
    if (oldest !== undefined) cache.delete(oldest);
  }
  cache.set(key, val);
}

export function renderFormulaHtml(tok, ctx = {}) {
  if (!tok) return '';
  const katexImpl = ctx.katex ?? globalThis.window?.katex;
  const state = ctx.state ?? defaultState;
  const display = Boolean(tok.display) && !ctx.inlineOnly;
  const fallbackOnError = Boolean(ctx.fallbackOnError);
  const source = String(tok.raw ?? tok.tex ?? '');
  const glue = !display && tok.glue ? String(tok.glue) : '';

  if (!katexImpl || typeof katexImpl.renderToString !== 'function') {
    const cls = fallbackOnError ? 'math-source-fallback math-pending' : 'math-pending';
    const tag = fallbackOnError ? 'code' : 'span';
    const pending = `<${tag} class="${cls}" data-display="${display ? '1' : '0'}">${escapeHtml(source)}</${tag}>`;
    return glue ? `<span class="math-glue">${pending}${escapeHtml(glue)}</span>` : pending;
  }

  const prepared = prepareTex(tok.prepared ?? tok.tex ?? source, {
    display,
    inlineOnly: Boolean(ctx.inlineOnly),
    katex: katexImpl,
    state,
    eqPrep: tok.eqPrep ?? ctx.eqPrep ?? null,
    eqRefs: ctx.eqRefs ?? null,
    eqNumbered: Boolean(tok.eqNumbered),
  });

  const key = `${display ? '1' : '0'}\u0000${prepared}\u0000${state.fp}`;
  let rendered = state.cache.get(key);
  if (rendered !== undefined && fallbackOnError && rendered.includes('katex-error')) {
    rendered = undefined;
  }

  if (rendered === undefined) {
    try {
      const kOpts = fallbackOnError
        ? { ...katexOptions(display, state), throwOnError: true }
        : katexOptions(display, state);
      const out = katexImpl.renderToString(prepared, kOpts);
      if (fallbackOnError && String(out).includes('katex-error')) {
        rendered = `<code class="math-source-fallback">${escapeHtml(source)}</code>`;
      } else {
        rendered = out;
        const changed = syncMathMacros(state);
        if (changed.length === 0) {
          setCached(state.cache, key, rendered);
        } else if (!changed.some((k) => usedBeforeDefinition(prepared, k))) {
          const postPrepared = rewriteNewcommands(prepared, katexImpl, state);
          const postKey = `${display ? '1' : '0'}\u0000${postPrepared}\u0000${state.fp}`;
          setCached(state.cache, postKey, rendered);
        }
      }
    } catch {
      cleanupInternalMacros(state);
      rendered = fallbackOnError
        ? `<code class="math-source-fallback">${escapeHtml(source)}</code>`
        : `<code class="math-error">${escapeHtml(source)}</code>`;
    }
  }

  if (display) {
    const tag = tok.inlineDisplay ? 'span' : 'div';
    const cls = tok.inlineDisplay ? 'math-display' : 'math-display math-block';
    const eqIdAttr = tok.eqId ? ` data-eq-id="${escapeHtml(tok.eqId)}"` : '';
    const extraIds = Array.isArray(tok.eqIds) && tok.eqIds.length > 1
      ? ` data-eq-ids="${escapeHtml(tok.eqIds.join(' '))}"`
      : '';
    const texAttr = ` data-tex="${escapeHtml(source)}" aria-label="${escapeHtml(source)}"`;
    return `<${tag} class="${cls}"${eqIdAttr}${extraIds}${texAttr}>${rendered}</${tag}>`;
  }

  return glue ? `<span class="math-glue">${rendered}${escapeHtml(glue)}</span>` : rendered;
}
