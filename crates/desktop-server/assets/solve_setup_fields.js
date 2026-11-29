// Field-section renderers and DOM primitives for the Solve setup card (split from solve_setup.js).
// Zero modal dialogs; works with zero model connected; zero `innerHTML` writes.

import { katexOptions } from './math_katex.js';
import { extractMath } from './math_scan.js';
import { createThreeStepModelPicker } from './model_picker_3step.js';
import {
  SAME_MODEL_DETAIL,
  SAME_MODEL_WARNING,
  SOLVE_PROVIDERS_HINT,
  SYMBOL_ASSUMPTION_PRESETS,
  TIER_NUMERIC_WORD,
  TIER_VERIFIED_WORD,
  formatCriterionLabel,
} from './solve_state.js';

export function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

export function textInput(cls, placeholder, value, onInput) {
  const inp = el('input', cls);
  inp.type = 'text';
  inp.placeholder = placeholder;
  inp.value = value;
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

// Live statement math preview with zero innerHTML (uses katex.render + textContent only).
export function renderSafeMathPreview(container, rawText, katexImpl = globalThis.window?.katex) {
  if (!container) return;
  const text = String(rawText ?? '');
  container.replaceChildren();
  if (!text.trim()) {
    container.append(el('span', 'solve-preview-empty', 'Live math preview appears here as you type.'));
    return;
  }
  const tokens = [];
  const marked = extractMath(text.replace(/\u0000/g, ''), tokens, {
    protectInlineCode: true,
    allowSingleDollar: true,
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
          katexImpl.render(tok.tex, mathEl, katexOptions(tok.display));
        } catch {
          mathEl.textContent = tok.tex;
        }
      } else {
        mathEl.textContent = tok.tex;
      }
      container.append(mathEl);
    }
    last = m.index + m[0].length;
  }
  const tail = marked.slice(last);
  if (tail) container.append(el('span', 'solve-preview-text', tail));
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
    nameIn.addEventListener('input', (ev) => { sym.name = ev.target.value; });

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
    });

    const delBtn = el('button', 'pill-btn sm', 'Remove');
    delBtn.type = 'button';
    delBtn.addEventListener('click', () => {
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
    render();
  });
  head.append(addBtn);
  sec.append(head);

  const table = el('div', 'solve-table');
  table.setAttribute('data-testid', 'solve-dimensions-table');
  state.dimensions.forEach((dim, idx) => {
    const row = el('div', 'solve-table-row');
    const symIn = textInput('text-input', 'symbol', dim.symbol, (v) => { dim.symbol = v; });
    const baseIn = textInput('text-input', 'base (e.g. mass)', dim.base, (v) => { dim.base = v; });
    const powIn = textInput('text-input', 'power (e.g. 1)', dim.power, (v) => { dim.power = v; });
    const delBtn = el('button', 'pill-btn sm', 'Remove');
    delBtn.type = 'button';
    delBtn.addEventListener('click', () => { state.dimensions.splice(idx, 1); render(); });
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
    list.append(checkboxRow(formatCriterionLabel(crit), crit.enabled !== false, null, (c) => { crit.enabled = c; }));
  });
  sec.append(list);
  card.append(sec);
}

export function renderModelsSection(card, state, updateSameModelFlags, render) {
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
      value: { provider: current?.provider || '', model: current?.model || '', effort: currentEffort || '' },
      providerAriaLabel: `${label} provider`,
      modelAriaLabel: label,
      effortAriaLabel: `${label} effort`,
      onChange: (sel) => {
        assign({ provider: sel.provider || '', model: sel.model || '' }, sel.effort || '');
        updateSameModelFlags();
        render();
      },
    });
    wrap.append(pickerHost);
    return wrap;
  };
  modelSec.append(
    modelField('Solver model', 'solve-solver', true, state.solver, state.solverEffort, (v, eff) => {
      state.solver = v;
      state.solverEffort = eff;
      state.solverTouched = true;
    }),
    modelField('Verifier model', 'solve-verifier', false, state.verifier, state.verifierEffort, (v, eff) => {
      state.verifier = v;
      state.verifierEffort = eff;
      state.verifierTouched = true;
    }),
  );
  card.append(modelSec);

  const hint = el('p', 'solve-models-hint', SOLVE_PROVIDERS_HINT);
  hint.setAttribute('data-testid', 'solve-models-provider-hint');
  card.append(hint);

  if (state.sameModel) {
    const warn = el('div', 'solve-warning-banner solve-same-model-banner');
    warn.setAttribute('data-testid', 'solve-same-model-warning');
    warn.setAttribute('role', 'alert');
    warn.append(
      el('strong', 'solve-warning-title', `⚠ ${state.sameModelWarning || SAME_MODEL_WARNING}`),
      el('p', 'solve-warning-detail', SAME_MODEL_DETAIL),
      checkboxRow('Accept same-model review', state.acceptSameModel, 'solve-accept-same-model', (c) => {
        state.acceptSameModel = c;
      }),
    );
    card.append(warn);
  }
}
