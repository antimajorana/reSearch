// Field sections and DOM helpers for the Solve setup card.

import { katexOptions } from './math_katex.js';
import { MATH_ENVS, extractMath, findMatchingEnvEnd } from './math_scan.js';
import { createThreeStepModelPicker } from './model_picker_3step.js';
import { renderRichBlock } from './rich_render.js';
import {
  SAME_MODEL_DETAIL, SAME_MODEL_WARNING, SOLVE_PROVIDERS_HINT, SYMBOL_ASSUMPTION_PRESETS,
  TIER_NUMERIC_WORD, TIER_VERIFIED_WORD, formatCriterionLabel,
  markDoneToggled, markFieldOwned, markSymbolEdited, markSymbolRemoved,
} from './solve_state.js';
import { formatLimitsSummary } from './solve_state_roles.js';

export function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

export function textInput(cls, placeholder, value, onInput, ariaLabel = null) {
  const inp = el('input', cls);
  inp.type = 'text';
  inp.placeholder = placeholder;
  inp.value = value;
  if (ariaLabel) inp.setAttribute('aria-label', ariaLabel);
  inp.addEventListener('input', (ev) => onInput(ev.target.value));
  return inp;
}

export function checkboxRow(labelText, checked, testId, onChange) {
  const row = el('label', 'solve-check-row');
  const box = el('input');
  box.type = 'checkbox';
  box.checked = Boolean(checked);
  if (testId) box.setAttribute('data-testid', testId);
  box.addEventListener('change', (ev) => onChange(Boolean(ev.target.checked)));
  row.append(box, el('span', '', labelText));
  return row;
}

function stripLeadingOptAndLabels(inner) {
  let s = inner;
  let consumedOpt = false;
  while (true) {
    const lbl = /^\s*\\label\{[^{}]*\}/.exec(s);
    if (lbl) { s = s.slice(lbl[0].length); continue; }
    if (!consumedOpt) {
      const optStart = /^[ \t]*\[/.exec(s);
      if (optStart) {
        let depth = 1;
        let i = optStart[0].length;
        for (; i < s.length && depth > 0; i += 1) {
          if (s[i] === '\n' || s[i] === '\r') { depth = -1; break; }
          if (s[i] === '\\' && i + 1 < s.length) { i += 1; continue; }
          if (s[i] === '[') depth += 1;
          else if (s[i] === ']') depth -= 1;
        }
        if (depth === 0) { s = s.slice(i); consumedOpt = true; continue; }
      }
    }
    break;
  }
  return s;
}

export function stripOuterTexEnvWrappers(raw) {
  const original = String(raw ?? '');
  let cur = original.trim();
  let stripped = false;
  for (let depth = 0; depth < 6; depth += 1) {
    const open = /^\\begin\{([A-Za-z0-9_*-]+)\}/.exec(cur);
    if (!open) break;
    const env = open[1];
    if (MATH_ENVS.has(env)) break;
    const endIdx = findMatchingEnvEnd(cur, env, open[0].length);
    if (endIdx !== cur.length) break;
    const closeTag = `\\end{${env}}`;
    const inner = cur.slice(open[0].length, cur.length - closeTag.length);
    cur = stripLeadingOptAndLabels(inner).trim();
    stripped = true;
  }
  return stripped ? cur : original;
}

// Live statement math preview: routes through rich_render.js (renderRichBlock) when KaTeX renderToString
// is available, with pure-DOM fallback for headless/katex.render-only environments and zero raw innerHTML.
export function renderSafeMathPreview(container, rawText, katexImpl = globalThis.window?.katex) {
  if (!container) return '';
  const text = String(rawText ?? '');
  if (!text.trim()) {
    container.replaceChildren();
    container.append(el('span', 'solve-preview-empty', 'Live math preview appears here as you type.'));
    return '';
  }
  const cleaned = stripOuterTexEnvWrappers(text);
  if (!cleaned.trim()) {
    container.replaceChildren();
    container.append(el('span', 'solve-preview-empty', 'Live math preview appears here as you type.'));
    return '';
  }
  if (katexImpl && typeof katexImpl.renderToString === 'function') {
    return renderRichBlock(container, cleaned, { katex: katexImpl });
  }
  container.replaceChildren();
  const tokens = [];
  const marked = extractMath(cleaned.replace(/\u0000/g, ''), tokens, {
    protectInlineCode: true,
    allowSingleDollar: true,
    preserveRaw: true,
  });
  let last = 0;
  for (const m of marked.matchAll(/\u0000M(\d+)\u0000/g)) {
    const plain = marked.slice(last, m.index);
    if (plain) container.append(el('span', 'solve-preview-text', plain));
    const tok = tokens[Number(m[1])];
    if (tok) {
      const mathEl = el('span', tok.display ? 'solve-preview-math is-display' : 'solve-preview-math');
      if (katexImpl && typeof katexImpl.render === 'function') {
        try {
          katexImpl.render(tok.tex, mathEl, { ...katexOptions(tok.display), throwOnError: true });
        } catch {
          mathEl.replaceChildren();
          mathEl.append(el('code', 'math-source-fallback', tok.raw ?? tok.tex));
        }
      } else {
        mathEl.append(el('code', 'math-source-fallback math-pending', tok.raw ?? tok.tex));
      }
      container.append(mathEl);
    }
    last = m.index + m[0].length;
  }
  const tail = marked.slice(last);
  if (tail) container.append(el('span', 'solve-preview-text', tail));
  return '';
}

const PROVIDER_HEADINGS = Object.freeze({
  anthropic: 'Anthropic',
  openai: 'OpenAI',
  chatgpt: 'ChatGPT',
  gemini: 'Google Gemini',
  ollama: 'Ollama',
});

function providerTokens(providerLabel, providerId) {
  const out = new Set();
  const push = (v) => {
    const s = String(v || '').trim();
    if (s) out.add(s);
  };
  push(providerLabel);
  const base = String(providerLabel || '').split(/\s*(?:\(|·)/)[0].trim();
  push(base);
  if (/\s+api$/i.test(base)) push(base.replace(/\s+api$/i, '').trim());
  push(providerId);
  const known = PROVIDER_HEADINGS[String(providerId || '').trim().toLowerCase()];
  if (known) push(known);
  return [...out].sort((a, b) => b.length - a.length);
}

export function formatShortModelLabel(rawLabel, modelId, providerLabel = '', providerId = '') {
  const fallback = String(modelId || rawLabel || '').trim();
  let text = String(rawLabel || modelId || '').trim();
  if (!text) return fallback;
  if (/^models\//i.test(text)) text = text.slice(7).trim();
  const tokens = providerTokens(providerLabel, providerId);
  for (const tok of tokens) {
    const esc = tok.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const strippedPrefix = text.replace(new RegExp(`^${esc}(?:\\s*(?:/|:|·|—)\\s*|\\s+-\\s+)`, 'i'), '').trim();
    if (strippedPrefix && strippedPrefix !== text) { text = strippedPrefix; break; }
  }
  for (const tok of tokens) {
    const esc = tok.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const strippedSuffix = text
      .replace(new RegExp(`(?:\\s*\\(${esc}\\)|\\s*(?:·|—|/)\\s*${esc}|\\s+-\\s+${esc})$`, 'i'), '')
      .trim();
    if (strippedSuffix && strippedSuffix !== text) { text = strippedSuffix; break; }
  }
  return text || fallback;
}

function resolveProviderHeading(item) {
  const explicit = String(item?.providerLabel || '').trim();
  if (explicit) return explicit;
  const rawLabel = String(item?.label || '').trim();
  const slashIdx = rawLabel.indexOf(' / ');
  if (slashIdx > 0) return rawLabel.slice(0, slashIdx).trim();
  const key = String(item?.provider || '').trim().toLowerCase();
  return PROVIDER_HEADINGS[key] || String(item?.provider || 'Provider');
}

export function buildModelOptions(selectEl, models, current) {
  selectEl.replaceChildren();
  const noneOpt = el('option', '', 'Not selected');
  noneOpt.value = '';
  selectEl.append(noneOpt);
  const currentKey = current?.provider && current?.model ? `${current.provider}::${current.model}` : '';
  let seenCurrent = false;
  const groupsByProvider = new Map();
  for (const item of Array.isArray(models) ? models : []) {
    const provider = String(item?.provider || '').trim();
    const model = String(item?.model || '').trim();
    if (!provider || !model) continue;
    let group = groupsByProvider.get(provider);
    if (!group) {
      group = { provider, label: resolveProviderHeading(item), items: [] };
      groupsByProvider.set(provider, group);
    }
    group.items.push(item);
  }
  for (const group of groupsByProvider.values()) {
    const og = el('optgroup');
    og.label = group.label;
    og.setAttribute('label', group.label);
    for (const item of group.items) {
      const key = `${item.provider}::${item.model}`;
      if (key === currentKey) seenCurrent = true;
      const opt = el('option', '', formatShortModelLabel(item.label, item.model, group.label, item.provider));
      opt.value = key;
      opt.title = String(item.model);
      if (key === currentKey) opt.selected = true;
      og.append(opt);
    }
    if (currentKey && !seenCurrent && current.provider === group.provider) {
      const opt = el('option', '', formatShortModelLabel(current.model, current.model, group.label, current.provider));
      opt.value = currentKey;
      opt.title = String(current.model);
      opt.selected = true;
      og.append(opt);
      seenCurrent = true;
    }
    selectEl.append(og);
  }
  if (currentKey && !seenCurrent) {
    const heading = resolveProviderHeading({ provider: current.provider, label: '' });
    const og = el('optgroup');
    og.label = heading;
    og.setAttribute('label', heading);
    const opt = el('option', '', formatShortModelLabel(current.model, current.model, heading, current.provider));
    opt.value = currentKey;
    opt.title = String(current.model);
    opt.selected = true;
    og.append(opt);
    selectEl.append(og);
  }
  selectEl.value = currentKey;
}

export function parseModelKey(val) {
  const s = String(val || '');
  const idx = s.indexOf('::');
  if (idx < 0) return { provider: '', model: '' };
  return { provider: s.slice(0, idx), model: s.slice(idx + 2) };
}

export function renderSymbolsSection(card, state, render) {
  const sec = el('div', 'solve-field');
  const head = el('div', 'solve-field-head');
  head.append(el('label', 'solve-label', 'Symbols and assumptions'));
  const addBtn = el('button', 'pill-btn sm', '+ Add symbol');
  addBtn.type = 'button';
  addBtn.setAttribute('data-action', 'add-symbol');
  addBtn.addEventListener('click', () => {
    state.symbols.push({ name: '', assumptions: ['real'] });
    render();
  });
  head.append(addBtn);
  sec.append(head);

  const table = el('div', 'solve-table');
  table.setAttribute('data-testid', 'solve-symbols-table');
  if (state.symbols.length === 0) {
    table.append(el('div', 'solve-muted', 'Detected symbols from your statement appear here.'));
  }
  state.symbols.forEach((sym, idx) => {
    const row = el('div', 'solve-table-row');
    const nameIn = el('input', 'text-input solve-sym-name');
    nameIn.type = 'text';
    nameIn.value = sym.name;
    nameIn.placeholder = 'symbol';
    nameIn.setAttribute('aria-label', `Symbol ${idx + 1} name`);
    nameIn.addEventListener('input', (ev) => {
      const prev = sym.name;
      sym.name = ev.target.value;
      markSymbolEdited(state, sym.name, prev);
    });

    const assumpSel = el('select', 'compact-select solve-sym-assump');
    assumpSel.setAttribute('aria-label', `Symbol ${idx + 1} assumptions`);
    const curText = sym.assumptions.join(', ') || 'real';
    const presets = SYMBOL_ASSUMPTION_PRESETS.includes(curText)
      ? SYMBOL_ASSUMPTION_PRESETS
      : [curText, ...SYMBOL_ASSUMPTION_PRESETS];
    for (const preset of presets) {
      const opt = el('option', '', preset);
      opt.value = preset;
      if (preset === curText) opt.selected = true;
      assumpSel.append(opt);
    }
    assumpSel.value = curText;
    assumpSel.addEventListener('change', (ev) => {
      sym.assumptions = String(ev.target.value || '').split(',').map((x) => x.trim()).filter(Boolean);
      markSymbolEdited(state, sym.name);
    });

    const delBtn = el('button', 'pill-btn sm', 'Remove');
    delBtn.type = 'button';
    delBtn.setAttribute('aria-label', `Remove symbol ${idx + 1}`);
    delBtn.addEventListener('click', () => {
      markSymbolRemoved(state, sym.name);
      state.symbols.splice(idx, 1);
      render();
    });
    row.append(nameIn, assumpSel, delBtn);
    table.append(row);
  });
  sec.append(table);
  card.append(sec);
}

export function renderDimensionsSection(card, state, render) {
  const sec = el('div', 'solve-field');
  const head = el('div', 'solve-field-head');
  head.append(el('label', 'solve-label', 'Dimensions (optional)'));
  const addBtn = el('button', 'pill-btn sm', '+ Add dimension');
  addBtn.type = 'button';
  addBtn.setAttribute('data-action', 'add-dimension');
  addBtn.addEventListener('click', () => {
    state.dimensions.push({ symbol: '', base: 'mass', power: '1' });
    markFieldOwned(state, 'dimensions');
    render();
  });
  head.append(addBtn);
  sec.append(head);

  const table = el('div', 'solve-table');
  table.setAttribute('data-testid', 'solve-dimensions-table');
  state.dimensions.forEach((dim, idx) => {
    const row = el('div', 'solve-table-row solve-table-row--dims');
    const symIn = textInput('text-input', 'symbol', dim.symbol, (v) => {
      dim.symbol = v;
      markFieldOwned(state, 'dimensions');
    }, `Dimension ${idx + 1} symbol`);
    const baseIn = textInput('text-input', 'base (e.g. mass)', dim.base, (v) => {
      dim.base = v;
      markFieldOwned(state, 'dimensions');
    }, `Dimension ${idx + 1} base`);
    const powIn = textInput('text-input', 'power (e.g. 1)', dim.power, (v) => {
      dim.power = v;
      markFieldOwned(state, 'dimensions');
    }, `Dimension ${idx + 1} power`);
    const delBtn = el('button', 'pill-btn sm', 'Remove');
    delBtn.type = 'button';
    delBtn.setAttribute('aria-label', `Remove dimension ${idx + 1}`);
    delBtn.addEventListener('click', () => {
      state.dimensions.splice(idx, 1);
      markFieldOwned(state, 'dimensions');
      render();
    });
    row.append(symIn, baseIn, powIn, delBtn);
    table.append(row);
  });
  sec.append(table);
  card.append(sec);
}

export function renderChecklistSection(card, state, render) {
  const sec = el('div', 'solve-field');
  sec.append(el('label', 'solve-label', 'Done checklist'));

  if (state.taskKind !== 'prove') {
    const tierRow = el('div', 'solve-tier-toggle');
    tierRow.append(
      checkboxRow(
        `Allow ${TIER_NUMERIC_WORD} (instead of requiring exact ${TIER_VERIFIED_WORD})`,
        state.allowNumericTarget,
        'solve-allow-numeric-toggle',
        (checked) => {
          state.allowNumericTarget = checked;
          const targetTier = checked ? 'checked_numerically' : 'verified';
          for (const item of state.done) {
            if (item.id === 'final_result_tier' || item.id === 'closure_checked') {
              item.params = { ...(item.params || {}), tier: targetTier };
            }
          }
          render();
        },
      ),
      checkboxRow(`Every step ${TIER_VERIFIED_WORD}`, state.everyStepVerified, 'solve-every-step-verified', (c) => {
        state.everyStepVerified = c;
      }),
    );
    sec.append(tierRow);
  }

  const list = el('div', 'solve-checklist');
  list.setAttribute('data-testid', 'solve-done-checklist');
  state.done.forEach((crit) => {
    const testId = crit?.id ? `solve-done-${crit.id}` : null;
    list.append(checkboxRow(formatCriterionLabel(crit), crit.enabled !== false, testId, (c) => {
      crit.enabled = c;
      markDoneToggled(state, crit?.id, c);
    }));
  });
  sec.append(list);
  card.append(sec);
}

export function renderConventionsSection(container, state) {
  const convField = el('div', 'solve-field');
  const convLabel = el('label', 'solve-label', 'Conventions (max 2,000 chars)');
  convLabel.setAttribute('for', 'solve-conventions-input');
  convField.append(convLabel);
  const convIn = el('textarea', 'text-input solve-conventions-input');
  convIn.id = 'solve-conventions-input';
  convIn.rows = 2;
  convIn.value = state.conventions;
  convIn.placeholder = 'Euclidean signature, hbar = c = 1, MS-bar…';
  convIn.setAttribute('maxlength', '2000');
  convIn.setAttribute('data-testid', 'solve-conventions-input');
  convIn.addEventListener('input', (ev) => {
    state.conventions = ev.target.value;
    markFieldOwned(state, 'conventions');
  });
  convField.append(convIn);
  container.append(convField);
}

export function hasPendingApprovalAttention(state) {
  const ag = state?.approvalGrants;
  if (!ag || typeof ag !== 'object') return false;
  if (Array.isArray(ag.pending_approvals) && ag.pending_approvals.length > 0) return true;
  const grants = Array.isArray(ag.grants) ? ag.grants : [];
  return grants.some((g) => g && !g.granted && (
    g.status === 'pending' || g.status === 'error' || g.status === 'denied' || Boolean(g.call_id)
  ));
}

export function formatOptionsHint(state) {
  const parts = [];
  const symCount = (Array.isArray(state?.symbols) ? state.symbols : [])
    .filter((s) => String(s?.name || '').trim()).length;
  if (symCount > 0) parts.push(`${symCount} symbol${symCount === 1 ? '' : 's'}`);
  if (String(state?.conventions || '').trim()) parts.push('conventions');
  const dimCount = (Array.isArray(state?.dimensions) ? state.dimensions : [])
    .filter((d) => String(d?.symbol || '').trim()).length;
  if (dimCount > 0) parts.push(`${dimCount} dimension${dimCount === 1 ? '' : 's'}`);
  const needsApproval = hasPendingApprovalAttention(state);
  const grantCount = Array.isArray(state?.approvalGrants?.grants) ? state.approvalGrants.grants.length : 0;
  if (needsApproval) parts.push('approval needed');
  else if (state?.autoApproveTools) parts.push('tools auto-approved');
  else if (grantCount > 0) parts.push(`${grantCount} approval${grantCount === 1 ? '' : 's'}`);
  return {
    text: parts.length > 0 ? parts.join(' · ') : 'Conventions, symbols, checklist, approvals',
    attention: needsApproval,
  };
}

export function renderModelsSection(card, state, updateSameModelFlags, render, renderModels = render) {
  const modelSec = el('div', 'solve-models-grid');
  const modelField = (label, prefix, allowCli, current, currentEffort, assign) => {
    const wrap = el('div', 'solve-field');
    wrap.append(el('label', 'solve-label', label));
    const pickerHost = el('div', 'solve-model-picker-host');
    createThreeStepModelPicker(pickerHost, {
      testIdPrefix: prefix,
      allowEmpty: true,
      allowCli,
      modelValueMode: 'key',
      providers: state.connectedModels,
      loading: !state.modelsLoaded,
      value: { provider: current?.provider || '', model: current?.model || '', effort: currentEffort || '' },
      providerAriaLabel: `${label} provider`,
      modelAriaLabel: label,
      effortAriaLabel: `${label} effort`,
      onChange: (sel) => {
        assign({ provider: sel.provider || '', model: sel.model || '' }, sel.effort || '');
        updateSameModelFlags();
        renderModels();
      },
    });
    wrap.append(pickerHost);
    return wrap;
  };
  modelSec.append(modelField('Solver model', 'solve-solver', true, state.solver, state.solverEffort, (v, eff) => {
    state.solver = v; state.solverEffort = eff; state.solverTouched = true;
  }));
  modelSec.append(modelField(state.workTogether ? 'Second opinion (optional)' : 'Verifier model', 'solve-verifier', true, state.verifier, state.verifierEffort, (v, eff) => {
    state.verifier = v; state.verifierEffort = eff; state.verifierTouched = true;
  }));
  card.append(modelSec);

  const hint = el('p', 'solve-models-hint', state.workTogether ? 'Use Claude Code, Codex CLI, Antigravity, ChatGPT, or an API model. Requests include your given steps and active notes. A second model reviews a step only on request. Algebra checks run locally.' : SOLVE_PROVIDERS_HINT);
  modelSec.hidden = hint.hidden = state.modelsLoaded && !state.modelConnected
    && !state.connectedModels.length && !state.solver?.model && !state.verifier?.model;
  hint.setAttribute('data-testid', 'solve-models-provider-hint');
  card.append(hint);

  if (!state.workTogether && state.sameModel) {
    const warn = el('div', 'solve-warning-banner solve-same-model-banner');
    warn.setAttribute('data-testid', 'solve-same-model-warning');
    warn.setAttribute('role', 'alert');
    warn.append(
      el('strong', 'solve-warning-title', `⚠ ${state.sameModelWarning || SAME_MODEL_WARNING}`),
      el('p', 'solve-warning-detail', SAME_MODEL_DETAIL),
      checkboxRow('Accept same-model review', state.acceptSameModel, 'solve-accept-same-model', (c) => { state.acceptSameModel = c; }),
    );
    card.append(warn);
  }
  renderStageAndReviewControls(card, state, render);
}

export const clampReviewCount = (n) => { const v = Math.floor(Number(n)); return Number.isFinite(v) && v >= 1 ? Math.min(5, v) : 1; };
export const estimateExtraReviewCalls = (reviewCount, callsPerReview = 2) => (clampReviewCount(reviewCount) - 1) * Math.max(1, Math.floor(Number(callsPerReview) || 2));
export function formatReviewCostEstimate(reviewCount, callsPerReview = 2) {
  const c = clampReviewCount(reviewCount);
  return c === 1 ? '1 review (0 extra calls)' : `${c} reviews (+${estimateExtraReviewCalls(c, callsPerReview)} est. calls)`;
}
export function resolveStageCaps(state) {
  const isCalc = String(state?.taskKind || 'calculate') === 'calculate', b = state?.budgets || {};
  const fullMaxCalls = Math.max(1, Math.floor(Number(b.max_model_calls) || (isCalc ? 24 : 60)));
  const pilotMaxCalls = Math.min(fullMaxCalls, Math.max(1, Math.floor(Number(b.pilot_max_model_calls) || (isCalc ? 4 : 6))));
  const d = Number(b.max_debug_depth ?? 2);
  return { pilotMaxCalls, fullMaxCalls, maxDebugDepth: Number.isFinite(d) ? Math.max(1, Math.min(10, Math.floor(d))) : 2 };
}

export function renderStageAndReviewControls(card, state, render) {
  const caps = resolveStageCaps(state), reviewCount = clampReviewCount(state?.budgets?.review_count ?? 1);
  const details = el('details', 'solve-limits-disclosure');
  details.setAttribute('data-testid', 'solve-limits-disclosure');
  const isOpen = state.limitsOpen ?? (state.phase === 'revising');
  details.open = Boolean(isOpen);
  if (isOpen) details.setAttribute('open', ''); else details.removeAttribute?.('open');
  details.addEventListener('toggle', () => { state.limitsOpen = Boolean(details.open); });
  const summary = el('summary', 'solve-limits-summary', formatLimitsSummary(state, caps.fullMaxCalls, reviewCount));
  summary.setAttribute('data-testid', 'solve-limits-summary');
  const syncSummary = () => {
    const raw = state.limitEdit?.id === 'solve-full-cap' ? Number(state.limitEdit.value) : NaN;
    const calls = Number.isFinite(raw) && raw >= 1 ? Math.min(500, Math.floor(raw)) : resolveStageCaps(state).fullMaxCalls;
    summary.textContent = formatLimitsSummary(state, calls, clampReviewCount(state?.budgets?.review_count ?? 1));
  };
  const sec = el('div', 'solve-stage-caps-panel'); sec.setAttribute('data-testid', 'solve-stage-caps');
  const setBudget = (k, v) => { state.budgets = { ...(state.budgets || {}), [k]: v }; markFieldOwned(state, 'budgets'); };
  const capField = (labelText, testId, val, min, max, onEdit) => {
    const wrap = el('label', 'solve-cap-field'), inp = el('input', 'text-input solve-cap-input');
    inp.type = 'number'; inp.min = String(min); inp.max = String(max); inp.value = String(val);
    inp.setAttribute('data-testid', testId); inp.setAttribute('aria-label', labelText);
    // Keep partial numbers through prefill redraws. Clamp dependent caps only on commit.
    if (state.limitEdit?.id === testId) inp.value = state.limitEdit.value;
    inp.addEventListener('input', () => { state.limitEdit = { id: testId, value: inp.value }; if (testId === 'solve-full-cap') syncSummary(); });
    const commit = () => { state.limitEdit = null; onEdit(inp.value, inp); syncSummary(); };
    inp.addEventListener('change', commit);
    inp.addEventListener('blur', () => { if (state.limitEdit?.id === testId) commit(); });
    wrap.append(el('span', 'solve-cap-label', labelText), inp);
    return { wrap, inp };
  };
  const pilotCtl = capField('Pilot call limit', 'solve-pilot-cap', caps.pilotMaxCalls, 1, caps.fullMaxCalls, (raw, inp) => {
    const next = Math.min(resolveStageCaps(state).fullMaxCalls, Math.max(1, Math.floor(Number(raw) || 1)));
    setBudget('pilot_max_model_calls', next); inp.value = String(next);
  });
  const fullCtl = capField('Total model call limit', 'solve-full-cap', caps.fullMaxCalls, 1, 500, (raw, inp) => {
    const next = Math.min(500, Math.max(1, Math.floor(Number(raw) || 1)));
    setBudget('max_model_calls', next); inp.value = String(next);
    pilotCtl.inp.max = String(next);
    if ((state.budgets.pilot_max_model_calls ?? caps.pilotMaxCalls) > next) { state.budgets.pilot_max_model_calls = next; pilotCtl.inp.value = String(next); }
    const legDefault = String(state?.taskKind || 'calculate') === 'calculate' ? 16 : 48;
    if (Number(state.budgets.max_model_calls_per_leg ?? legDefault) > next) state.budgets.max_model_calls_per_leg = next;
  });
  const debugCtl = capField('Debug retry depth', 'solve-debug-depth', caps.maxDebugDepth, 1, 10, (raw, inp) => {
    const next = Math.max(1, Math.min(10, Math.floor(Number(raw) || 1)));
    setBudget('max_debug_depth', next); inp.value = String(next);
  });
  const revWrap = el('label', 'solve-cap-field'), revSel = el('select', 'compact-select solve-review-select');
  revSel.setAttribute('data-testid', 'solve-review-count'); revSel.setAttribute('aria-label', 'Independent reviews');
  for (let n = 1; n <= 5; n += 1) { const opt = el('option', '', String(n)); opt.value = String(n); if (n === reviewCount) opt.selected = true; revSel.append(opt); }
  revSel.value = String(reviewCount);
  const costEl = el('span', 'solve-review-cost', formatReviewCostEstimate(reviewCount));
  costEl.setAttribute('data-testid', 'solve-review-cost');
  revSel.addEventListener('change', (ev) => {
    const next = clampReviewCount(ev.target.value);
    setBudget('review_count', next);
    for (const item of Array.isArray(state.done) ? state.done : []) {
      if (item && (item.kind === 'final_tier_at_least' || item.kind === 'closure_tier_at_least')) {
        item.params = { ...(item.params || {}) };
        if (next > 1) item.params.min_reviews = next; else delete item.params.min_reviews;
      }
    }
    costEl.textContent = formatReviewCostEstimate(next); syncSummary();
    if (typeof render === 'function') render();
  });
  revWrap.append(el('span', 'solve-cap-label', 'Independent reviews'), revSel, costEl);
  if (state.workTogether) sec.append(fullCtl.wrap);
  else sec.append(pilotCtl.wrap, fullCtl.wrap, debugCtl.wrap, revWrap);
  details.append(summary, sec); card.append(details);
}
