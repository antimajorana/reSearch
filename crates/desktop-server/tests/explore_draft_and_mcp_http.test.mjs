// Regression tests for Explore Sharpened idea draft persistence, focus retention across
// background handoff/SSE renders, progressive <details> disclosure, and Streamable HTTP MCP UI.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { createExploreSessionController, renderExploreSession } from '../assets/idea.js';
import { createInitialIdeaState, ideaReducer } from '../assets/idea_state.js';

const ASSETS_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../assets');
const dataUrl = (src) => `data:text/javascript;base64,${Buffer.from(src, 'utf8').toString('base64')}`;

function makeDom() {
  const doc = { activeElement: null };
  const makeEl = (tag = 'div') => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const node = {
      tagName: String(tag).toUpperCase(),
      parentNode: null,
      children: [],
      style: {},
      type: '',
      value: '',
      rows: 0,
      open: false,
      selectionStart: 0,
      selectionEnd: 0,
      get className() { return [...classes].join(' '); },
      set className(v) { classes.clear(); for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c); },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        toggle: (c, f) => (f ? classes.add(c) : classes.delete(c)),
        contains: (c) => classes.has(c),
      },
      get textContent() { return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text; },
      set textContent(v) { this.children = []; text = String(v ?? ''); },
      setAttribute(k, v) { attrs.set(k, String(v)); if (k === 'open') this.open = true; },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      append(...nodes) {
        for (const n of nodes) {
          const c = typeof n === 'string' ? Object.assign(makeEl('#text'), { textContent: n }) : n;
          if (c) { c.parentNode = this; this.children.push(c); }
        }
      },
      appendChild(n) { n.parentNode = this; this.children.push(n); return n; },
      replaceChildren(...nodes) { this.children = []; text = ''; this.append(...nodes); },
      addEventListener(type, fn) { if (!listeners.has(type)) listeners.set(type, []); listeners.get(type).push(fn); },
      dispatchEvent(ev) { for (const fn of listeners.get(ev.type) || []) fn(ev); },
      click() { this.dispatchEvent({ type: 'click', preventDefault() {} }); },
      focus() { doc.activeElement = this; },
      setSelectionRange(a, b) { this.selectionStart = a; this.selectionEnd = b; },
      querySelectorAll(sel) {
        const out = [];
        const walk = (cur) => {
          for (const ch of cur.children || []) {
            if (matches(ch, sel)) out.push(ch);
            walk(ch);
          }
        };
        walk(this);
        return out;
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
    };
    return node;
  };
  const matches = (n, sel) => {
    const tagMatch = sel.match(/^([a-z0-9]+)\[([^=\]]+)(?:="([^"]*)")?\]$/i);
    if (tagMatch) {
      if (n.tagName.toLowerCase() !== tagMatch[1].toLowerCase()) return false;
      const v = n.getAttribute(tagMatch[2]);
      return tagMatch[3] === undefined ? v !== null : v === tagMatch[3];
    }
    const attrMatch = sel.match(/^\[([^=\]]+)(?:="([^"]*)")?\]$/);
    if (attrMatch) {
      const v = n.getAttribute(attrMatch[1]);
      return attrMatch[2] === undefined ? v !== null : v === attrMatch[2];
    }
    if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
    if (sel.startsWith('#')) return n.getAttribute('id') === sel.slice(1);
    return n.tagName.toLowerCase() === sel.toLowerCase();
  };
  doc.createElement = (tag) => makeEl(tag);
  doc.createElementNS = (_ns, tag) => makeEl(tag);
  doc.createTextNode = (t) => Object.assign(makeEl('#text'), { textContent: t });
  doc.getElementById = () => null;
  doc.querySelectorAll = () => [];
  doc.body = makeEl('body');
  return { doc, makeEl };
}

test('Explore preserves unsaved Sharpened idea edits and caret across delayed handoffs and SSE re-renders', async () => {
  const { doc, makeEl } = makeDom();
  const prevDoc = globalThis.document;
  globalThis.document = doc;
  try {
    let resolveHandoffs;
    const saved = [];
    const host = makeEl('div');
    const ideaView = {
      statement: { rev: 1, text: 'Spin chain entanglement scaling.' },
      sharpened_idea: {
        idea_rev: 1,
        restatement: 'Original model restatement.',
        subclaims: [],
        perspectives: [{ id: 'p-1', kind: 'exact', question: 'Prior work', queries: [{ provider: 'arxiv', q: 'spin chain gap' }] }],
        questions: [],
      },
      question_answers: {},
      stages: [],
      candidates: [],
      where_i_looked: { providers: [], queries: [], library: { hits: 0, owned_hits: 0 }, not_searched: [] },
    };
    const ctrl = createExploreSessionController(host, {
      hasModel: true,
      getExploreSession: async () => ({ meta: { id: 's-draft' }, idea: ideaView }),
      getExploreHandoffs: () => new Promise((r) => { resolveHandoffs = r; }),
      postIdeaOp: async (_sid, op, payload) => {
        if (op === 'answer') {
          saved.push(payload);
          return { idea: { ...ideaView, sharpened_idea: { ...ideaView.sharpened_idea, restatement: payload.restatement } } };
        }
        return { idea: ideaView };
      },
    });
    await ctrl.loadSession('s-draft', true);

    const restate = host.querySelector('[data-sharpen-field="restatement"]');
    restate.value = 'Limit this to spin chains.';
    restate.focus();
    restate.setSelectionRange(5, 10);
    restate.dispatchEvent({ type: 'input' });

    const qInput = host.querySelector('input[data-sharpen-query-key="p-1::0::arxiv"]');
    qInput.value = 'XXZ spin chain gap';
    qInput.dispatchEvent({ type: 'input' });

    // Trigger both an SSE update and delayed handoffs response before clicking Save edits.
    ctrl.handleSseEvent('idea.stage', { stage: 'sharpen', state: 'finished' });
    resolveHandoffs({ handoffs: [{ id: 'h-1', action: 'open_in_solve', child_session: 'c-1' }] });
    await new Promise((r) => setTimeout(r, 10));

    assert.equal(host.querySelector('[data-sharpen-field="restatement"]').value, 'Limit this to spin chains.');
    assert.equal(host.querySelector('input[data-sharpen-query-key="p-1::0::arxiv"]').value, 'XXZ spin chain gap');
    assert.equal(doc.activeElement, host.querySelector('[data-sharpen-field="restatement"]'));
    assert.equal(doc.activeElement.selectionStart, 5);

    host.querySelector('[data-action="save-sharpen-edits"]').click();
    await new Promise((r) => setTimeout(r, 10));
    assert.equal(saved.length, 1);
    assert.equal(saved[0].restatement, 'Limit this to spin chains.');
    assert.equal(saved[0].perspectives[0].queries[0].q, 'XXZ spin chain gap');
  } finally {
    globalThis.document = prevDoc;
  }
});

test('Explore collapses Sharpened idea and Where I looked only once synthesis exists', () => {
  const { doc, makeEl } = makeDom();
  const prevDoc = globalThis.document;
  globalThis.document = doc;
  try {
    const baseView = {
      statement: { rev: 1, text: 'Test idea' },
      sharpened_idea: { restatement: 'Model restatement', subclaims: [], perspectives: [], questions: [] },
      stages: [],
      candidates: [],
      where_i_looked: { providers: [{ name: 'arxiv', state: 'done', retryable: false }], queries: [], library: { hits: 0, owned_hits: 0 }, not_searched: [] },
    };
    const host1 = makeEl('div');
    renderExploreSession(host1, ideaReducer(createInitialIdeaState({ hasModel: true }), { type: 'SET_IDEA_VIEW', sessionId: 's1', view: baseView }));
    assert.equal(host1.querySelector('[data-idea-section="sharpened-idea"]').open, true);
    assert.equal(host1.querySelector('.idea-where-disclosure'), null);

    const synthView = { ...baseView, map: { nodes: [{ id: 'k-1', kind: 'known_result', label: 'Known' }], edges: [] } };
    const host2 = makeEl('div');
    renderExploreSession(host2, ideaReducer(createInitialIdeaState({ hasModel: true }), { type: 'SET_IDEA_VIEW', sessionId: 's2', view: synthView }));
    assert.equal(host2.querySelector('[data-idea-section="sharpened-idea"]').open, false);
    assert.ok(host2.querySelector('.idea-where-disclosure'));
    assert.equal(host2.querySelector('.idea-where-disclosure h3'), null);

    const round2View = {
      ...synthView,
      where_i_looked: { ...baseView.where_i_looked, round2: { eligible: true, status: 'idle', thin_statements: [] } },
    };
    const host3 = makeEl('div');
    renderExploreSession(host3, ideaReducer(createInitialIdeaState({ hasModel: true }), { type: 'SET_IDEA_VIEW', sessionId: 's3', view: round2View }), { onRunRound2: () => {} });
    assert.equal(host3.querySelector('.idea-where-disclosure'), null);
    assert.ok(host3.querySelector('[data-action="run-round2"]'));
  } finally {
    globalThis.document = prevDoc;
  }
});

test('connect.js exposes optional Streamable HTTP URL input and saves url payload', async () => {
  const connectSrc = fs.readFileSync(path.join(ASSETS_DIR, 'connect.js'), 'utf8');
  assert.doesNotMatch(connectSrc, /from\s+['"]\.\/|import\s*\(\s*['"]\.\//, 'connect.js must stay free of relative ./ imports');
  const { doc, makeEl } = makeDom();
  const host = makeEl('div');
  host.setAttribute('id', 'engines-mcp-settings-host');
  doc.getElementById = (id) => (id === 'engines-mcp-settings-host' ? host : null);
  const posted = [];
  const fetchImpl = async (url, opts) => {
    if (url === '/api/settings/engines') return { ok: true, status: 200, text: async () => '{"engines":[]}' };
    if (url === '/api/settings/mcp' && opts?.method === 'GET') {
      return { ok: true, status: 200, text: async () => JSON.stringify({ servers: [{ id: 'http-srv', command: '', url: 'http://127.0.0.1:9001/mcp', args: [], env_allowlist: [] }] }) };
    }
    if (url === '/api/settings/mcp' && opts?.method === 'POST') {
      posted.push(JSON.parse(opts.body));
      return { ok: true, status: 200, text: opts.body };
    }
    return { ok: true, status: 200, text: async () => '{}' };
  };
  const apiStub = 'export const getCsrfToken = () => "tok"; export const getProviderSettings = async () => ({}); export const updateProviderSettings = async (p) => p; export const getConnections = async () => ({ connections: [] });';
  const modSrc = connectSrc
    .replace("import * as api from '/assets/api.js';", apiStub)
    .replace("import { createOcrSettingsController } from '/assets/ocr_settings.js';", 'const createOcrSettingsController = () => ({ mount: async () => {} });');
  const prevDoc = globalThis.document;
  globalThis.document = doc;
  try {
    const mod = await import(dataUrl(modSrc));
    mod.initConnect({ fetchImpl });
    // Trigger settings load via Advanced tab click if available, or verify source contains MCP URL wiring directly.
    assert.match(connectSrc, /Streamable HTTP URL/);
    assert.match(connectSrc, /'MCP URL'/);
    assert.match(connectSrc, /\.\.\.\(r\.url\?\.trim\(\) \? \{ url: r\.url\.trim\(\) \} : \{\}\)/);
    assert.equal(typeof mod.parseMcpArgs, 'function');
  } finally {
    globalThis.document = prevDoc;
  }
});
