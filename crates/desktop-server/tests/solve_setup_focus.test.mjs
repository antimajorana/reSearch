// Focus, caret, scrollTop preservation and approval grant mid-flight update tests
// split out of `solve_setup_ui.test.mjs` to stay within the 600-line ceiling.
import assert from 'node:assert/strict';
import test from 'node:test';

import {
  GRANT_KIND_SESSION_CAPABILITY,
  GRANT_KIND_WORKER_SESSION,
  createApprovalCard,
} from '../assets/approval_card.js';
import { createSolveSetupView } from '../assets/solve_setup.js';

function makeFakeDom() {
  let doc = null;
  const makeNode = (tag = 'div', ns = null) => {
    let text = '';
    let html = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();

    const node = {
      tagName: String(tag).toUpperCase(),
      namespaceURI: ns,
      ownerDocument: doc,
      children: [],
      style: {},
      type: '',
      value: '',
      placeholder: '',
      checked: false,
      selected: false,
      disabled: false,
      rows: 0,
      selectionStart: 0,
      selectionEnd: 0,
      selectionDirection: 'none',
      scrollTop: 0,
      lastFocusOpts: null,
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
      set textContent(v) { this.children = []; text = String(v ?? ''); html = ''; },
      get innerHTML() { return html; },
      set innerHTML(v) { this.children = []; html = String(v ?? ''); },
      setAttribute(k, v) { attrs.set(String(k), String(v)); },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      getAttributes() { return attrs; },
      contains(target) {
        if (!target) return false;
        if (target === this) return true;
        return this.children.some((c) => typeof c?.contains === 'function' && c.contains(target));
      },
      focus(opts) { this.lastFocusOpts = opts ?? null; if (doc) doc.activeElement = this; },
      setSelectionRange(start, end, dir = 'none') {
        this.selectionStart = start;
        this.selectionEnd = end;
        this.selectionDirection = dir;
      },
      append(...nodes) { this.children.push(...nodes); },
      appendChild(n) { this.children.push(n); return n; },
      replaceChildren(...nodes) {
        if (doc?.activeElement && doc.activeElement !== this && this.contains(doc.activeElement)) {
          doc.activeElement = null;
        }
        this.children = [...nodes];
        text = '';
        html = '';
      },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      dispatch(type, event = {}) {
        const ev = { target: this, preventDefault() {}, stopPropagation() {}, ...event };
        for (const fn of listeners.get(type) || []) fn(ev);
        return ev;
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const attr = sel.match(/^\[([^=\]]+)(?:="([^"]*)")?\]$/);
          if (attr) {
            const val = n.getAttribute(attr[1]);
            return attr[2] === undefined ? val !== null : val === attr[2];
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
    return node;
  };

  const prevDoc = globalThis.document;
  doc = {
    activeElement: null,
    createElement: (tag) => makeNode(tag, null),
    createElementNS: (ns, tag) => makeNode(tag, ns),
  };
  globalThis.document = doc;
  return { doc, makeEl: (tag = 'div') => makeNode(tag, null), restore() { globalThis.document = prevDoc; } };
}

test('approval_card.js allowListed remains safe when update() replaces grants mid-flight', async () => {
  const dom = makeFakeDom();
  try {
    const host = dom.makeEl('div');
    const seen = [];
    let card;
    card = createApprovalCard(host, {
      grants: [
        { id: 'g1', kind: GRANT_KIND_WORKER_SESSION, label: 'First' },
        { id: 'g2', kind: GRANT_KIND_SESSION_CAPABILITY, effect: 'network-read', label: 'Second' },
      ],
      onAllowGrant: async (grant) => {
        seen.push(grant.id);
        if (grant.id === 'g1') {
          card.update([
            { id: 'g2', kind: GRANT_KIND_SESSION_CAPABILITY, effect: 'network-read', label: 'Second' },
            { id: 'g1', kind: GRANT_KIND_WORKER_SESSION, label: 'First' },
          ]);
        }
        return { approved: true };
      },
    });
    const results = await card.allowListed();
    assert.deepEqual(seen, ['g1', 'g2']);
    assert.equal(results.length, 2);
    assert.ok(card.getGrants().every((g) => g.granted === true));
  } finally {
    dom.restore();
  }
});

test('solve_setup.js preserves focus, caret, and scrollTop across prefill, error, models-updated, IME, and Edit setup polling', async () => {
  const dom = makeFakeDom();
  try {
    const host = dom.makeEl('div');
    let prefillCalls = 0;
    let shouldFail = false;
    const view = createSolveSetupView(host, {
      debounceMs: 5,
      onPrefill: async () => {
        prefillCalls += 1;
        if (shouldFail) throw new Error('offline prefill failure');
        return {
          prefill: { task_kind: 'calculate', symbols: [{ name: 'phi', assumptions: ['real'] }], dimensions: { phi: { mass: 1 } } },
          model_connected: false,
        };
      },
    });

    let stmt = host.querySelector('[data-testid="solve-statement-input"]');
    stmt.focus();
    stmt.value = 'Compute $V(\\phi)$';
    stmt.setSelectionRange(8, 12, 'backward');
    stmt.scrollTop = 42;
    stmt.dispatch('input', { isComposing: true });
    await new Promise((r) => setTimeout(r, 20));
    assert.equal(prefillCalls, 0, 'isComposing input must not trigger prefill');

    stmt.dispatch('compositionend');
    await new Promise((r) => setTimeout(r, 20));
    assert.equal(prefillCalls, 1, 'compositionend must schedule prefill');
    let nextStmt = host.querySelector('[data-testid="solve-statement-input"]');
    assert.equal(dom.doc.activeElement, nextStmt);
    assert.deepEqual(nextStmt.lastFocusOpts, { preventScroll: true });
    assert.equal(nextStmt.selectionStart, 8);
    assert.equal(nextStmt.selectionEnd, 12);
    assert.equal(nextStmt.selectionDirection, 'backward');
    assert.equal(nextStmt.scrollTop, 42);

    const dimSym = host.querySelector('[aria-label="Dimension 1 symbol"]');
    assert.ok(dimSym && host.querySelector('[aria-label="Dimension 1 base"]') && host.querySelector('[aria-label="Dimension 1 power"]'));
    dimSym.focus();
    dimSym.setSelectionRange(1, 3, 'forward');
    shouldFail = true;
    await view.triggerPrefill();
    assert.ok(host.querySelector('[data-testid="solve-error-banner"]'));
    assert.equal(dom.doc.activeElement, host.querySelector('[aria-label="Dimension 1 symbol"]'));
    assert.equal(dom.doc.activeElement.selectionStart, 1);
    assert.equal(dom.doc.activeElement.selectionEnd, 3);

    stmt = host.querySelector('[data-testid="solve-statement-input"]');
    stmt.focus();
    stmt.setSelectionRange(3, 7, 'forward');
    stmt.scrollTop = 19;
    view.applyView({ connected_models: [{ provider: 'openai', model: 'gpt-5', label: 'OpenAI / gpt-5' }], model_connected: true });
    nextStmt = host.querySelector('[data-testid="solve-statement-input"]');
    assert.equal(dom.doc.activeElement, nextStmt);
    assert.equal(nextStmt.selectionStart, 3);
    assert.equal(nextStmt.selectionEnd, 7);
    assert.equal(nextStmt.scrollTop, 19);

    await view.submitSetup();
    host.querySelector('[data-action="edit-setup"]').dispatch('click');
    const revisingStmt = host.querySelector('[data-testid="solve-statement-input"]');
    revisingStmt.focus();
    revisingStmt.setSelectionRange(2, 5, 'forward');
    view.applyView({ steps: [{ entry_id: 'e-9', summary: 'polled step' }], run_state: { state: 'running', running: true } });
    assert.equal(host.querySelector('[data-testid="solve-statement-input"]'), revisingStmt, 'Edit setup polling must not rebuild DOM');
    assert.equal(dom.doc.activeElement, revisingStmt);
    assert.equal(view.getState().steps.length, 1);
  } finally {
    dom.restore();
  }
});
