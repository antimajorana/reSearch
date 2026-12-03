// Audit F9: Library list and detail titles with inline TeX render through KaTeX (as project_library.js
// does); titles without TeX stay textContent so the zero-innerHTML invariant holds for them.
import assert from 'node:assert/strict';
import path from 'node:path';
import test from 'node:test';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

import { LIBRARY_API_BASE, libraryPaperUrl, mountLibraryPane } from '../assets/library.js';

const crateRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const katex = createRequire(import.meta.url)(path.join(crateRoot, 'vendor', 'katex', 'katex.min.js'));

function makeEl(tag, counter) {
  let text = '';
  let html = '';
  const classes = new Set();
  const attrs = new Map();
  return {
    tagName: String(tag).toUpperCase(), children: [], dataset: {}, style: {}, hidden: false, value: '', type: '',
    get className() { return [...classes].join(' '); },
    set className(v) { classes.clear(); for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c); },
    classList: { add: (...c) => c.forEach((x) => classes.add(x)), remove: (...c) => c.forEach((x) => classes.delete(x)), contains: (c) => classes.has(c), toggle() {} },
    get textContent() { return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text; },
    set textContent(v) { this.children = []; text = String(v ?? ''); html = ''; },
    get innerHTML() { return html; },
    set innerHTML(v) { counter.writes += 1; this.children = []; html = String(v ?? ''); text = html.replace(/<[^>]+>/g, ''); },
    setAttribute(k, v) { attrs.set(k, String(v)); },
    getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
    removeAttribute(k) { attrs.delete(k); },
    append(...n) { this.children.push(...n); },
    appendChild(n) { this.children.push(n); return n; },
    prepend(...n) { this.children.unshift(...n); },
    replaceChildren(...n) { this.children = [...n]; text = ''; html = ''; },
    addEventListener() {},
    removeEventListener() {},
    querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
    querySelectorAll(sel) {
      const out = [];
      const visit = (n) => { for (const c of n.children || []) { if (c?.classList?.contains(sel.slice(1))) out.push(c); visit(c); } };
      visit(this);
      return out;
    },
  };
}

async function mountWithTitle(title) {
  const counter = { writes: 0 };
  const prev = { document: globalThis.document, window: globalThis.window };
  globalThis.document = { createElement: (t) => makeEl(t, counter), createElementNS: (_n, t) => makeEl(t, counter) };
  globalThis.window = { katex };
  const key = 'arxiv:hep-th/0603001';
  const paper = { key, title, authors: ['A. Author'], year: 2006 };
  const fetchImpl = async (url, init = {}) => {
    const method = (init.method || 'GET').toUpperCase();
    let body;
    if (method === 'GET' && url.split('?')[0] === LIBRARY_API_BASE) body = { papers: [{ paper, owned: true }], count: 1 };
    else if (method === 'GET' && url === libraryPaperUrl(key)) {
      body = { paper, aliases: [key], fulltext: [], seen: [], skeletons: [], findings: [], paper_text: [], source_items: [] };
    } else body = {};
    return { ok: true, status: 200, json: async () => body, text: async () => JSON.stringify(body) };
  };
  try {
    const host = makeEl('div', counter);
    const pane = mountLibraryPane(host, {
      autoLoad: false, fetchImpl, getToken: () => 'tok', listProjects: async () => ({ projects: [] }),
    });
    await pane.loadPapers({});
    const openBtn = host.querySelector('.library-paper-open-btn');
    await pane.openPaperDetail(key);
    const detailTitle = host.querySelector('.library-detail-title');
    return { openBtn, detailTitle, counter };
  } finally {
    globalThis.document = prev.document;
    globalThis.window = prev.window;
  }
}

test('F9: library list and detail titles render inline TeX with KaTeX', async () => {
  const { openBtn, detailTitle } = await mountWithTitle('Entanglement entropy in $\\mathrm{AdS}_3/\\mathrm{CFT}_2$');
  for (const node of [openBtn, detailTitle]) {
    assert.ok(node, 'title element mounted');
    assert.ok(node.innerHTML.includes('class="katex"'), `expected KaTeX markup, got: ${node.innerHTML || node.textContent}`);
    assert.ok(!node.textContent.includes('$'), 'raw TeX delimiters must not be shown');
  }
});

test('F9: plain library titles stay textContent (no innerHTML writes)', async () => {
  const { openBtn, counter } = await mountWithTitle('<b>Plain</b> title');
  assert.equal(openBtn.textContent, '<b>Plain</b> title');
  assert.equal(counter.writes, 0);
});
