// Regression tests for #29: "Why?" panel displays compared claim expressions,
// non-portable handle fallbacks, producing call_ids, identical-sides warning,
// residual_latex/guard_points evidence keys, and claim info in check records.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  createSolveWhyPopover,
  formatEvidenceSummary,
} from '../assets/solve_why.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(here, '..');
const assetsDir = path.join(crateRoot, 'assets');

function makeFakeDom() {
  let innerHtmlWrites = 0;
  const makeEl = (tag = 'div', ns = null) => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const el = {
      tagName: tag.toUpperCase(),
      namespaceURI: ns,
      children: [],
      hidden: false,
      disabled: false,
      type: '',
      name: '',
      value: '',
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...xs) => xs.forEach((x) => classes.add(x)),
        contains: (x) => classes.has(x),
      },
      setAttribute(k, v) {
        attrs.set(String(k), String(v));
        if (k === 'class') this.className = v;
      },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      append(...nodes) { this.children.push(...nodes.filter((n) => n != null)); },
      appendChild(n) { if (n != null) this.children.push(n); return n; },
      replaceChildren(...nodes) { this.children = []; text = ''; this.append(...nodes); },
      get firstChild() { return this.children[0] || null; },
      removeChild(n) { const i = this.children.indexOf(n); if (i >= 0) this.children.splice(i, 1); },
      addEventListener(ev, fn) {
        if (!listeners.has(ev)) listeners.set(ev, []);
        listeners.get(ev).push(fn);
      },
      dispatch(ev) {
        for (const fn of listeners.get(ev) || []) fn({ target: el, preventDefault() {} });
      },
      set innerHTML(_v) { innerHtmlWrites += 1; },
      get innerHTML() { return ''; },
      set textContent(v) { this.children = []; text = String(v ?? ''); },
      get textContent() { return text + this.children.map((c) => c.textContent ?? '').join(''); },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const attr = sel.match(/^([a-zA-Z0-9_-]+)?\[([^=\]]+)(?:="([^"]*)")?\]$/);
          if (attr) {
            if (attr[1] && n.tagName !== attr[1].toUpperCase()) return false;
            const val = n.getAttribute(attr[2]);
            return attr[3] === undefined ? val !== null : val === attr[3];
          }
          return n.tagName === sel.toUpperCase();
        };
        const visit = (n) => {
          for (const c of n.children || []) {
            if (match(c)) out.push(c);
            visit(c);
          }
        };
        visit(this);
        return out;
      },
    };
    return el;
  };
  const prevDoc = globalThis.document;
  globalThis.document = {
    createElement: (tag) => makeEl(tag, null),
    createElementNS: (ns, tag) => makeEl(tag, ns),
    createTextNode: (t) => ({ nodeType: 3, textContent: String(t ?? ''), data: String(t ?? '') }),
  };
  return {
    makeEl,
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() { globalThis.document = prevDoc; },
  };
}

test('mode_driver_solve.rs registers solve_why_helpers.js via assets.rs and files have zero innerHTML', () => {
  const assetsRs = fs.readFileSync(path.join(crateRoot, 'src', 'assets.rs'), 'utf8');
  const solveDriverRs = fs.readFileSync(path.join(crateRoot, 'src', 'mode_driver_solve.rs'), 'utf8');
  assert.ok(assetsRs.includes('lookup_mode_asset'));
  assert.ok(solveDriverRs.includes('"/assets/solve_why_helpers.js"'));
  for (const fname of ['solve_why.js', 'solve_why_helpers.js']) {
    const raw = fs.readFileSync(path.join(assetsDir, fname), 'utf8');
    const codeOnly = raw.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
    assert.ok(!/\b(innerHTML|outerHTML|insertAdjacentHTML)\b/.test(codeOnly), `${fname} must not touch innerHTML`);
  }
});

test('#29: Why panel renders compared expressions via KaTeX, handles portable=false fallback, flags identical sides, and includes residual_latex/guard_points + claim record', () => {
  const dom = makeFakeDom();
  try {
    const katexCalls = [];
    const stubKatex = {
      render(tex, el) {
        katexCalls.push(tex);
        const span = globalThis.document.createElement('span');
        span.className = 'katex';
        span.textContent = `[K:${tex}]`;
        el.replaceChildren(span);
      },
    };
    const prevWin = globalThis.window;
    globalThis.window = { katex: stubKatex };
    try {
      const view = {
        setup: { math_sha256: 'm-1' },
        handles: [
          {
            handle: 'lhs@1', name: 'lhs', version: 1, portable: true,
            latex: '\\sum_{n=1}^{\\infty} \\frac{1}{n^2}',
            srepr_sha256: 'sha-lhs',
            produced_by: { call_id: 'call-10', result_seq: 1 },
          },
          {
            handle: 'rhs@1', name: 'rhs', version: 1, portable: true,
            latex: '\\frac{\\pi^2}{6}',
            srepr_sha256: 'sha-rhs',
            produced_by: { call_id: 'call-11', result_seq: 2 },
          },
          {
            handle: 'np_a@1', name: 'np_a', version: 1, portable: false,
            latex: 'A', srepr_sha256: 'sha-same',
            produced_by: { call_id: 'call-12', result_seq: 3 },
          },
          {
            handle: 'np_b@1', name: 'np_b', version: 1, portable: false,
            latex: 'A', srepr_sha256: 'sha-same',
            produced_by: { call_id: 'call-13', result_seq: 4 },
          },
          {
            handle: 'int_lhs@1', name: 'int_lhs', version: 1, portable: true,
            latex: '8', str_preview: '8', srepr_sha256: 'sha-8',
            unevaluated_srepr_sha256: 'sha-uneval-integral',
            produced_by: { call_id: 'call-14', result_seq: 5 },
          },
          {
            handle: 'val_rhs@1', name: 'val_rhs', version: 1, portable: true,
            latex: '8', str_preview: '8', srepr_sha256: 'sha-8',
            produced_by: { call_id: 'call-14', result_seq: 6 },
          },
        ],
        receipts: [],
        checks: [
          {
            check_id: 'chk-1',
            claim_sha256: 'csha',
            claim_index: 0,
            entry_id: 'e-1',
            math_sha256: 'm-1',
            name: 'identity_symbolic',
            outcome: 'pass',
            asked_by: 'host',
            receipt: { call_id: 'call-chk-1', result_seq: 5 },
            evidence: {
              residual_latex: '0',
              guard_points: 5,
            },
          },
          {
            check_id: 'chk-2',
            claim_sha256: 'csha',
            claim_index: 1,
            entry_id: 'e-1',
            math_sha256: 'm-1',
            name: 'identity_symbolic',
            outcome: 'pass',
            asked_by: 'host',
            receipt: { call_id: 'call-chk-2', result_seq: 6 },
            evidence: {},
          },
          {
            check_id: 'chk-3',
            claim_sha256: 'csha',
            claim_index: 2,
            entry_id: 'e-1',
            math_sha256: 'm-1',
            name: 'identity_symbolic',
            outcome: 'pass',
            asked_by: 'host',
            receipt: { call_id: 'call-chk-3', result_seq: 7 },
            evidence: {},
          },
          {
            check_id: 'chk-stale-sha',
            claim_sha256: 'old-claim-sha',
            claim_index: 0,
            entry_id: 'e-1',
            math_sha256: 'old-m',
            name: 'identity_symbolic',
            outcome: 'pass',
            asked_by: 'host',
            evidence: {},
          },
        ],
      };
      const step = {
        entry_id: 'e-1',
        entry_type: 'claim',
        claim_sha256: 'csha',
        summary: 'Test step',
        claims: [
          { lhs: 'lhs@1', relation: 'eq', rhs: 'rhs@1' },
          { lhs: 'np_a@1', relation: 'eq', rhs: 'np_b@1' },
          { lhs: 'int_lhs@1', relation: 'eq', rhs: 'val_rhs@1' },
        ],
        badge: { own: 'verified', effective: 'verified', label: 'Verified' },
      };

      const evRows = formatEvidenceSummary(view.checks[0].evidence);
      assert.deepEqual(evRows, [
        { key: 'residual_latex', value: '0' },
        { key: 'guard_points', value: '5' },
      ]);

      const host = dom.makeEl('div');
      const pop = createSolveWhyPopover(host, { step, view, sessionId: 's-1' });

      const c1 = host.querySelector('[data-check-id="chk-1"]');
      const claim1 = c1.querySelector('[data-testid="solve-why-check-claim"]');
      assert.ok(claim1, 'portable claim comparison row must render');
      assert.ok(claim1.querySelector('.katex'), 'KaTeX must render compared expressions via window.katex');
      assert.ok(claim1.textContent.includes('Compared:'));
      assert.ok(claim1.textContent.includes('lhs@1'));
      assert.ok(claim1.textContent.includes('call-10'));
      assert.ok(claim1.textContent.includes('rhs@1'));
      assert.ok(claim1.textContent.includes('call-11'));
      assert.equal(c1.querySelector('[data-testid="solve-why-trivial-warning"]'), null);
      assert.ok(c1.textContent.includes('residual_latex'));
      assert.ok(c1.textContent.includes('guard_points'));

      // Expand check record on chk-1 and assert claim + producing call_ids are present.
      c1.querySelector('[data-action="toggle-code"]').dispatch('click');
      const recText = host.querySelector('[data-check-id="chk-1"]').querySelector('[data-testid="solve-why-code"]').textContent;
      const rec = JSON.parse(recText);
      assert.equal(rec.claim.lhs, 'lhs@1');
      assert.equal(rec.claim.rhs, 'rhs@1');
      assert.equal(rec.claim.lhs_produced_by, 'call-10');
      assert.equal(rec.claim.rhs_produced_by, 'call-11');

      // Second check has portable:false handles with identical normalized srepr/latex -> shows handles + trivial warning!
      const c2 = host.querySelector('[data-check-id="chk-2"]');
      const claim2 = c2.querySelector('[data-testid="solve-why-check-claim"]');
      assert.ok(claim2);
      assert.ok(claim2.textContent.includes('np_a@1'));
      assert.ok(claim2.textContent.includes('call-12'));
      assert.ok(claim2.textContent.includes('np_b@1'));
      assert.ok(claim2.textContent.includes('call-13'));
      const trivWarn = c2.querySelector('[data-testid="solve-why-trivial-warning"]');
      assert.ok(trivWarn, 'identical sides must raise trivial warning');
      assert.match(trivWarn.textContent, /Trivial \(identical sides\)/);

      // Third check has matching evaluated srepr/latex ('8') but distinct unevaluated_srepr_sha256 -> NOT trivial!
      const c3 = host.querySelector('[data-check-id="chk-3"]');
      assert.ok(c3.querySelector('[data-testid="solve-why-check-claim"]'));
      assert.equal(c3.querySelector('[data-testid="solve-why-trivial-warning"]'), null,
        'distinct unevaluated_srepr_sha256 must not trigger false trivial warning');

      // Stale check with mismatched claim_sha256 must not display current step claim[0].
      const cStale = host.querySelector('[data-check-id="chk-stale-sha"]');
      assert.equal(cStale.querySelector('[data-testid="solve-why-check-claim"]'), null);

      assert.ok(katexCalls.length >= 1);
      pop.destroy();
      assert.equal(dom.innerHtmlWrites, 0);
    } finally {
      globalThis.window = prevWin;
    }
  } finally {
    dom.restore();
  }
});

test('N14: Why panel formats shared and distinct handle provenance in plain wording while preserving full call_id in check record', () => {
  const dom = makeFakeDom();
  try {
    const view = {
      setup: { math_sha256: 'm-basel' },
      handles: [
        {
          handle: 'basel_sum@1', name: 'basel_sum', version: 1, portable: true,
          latex: '\\sum_{n=1}^{\\infty} \\frac{1}{n^2}',
          srepr_sha256: 'sha-basel-sum',
          produced_by: { call_id: 'fef0d08656be9230', result_seq: 1 },
        },
        {
          handle: 'parseval_integral@1', name: 'parseval_integral', version: 1, portable: true,
          latex: '\\frac{\\pi^2}{6}',
          srepr_sha256: 'sha-parseval-integral',
          produced_by: { call_id: 'fef0d08656be9230', result_seq: 1 },
        },
        {
          handle: 'indep_rhs@1', name: 'indep_rhs', version: 1, portable: true,
          latex: '\\frac{\\pi^2}{6}',
          srepr_sha256: 'sha-indep-rhs',
          produced_by: { call_id: 'abcd123499887766', result_seq: 2 },
        },
      ],
      receipts: [],
      checks: [
        {
          check_id: 'chk-shared',
          claim_sha256: 'csha-basel',
          claim_index: 0,
          entry_id: 'e-basel',
          math_sha256: 'm-basel',
          name: 'identity_symbolic',
          outcome: 'pass',
          asked_by: 'host',
          receipt: { call_id: 'call-chk-shared', result_seq: 3 },
          evidence: {},
        },
        {
          check_id: 'chk-distinct',
          claim_sha256: 'csha-basel',
          claim_index: 1,
          entry_id: 'e-basel',
          math_sha256: 'm-basel',
          name: 'identity_symbolic',
          outcome: 'pass',
          asked_by: 'host',
          receipt: { call_id: 'call-chk-distinct', result_seq: 4 },
          evidence: {},
        },
      ],
    };
    const step = {
      entry_id: 'e-basel',
      entry_type: 'derivation',
      claim_sha256: 'csha-basel',
      summary: 'Basel identity via Parseval',
      claims: [
        { lhs: 'basel_sum@1', relation: 'eq', rhs: 'parseval_integral@1' },
        { lhs: 'basel_sum@1', relation: 'eq', rhs: 'indep_rhs@1' },
      ],
      badge: { own: 'verified', effective: 'verified', label: 'Verified' },
    };

    const host = dom.makeEl('div');
    const pop = createSolveWhyPopover(host, { step, view, sessionId: 's-basel' });

    const cShared = host.querySelector('[data-check-id="chk-shared"]');
    const handlesShared = cShared.querySelector('.solve-why-claim-handles')?.textContent || '';
    assert.ok(handlesShared.includes('both from calculation fef0d086'), `got: ${handlesShared}`);
    assert.doesNotMatch(handlesShared, /\[fef0/, `unexpected raw bracketed id: ${handlesShared}`);
    assert.equal(cShared.querySelector('[data-testid="solve-why-trivial-warning"]'), null);

    // Full call_id remains intact in the expanded check record JSON.
    cShared.querySelector('[data-action="toggle-code"]').dispatch('click');
    const rec = JSON.parse(
      host.querySelector('[data-check-id="chk-shared"]').querySelector('[data-testid="solve-why-code"]').textContent,
    );
    assert.equal(rec.claim.lhs_produced_by, 'fef0d08656be9230');
    assert.equal(rec.claim.rhs_produced_by, 'fef0d08656be9230');

    const cDistinct = host.querySelector('[data-check-id="chk-distinct"]');
    const handlesDistinct = cDistinct.querySelector('.solve-why-claim-handles')?.textContent || '';
    assert.ok(handlesDistinct.includes('basel_sum@1 from calculation fef0d086'), `got: ${handlesDistinct}`);
    assert.ok(handlesDistinct.includes('indep_rhs@1 from calculation abcd1234'), `got: ${handlesDistinct}`);

    pop.destroy();
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});
