// Node tests for Solve blocked step card rendering, XSS safety, R22 wording honesty,
// node_state fallback, and file-length / zero-innerHTML invariants.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { createSolveWorkspace } from '../assets/solve_steps.js';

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
      tagName: String(tag).toUpperCase(),
      namespaceURI: ns,
      children: [],
      parentNode: null,
      style: {},
      type: '',
      name: '',
      value: '',
      placeholder: '',
      title: '',
      hidden: false,
      disabled: false,
      checked: false,
      tabIndex: 0,
      clientWidth: 640,
      clientHeight: 400,
      get firstChild() { return this.children[0] || null; },
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
      },
      get textContent() {
        return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text;
      },
      set textContent(v) { this.children = []; text = String(v ?? ''); },
      get innerHTML() { return ''; },
      set innerHTML(_) { innerHtmlWrites += 1; throw new Error('innerHTML write forbidden'); },
      set outerHTML(_) { innerHtmlWrites += 1; throw new Error('outerHTML write forbidden'); },
      insertAdjacentHTML() { innerHtmlWrites += 1; throw new Error('insertAdjacentHTML forbidden'); },
      setAttribute(k, v) {
        attrs.set(String(k), String(v));
        if (k === 'id') this.id = String(v);
        if (k === 'class') this.className = v;
      },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      removeAttribute(k) { attrs.delete(String(k)); },
      getAttributes: () => attrs,
      append(...nodes) {
        for (const n of nodes) {
          if (n && typeof n === 'object') n.parentNode = this;
          this.children.push(n);
          if (this.tagName === 'SELECT' && n?.tagName === 'OPTION' && !this.value) this.value = n.value;
        }
      },
      appendChild(n) { this.append(n); return n; },
      removeChild(n) {
        const i = this.children.indexOf(n);
        if (i >= 0) { this.children.splice(i, 1); n.parentNode = null; }
        return n;
      },
      remove() { if (this.parentNode) this.parentNode.removeChild(this); },
      replaceChildren(...nodes) {
        for (const c of this.children) if (c && typeof c === 'object') c.parentNode = null;
        this.children = [];
        text = '';
        this.append(...nodes);
      },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      removeEventListener(type, fn) {
        const list = listeners.get(type);
        if (!list) return;
        const idx = list.indexOf(fn);
        if (idx >= 0) list.splice(idx, 1);
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
          if (sel.startsWith('#')) return n.id === sel.slice(1);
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
  };
  return {
    makeEl,
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() { globalThis.document = prevDoc; },
  };
}

function walkTree(node, fn) {
  fn(node);
  for (const child of node.children || []) walkTree(child, fn);
}

test('blocked step card renders badge, XSS-safe reason via textContent, and obeys R22', () => {
  const dom = makeFakeDom();
  try {
    const xssReason = 'Missing boundary lemma for <script>alert(1)</script>';
    const view = {
      run_state: { state: 'paused', reason: 'blocked' },
      handles: [],
      receipts: [],
      checks: [],
      graph: { nodes: [], edges: [], legend: [] },
      steps: [
        {
          entry_id: 'e-1',
          entry_type: 'claim',
          summary: 'Normal derivation step',
          badge: { own: 'checked_numerically', effective: 'checked_numerically', label: 'Numerically checked', flags: [] },
          depends_on: [],
          derived_depends_on: [],
        },
        {
          entry_id: 'e-2',
          entry_type: 'blocked',
          summary: 'Cannot close contour integral',
          blocked_reason: xssReason,
          node_state: { state: 'blocked', reason: 'Fallback reason ignored when blocked_reason is set' },
          badge: { own: 'unchecked', effective: 'unchecked', label: 'Unchecked', flags: [] },
          depends_on: ['e-1'],
          derived_depends_on: [],
        },
      ],
    };

    const host = dom.makeEl('div');
    const ws = createSolveWorkspace(host, view, { katex: null });

    const normalCard = host.querySelector('[data-entry-id="e-1"]');
    assert.ok(normalCard, 'normal step card must render');
    assert.equal(normalCard.classList.contains('is-blocked'), false);
    assert.equal(normalCard.getAttribute('data-node-state'), null);
    assert.equal(normalCard.querySelector('[data-testid="solve-blocked-badge"]'), null);
    assert.equal(normalCard.querySelector('[data-testid="solve-blocked-reason"]'), null);

    const blockedCard = host.querySelector('[data-entry-id="e-2"]');
    assert.ok(blockedCard, 'blocked step card must render');
    assert.equal(blockedCard.classList.contains('is-blocked'), true);
    assert.equal(blockedCard.getAttribute('data-entry-type'), 'blocked');
    assert.equal(blockedCard.getAttribute('data-node-state'), 'blocked');

    const badgeEl = blockedCard.querySelector('[data-testid="solve-blocked-badge"]');
    assert.ok(badgeEl, 'solve-blocked-badge must render');
    assert.equal(badgeEl.textContent, 'Blocked');

    const reasonEl = blockedCard.querySelector('[data-testid="solve-blocked-reason"]');
    assert.ok(reasonEl, 'solve-blocked-reason must render');
    assert.equal(reasonEl.textContent, `Blocked: ${xssReason}`);

    // R22 honesty check: no forbidden status words in blocked badge or reason chrome.
    assert.ok(!/\b(verified|proved|novel)\b/i.test(badgeEl.textContent));
    assert.ok(!/\b(verified|proved|novel)\b/i.test(reasonEl.textContent));

    // XSS safety: zero innerHTML writes and no injected script tags or event handlers.
    assert.equal(dom.innerHtmlWrites, 0);
    walkTree(host, (n) => {
      assert.notEqual(n.tagName, 'SCRIPT');
      for (const [k, v] of n.getAttributes().entries()) {
        assert.ok(!k.toLowerCase().startsWith('on'));
        assert.ok(!v.toLowerCase().startsWith('javascript:'));
      }
    });

    ws.destroy();
  } finally {
    dom.restore();
  }
});

test('blocked step falls back to node_state.reason when top-level blocked_reason is omitted', () => {
  const dom = makeFakeDom();
  try {
    const view = {
      run_state: { state: 'paused', reason: 'blocked' },
      handles: [],
      receipts: [],
      checks: [],
      graph: { nodes: [], edges: [], legend: [] },
      steps: [
        {
          entry_id: 'e-3',
          entry_type: 'claim',
          summary: 'Step blocked via node_state only',
          node_state: { state: 'blocked', reason: 'Needs convergence bound on tail sum' },
          badge: { own: 'unchecked', effective: 'unchecked', label: 'Unchecked', flags: [] },
          depends_on: [],
          derived_depends_on: [],
        },
        {
          entry_id: 'e-4',
          entry_type: 'blocked',
          summary: 'Blocked step with empty reason',
          node_state: { state: 'blocked', reason: '   ' },
          badge: { own: 'unchecked', effective: 'unchecked', label: 'Unchecked', flags: [] },
          depends_on: [],
          derived_depends_on: [],
        },
      ],
    };

    const host = dom.makeEl('div');
    const ws = createSolveWorkspace(host, view, { katex: null });

    const fallbackCard = host.querySelector('[data-entry-id="e-3"]');
    assert.ok(fallbackCard);
    assert.equal(fallbackCard.classList.contains('is-blocked'), true);
    assert.equal(fallbackCard.getAttribute('data-node-state'), 'blocked');
    assert.equal(fallbackCard.querySelector('[data-testid="solve-blocked-badge"]')?.textContent, 'Blocked');
    assert.equal(
      fallbackCard.querySelector('[data-testid="solve-blocked-reason"]')?.textContent,
      'Blocked: Needs convergence bound on tail sum',
    );

    const emptyReasonCard = host.querySelector('[data-entry-id="e-4"]');
    assert.ok(emptyReasonCard);
    assert.equal(emptyReasonCard.classList.contains('is-blocked'), true);
    assert.equal(emptyReasonCard.querySelector('[data-testid="solve-blocked-badge"]')?.textContent, 'Blocked');
    assert.equal(emptyReasonCard.querySelector('[data-testid="solve-blocked-reason"]'), null);

    assert.equal(dom.innerHtmlWrites, 0);
    ws.destroy();
  } finally {
    dom.restore();
  }
});

test('solve_steps.js and solve.css stay <= 600 lines and solve_steps.js avoids raw HTML APIs', () => {
  const stepsPath = path.join(assetsDir, 'solve_steps.js');
  const cssPath = path.join(assetsDir, 'solve.css');
  const stepsSrc = fs.readFileSync(stepsPath, 'utf8');
  const cssSrc = fs.readFileSync(cssPath, 'utf8');

  const stepsLines = stepsSrc.split('\n').length;
  const cssLines = cssSrc.split('\n').length;
  assert.ok(stepsLines <= 600, `solve_steps.js has ${stepsLines} lines (> 600)`);
  assert.ok(cssLines <= 600, `solve.css has ${cssLines} lines (> 600)`);

  const codeOnly = stepsSrc.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  assert.ok(
    !/\b(innerHTML|outerHTML|insertAdjacentHTML)\b/.test(codeOnly),
    'solve_steps.js must have zero innerHTML/outerHTML/insertAdjacentHTML references',
  );

  assert.ok(cssSrc.includes('.solve-step-card.is-blocked'), 'solve.css must style .solve-step-card.is-blocked');
  assert.ok(cssSrc.includes('.solve-blocked-badge'), 'solve.css must style .solve-blocked-badge');
  assert.ok(cssSrc.includes('.solve-blocked-reason'), 'solve.css must style .solve-blocked-reason');
});
