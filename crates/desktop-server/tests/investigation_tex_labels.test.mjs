// Audit F9/F21 (right panel): Investigate section chips render inline TeX, and the node card's
// "From source" block expands the paper's own macros (mapview.macros, e.g. `\def\f{\frac}`).
import assert from 'node:assert/strict';
import path from 'node:path';
import test from 'node:test';
import { createRequire } from 'node:module';

import { crateRoot, makeStageDom } from './stage_dom_fixture.mjs';
import { mathStateForMapview, renderStatementProse } from '../assets/investigation_labels.js';
import { renderInvestigationNodeCard } from '../assets/investigation_node.js';
import { renderReadingPlanStrip } from '../assets/investigation_skip.js';
import { VIEW_MODES, createInvestigateWholeMap } from '../assets/investigation_wholemap.js';
import { getDefaultMathState } from '../assets/math_katex.js';

const katex = createRequire(import.meta.url)(path.join(crateRoot, 'vendor', 'katex', 'katex.min.js'));
const EQ2 = '\\begin{eqnarray}\nS_A&=&\\frac{c}{3}\\cdot\\log\\left(\\f{L}{\\pi a}\\sin\\left(\\f{\\pi l}{L}\\right)\\right),\n'
  + '\\label{eq: EE for CFT_2}\n\\end{eqnarray}';
const PAPER_MACROS = [
  { name: '\\f', arity: 0, body: '\\frac' },
  { name: '\\frac', arity: 2, body: '{#1\\over #2}' },
];

function withDom(fn) {
  const dom = makeStageDom();
  const prevWin = globalThis.window;
  globalThis.window = { katex, addEventListener() {}, removeEventListener() {} };
  try {
    return fn(dom);
  } finally {
    globalThis.window = prevWin;
    dom.restore();
  }
}

test('F21: renderStatementProse expands paper macros only with the per-paper state', () => {
  const mv = { nodes: [], edges: [], macros: PAPER_MACROS };
  const withState = { innerHTML: '', addEventListener() {} };
  renderStatementProse(withState, EQ2, { katex, state: mathStateForMapview(mv) });
  assert.ok(withState.innerHTML.includes('class="katex'), withState.innerHTML);
  assert.ok(!withState.innerHTML.includes('math-source-fallback'), 'macro \\f must expand, not fall back to source');
  assert.ok(!withState.innerHTML.includes('katex-error'));
  // The paper's \frac redefinition never leaks into the shared default state.
  assert.equal(Object.prototype.hasOwnProperty.call(getDefaultMathState().macros, '\\f'), false);
  assert.equal(mathStateForMapview(mv), mathStateForMapview(mv), 'state is cached per mapview');
  assert.equal(mathStateForMapview({ nodes: [] }), undefined);
});

test('F21: node card "From source" renders Eq. (2) with the paper macro \\f', () => withDom((dom) => {
  const mv = { nodes: [{ id: 'eq2', kind: 'equation', label: 'Eq. (2)' }], edges: [], macros: PAPER_MACROS };
  const host = dom.makeEl('div');
  renderInvestigationNodeCard(host, mv, 'eq2', { nodeText: EQ2, katex, hasPdf: false, modelConnected: false });
  const stmt = host.querySelector('.inv-node-statement');
  assert.ok(stmt, 'statement element rendered');
  assert.ok(stmt.innerHTML.includes('class="katex'), stmt.innerHTML);
  assert.ok(!stmt.innerHTML.includes('math-source-fallback'), `raw TeX fallback shown: ${stmt.innerHTML}`);
  // The data-tex attribute keeps the verbatim source for copying; the visible text must not show it.
  assert.ok(!stmt.innerHTML.replace(/<[^>]+>/g, '').includes('\\f{'));
}));

test('F9: reading-plan section chips render inline TeX', () => withDom((dom) => {
  const host = dom.makeEl('div');
  renderReadingPlanStrip(host, {
    empty: false,
    basis: 'explicit',
    sections: [{ section_tag: 's1', title: 'Entanglement entropy in $\\mathrm{AdS}_3$', need: 'statement', read_minutes: 2 }],
  });
  const label = host.querySelector('.inv-skip-section-label');
  assert.ok(label, 'chip label rendered');
  assert.ok(label.innerHTML.includes('class="katex'), `expected KaTeX markup, got: ${label.innerHTML || label.textContent}`);
}));

test('F9: whole-map section pills render inline TeX', () => withDom((dom) => {
  const group = 'Section: Entanglement entropy in $\\mathrm{AdS}_3$';
  const mv = {
    nodes: [
      { id: 'eq1', kind: 'equation', label: 'Eq. (1)', group },
      { id: 'eq2', kind: 'equation', label: 'Eq. (2)', group },
    ],
    edges: [{ src: 'eq1', dst: 'eq2', kind: 'uses', role: 'statement', basis: 'code' }],
  };
  const host = dom.makeEl('div');
  const ctrl = createInvestigateWholeMap(host, mv, { initialMode: VIEW_MODES.WHOLE });
  const pill = ctrl.element.querySelector('.inv-wm-section-pill');
  assert.ok(pill, 'section pill rendered');
  assert.ok(pill.innerHTML.includes('class="katex'), `expected KaTeX markup, got: ${pill.innerHTML || pill.textContent}`);
  ctrl.destroy?.();
}));
