import assert from 'node:assert/strict';
import test from 'node:test';

import { createThreeStepModelPicker } from '../assets/model_picker_3step.js';
import { createSolveSetupView } from '../assets/solve_setup.js';

function makeDom() {
  const prevDoc = globalThis.document;
  const makeEl = (tag) => {
    const el = {
      tagName: String(tag).toUpperCase(),
      className: '',
      children: [],
      attributes: new Map(),
      listeners: new Map(),
      value: '',
      textContent: '',
      disabled: false,
      hidden: false,
      selected: false,
      checked: false,
      type: '',
      dataset: {},
      style: {},
      setAttribute(k, v) {
        this.attributes.set(k, String(v));
        if (k === 'value') this.value = String(v);
      },
      getAttribute(k) { return this.attributes.has(k) ? this.attributes.get(k) : null; },
      append(...nodes) {
        for (const n of nodes) {
          if (n == null) continue;
          if (typeof n === 'string') this.children.push({ tagName: '#TEXT', textContent: n, children: [], attributes: new Map() });
          else this.children.push(n);
        }
      },
      replaceChildren(...nodes) { this.children = []; this.append(...nodes); },
      addEventListener(type, fn) {
        if (!this.listeners.has(type)) this.listeners.set(type, []);
        this.listeners.get(type).push(fn);
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const testIdMatch = sel.match(/^\[data-testid="([^"]+)"\]$/);
        const tagMatch = /^[a-z]+$/i.test(sel) ? sel.toUpperCase() : null;
        const walk = (node) => {
          for (const child of node.children || []) {
            if (testIdMatch && child.attributes?.get('data-testid') === testIdMatch[1]) out.push(child);
            else if (tagMatch && child.tagName === tagMatch) out.push(child);
            walk(child);
          }
        };
        walk(this);
        return out;
      },
    };
    el.ownerDocument = doc;
    return el;
  };
  const doc = {
    createElement: (tag) => makeEl(tag),
    createTextNode: (t) => ({ tagName: '#TEXT', textContent: String(t), children: [], attributes: new Map() }),
  };
  globalThis.document = doc;
  return { doc, makeEl, restore: () => { globalThis.document = prevDoc; } };
}

const CHATGPT_GROUP = {
  id: 'chatgpt',
  label: 'ChatGPT',
  short_label: 'ChatGPT',
  models: [{ id: 'gpt-x', base_id: 'gpt-x', label: 'GPT-X', default: true, efforts: [{ id: '', label: 'Default' }] }],
};

test('M10: three-step picker shows loading… instead of (unavailable) while catalog is loading', () => {
  const dom = makeDom();
  try {
    const host = dom.makeEl('div');
    const picker = createThreeStepModelPicker(host, {
      testIdPrefix: 'solve-solver',
      allowEmpty: true,
      providers: [],
      loading: true,
      value: { provider: 'chatgpt', model: 'gpt-x' },
    });
    const provSel = host.querySelector('[data-testid="solve-solver-provider"]');
    const textsBefore = provSel.querySelectorAll('option').map((o) => o.textContent);
    assert.ok(textsBefore.some((t) => t.includes('loading')), `expected loading label, got ${JSON.stringify(textsBefore)}`);
    assert.ok(!textsBefore.some((t) => t.includes('(unavailable)')), `must not flash (unavailable): ${JSON.stringify(textsBefore)}`);

    // Once catalog arrives (loading: false), ChatGPT is cleanly selected with no (unavailable).
    picker.update({ loading: false, providers: [CHATGPT_GROUP] });
    const textsAfter = provSel.querySelectorAll('option').map((o) => o.textContent);
    assert.equal(provSel.value, 'chatgpt');
    assert.ok(!textsAfter.some((t) => t.includes('(unavailable)')));
    assert.ok(!textsAfter.some((t) => t.includes('loading')));
  } finally {
    dom.restore();
  }
});

test('M10: Solve setup prefill before connectedModels resolves does not flash (unavailable)', () => {
  const dom = makeDom();
  try {
    const host = dom.makeEl('div');
    const view = createSolveSetupView(host, {
      initial: {
        statement: 'Compute x^2',
        connectedModels: [],
        modelsLoaded: false,
      },
    });
    // Real handoff/prefill path: prefill returns roles.solver before resolveConnectedModels settles.
    view.applyPrefill({
      roles: { solver: { provider: 'chatgpt', model: 'gpt-x' } },
    });
    const provSel = host.querySelector('[data-testid="solve-solver-provider"]');
    const beforeTexts = provSel.querySelectorAll('option').map((o) => o.textContent);
    assert.ok(
      !beforeTexts.some((t) => t.includes('(unavailable)')),
      `prefill while loading must not show (unavailable): ${JSON.stringify(beforeTexts)}`,
    );

    view.applyView({ connected_models: [CHATGPT_GROUP], model_connected: true });
    const afterSel = host.querySelector('[data-testid="solve-solver-provider"]');
    const afterTexts = afterSel.querySelectorAll('option').map((o) => o.textContent);
    assert.equal(afterSel.value, 'chatgpt');
    assert.ok(!afterTexts.some((t) => t.includes('(unavailable)')));
  } finally {
    dom.restore();
  }
});
