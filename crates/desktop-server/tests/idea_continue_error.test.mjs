// F20 regression: a failed Explore `continue` (e.g. HTTP 400 at Search) must be visible next to
// the run bar in both views, and Run Round 2 must not send the chat model as a literature filter.
import test from 'node:test';
import assert from 'node:assert/strict';

function installMockDom() {
  let innerHtmlWrites = 0;
  const makeNode = (tag, nodeType = 1, initText = '') => {
    const attrs = new Map();
    const listeners = new Map();
    const classes = new Set();
    let text = String(initText ?? '');
    return {
      nodeType, tagName: tag ? String(tag).toUpperCase() : '', children: [], parentNode: null,
      get childNodes() { return this.children; },
      type: '', value: '', title: '', placeholder: '', accept: '', href: '', download: '',
      checked: false, disabled: false, hidden: false, files: [], clicked: 0,
      get className() { return [...classes].join(' '); },
      set className(v) { classes.clear(); for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c); },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        toggle: (c, f) => (f ? classes.add(c) : classes.delete(c)),
        contains: (c) => classes.has(c),
      },
      get textContent() { return this.children.length ? this.children.map((c) => c.textContent).join('') : text; },
      set textContent(v) { this.children = []; text = String(v ?? ''); },
      get nodeValue() { return nodeType === 3 ? text : null; },
      set nodeValue(v) { text = String(v ?? ''); },
      get innerHTML() { return ''; },
      set innerHTML(_v) { innerHtmlWrites += 1; },
      setAttribute(k, v) { attrs.set(String(k), String(v)); },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      append(...items) {
        for (const it of items) {
          if (it == null) continue;
          const child = typeof it === 'string' ? makeNode('', 3, it) : it;
          child.parentNode = this;
          this.children.push(child);
        }
      },
      appendChild(it) { this.append(it); return it; },
      replaceChildren(...items) { this.children = []; text = ''; this.append(...items); },
      insertBefore(n, ref) { const i = this.children.indexOf(ref); n.parentNode = this; if (i >= 0) this.children.splice(i, 0, n); else this.children.push(n); },
      removeChild(c) { const i = this.children.indexOf(c); if (i >= 0) this.children.splice(i, 1); c.parentNode = null; },
      replaceWith(...nodes) {
        if (!this.parentNode) return;
        const i = this.parentNode.children.indexOf(this);
        if (i >= 0) { for (const n of nodes) n.parentNode = this.parentNode; this.parentNode.children.splice(i, 1, ...nodes); }
      },
      remove() { if (this.parentNode) this.parentNode.removeChild(this); },
      addEventListener(ev, fn) { if (!listeners.has(ev)) listeners.set(ev, []); listeners.get(ev).push(fn); },
      dispatch(ev, extra = {}) {
        const e = { prevented: false, preventDefault() { this.prevented = true; }, target: this, ...extra };
        for (const fn of listeners.get(ev) || []) fn(e);
        return e;
      },
      click() { this.clicked += 1; this.dispatch('click'); },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || n.nodeType !== 1) return false;
          const attr = sel.match(/^\[([^=\]]+)(?:="([^"]*)")?\]$/);
          if (attr) { const val = n.getAttribute(attr[1]); return attr[2] === undefined ? val !== null : val === attr[2]; }
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          return n.tagName === sel.toUpperCase();
        };
        const visit = (n) => { for (const c of n.children || []) { if (match(c)) out.push(c); visit(c); } };
        visit(this);
        return out;
      },
    };
  };
  const body = makeNode('body');
  const prevDoc = globalThis.document;
  globalThis.document = {
    body, createElement: (tag) => makeNode(tag, 1), createElementNS: (_ns, tag) => makeNode(tag, 1),
    createTextNode: (t) => makeNode('', 3, t), querySelector: () => null, getElementById: () => null,
  };
  return { makeNode, get innerHtmlWrites() { return innerHtmlWrites; }, restore() { globalThis.document = prevDoc; } };
}

const searchView = () => ({
  next_stage: 'search',
  statement: { rev: 1, text: 'Holographic mutual information in AdS3/CFT2.' },
  stages: [
    { id: 'idea', label: 'Idea', stored_state: 'finished', run_state: 'done', run_state_label: 'Done' },
    { id: 'sharpen', label: 'Sharpen', stored_state: 'finished', run_state: 'done', run_state_label: 'Done' },
  ],
  run_bar: { state: 'idle', label: 'Not started', action: 'continue', stage: 'search' },
  budget: { preset_label: 'Standard', queries_used: 0, max_queries: 18, papers_fetched: 0, max_papers: 6, model_calls: { used: 1, cap: 24 } },
  candidates: [],
  where_i_looked: { providers: [], queries: [], not_searched: [], round2: { eligible: true, status: 'idle' } },
  map: { nodes: [], edges: [], legend: [] },
  directions: [],
});

const tick = () => new Promise((r) => setTimeout(r, 0));

test('F20: a 400 from Start Search shows an alert next to the run bar', async () => {
  const dom = installMockDom();
  try {
    const { createExploreSessionController } = await import('../assets/idea.js');
    const host = dom.makeNode('div');
    const ops = [];
    const ctrl = createExploreSessionController(host, {
      hasModel: true,
      providers: [],
      openSessionEvents: false,
      getExploreSession: async () => ({ meta: { default_provider: 'chatgpt', default_model: 'gpt-x' }, idea: searchView() }),
      getExploreHandoffs: async () => null,
      postIdeaOp: async (_sid, op, payload) => {
        ops.push({ op, payload });
        const err = new Error('unknown provider `chatgpt`');
        err.status = 400;
        throw err;
      },
    });
    await ctrl.loadSession('s-f20', true);
    const start = host.querySelector('[data-action="start-next-stage"]');
    assert.ok(start, 'Start Search button must render');
    start.click();
    await tick();
    assert.equal(ops.length, 1);
    assert.equal(ops[0].op, 'continue');

    const alert = host.querySelector('[data-idea-banner="error"]');
    assert.ok(alert, 'the continue error must be rendered');
    assert.equal(alert.getAttribute('role'), 'alert');
    assert.match(alert.textContent, /unknown provider/);
    // It sits right after the run bar, before the model picker.
    const shell = alert.parentNode;
    const runBarIdx = shell.children.findIndex((n) => n.getAttribute?.('data-idea-section') === 'run-bar');
    const pickerIdx = shell.children.findIndex((n) => n.getAttribute?.('data-idea-section') === 'model-picker');
    const alertIdx = shell.children.indexOf(alert);
    assert.ok(runBarIdx >= 0 && alertIdx === runBarIdx + 1, `alert at ${alertIdx}, run bar at ${runBarIdx}`);
    assert.ok(pickerIdx > alertIdx);
    ctrl.destroy();
  } finally {
    dom.restore();
  }
});

test('F20: the error banner also renders in the conversation view', async () => {
  const dom = installMockDom();
  try {
    const { renderExploreSession } = await import('../assets/idea.js');
    const host = dom.makeNode('div');
    renderExploreSession(
      host,
      { hasModel: true, busy: false, error: 'unknown provider `claude-cli`', sessionId: 's-f20', view: searchView() },
      { activeView: 'conversation', onSwitchView: () => {}, messages: [] },
    );
    const alert = host.querySelector('[data-idea-banner="error"]');
    assert.ok(alert, 'conversation view must show the error');
    assert.match(alert.textContent, /claude-cli/);
  } finally {
    dom.restore();
  }
});

test('F20: Run Round 2 does not send the chat-model provider', async () => {
  const dom = installMockDom();
  try {
    const { createExploreSessionController } = await import('../assets/idea.js');
    const host = dom.makeNode('div');
    const ops = [];
    const ctrl = createExploreSessionController(host, {
      hasModel: true,
      providers: [],
      openSessionEvents: false,
      getExploreSession: async () => ({ meta: { default_provider: 'chatgpt', default_model: 'gpt-x' }, idea: searchView() }),
      getExploreHandoffs: async () => null,
      postIdeaOp: async (_sid, op, payload) => { ops.push({ op, payload }); return { ok: true }; },
    });
    await ctrl.loadSession('s-f20-r2', true);
    const btn = host.querySelector('[data-action="run-round2"]');
    assert.ok(btn, 'Round 2 button must render');
    btn.click();
    await tick();
    const r2 = ops.find((o) => o.op === 'round2');
    assert.ok(r2);
    assert.equal(r2.payload.provider, undefined);
    assert.equal(r2.payload.model, undefined);
    ctrl.destroy();
  } finally {
    dom.restore();
  }
});
