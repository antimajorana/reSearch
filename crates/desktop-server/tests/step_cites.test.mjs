// Regression tests for #24 (`[e-N]` step citations) and #25 (Conversation view `[L...]` links).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { linkStepCitations } from '../assets/step_cites.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(here, '..');
const assetsDir = path.join(crateRoot, 'assets');

function installMiniDom(t) {
  const prev = { document: globalThis.document, window: globalThis.window };
  const makeText = (val) => ({
    nodeType: 3,
    nodeValue: String(val ?? ''),
    get textContent() { return this.nodeValue; },
    parentNode: null,
    replaceWith(...nodes) {
      const parent = this.parentNode;
      if (!parent) return;
      const idx = parent.childNodes.indexOf(this);
      if (idx < 0) return;
      for (const n of nodes) n.parentNode = parent;
      parent.childNodes.splice(idx, 1, ...nodes);
    },
  });

  const makeEl = (tag, cls = '') => {
    let html = '';
    const listeners = new Map();
    const attrs = new Map();
    const el = {
      nodeType: 1,
      tagName: String(tag).toUpperCase(),
      className: cls,
      dataset: {},
      type: '',
      title: '',
      id: '',
      childNodes: [],
      parentNode: null,
      ownerDocument: null,
      get children() { return this.childNodes.filter((n) => n.nodeType === 1); },
      get textContent() { return this.childNodes.map((n) => n.textContent ?? '').join(''); },
      set textContent(v) {
        const tn = makeText(v);
        tn.parentNode = el;
        el.childNodes = [tn];
        html = String(v ?? '');
      },
      get innerHTML() { return html; },
      set innerHTML(v) {
        html = String(v ?? '');
        el.childNodes = [];
        // Parse lightweight paragraphs and inline code/katex spans produced by markdownToRenderedHtml.
        const tokRe = /<(p|code|pre|span)(?:\s+class="([^"]*)")?>([\s\S]*?)<\/\1>/gi;
        let last = 0;
        let m;
        while ((m = tokRe.exec(html)) !== null) {
          if (m.index > last) {
            const plain = html.slice(last, m.index).replace(/<[^>]+>/g, '');
            if (plain) el.append(makeText(plain));
          }
          const sub = makeEl(m[1], m[2] || '');
          const inner = m[3];
          if (/<\w+[\s>]/.test(inner)) sub.innerHTML = inner;
          else sub.textContent = inner.replace(/<[^>]+>/g, '');
          el.append(sub);
          last = tokRe.lastIndex;
        }
        if (last === 0) {
          const stripped = html.replace(/<[^>]+>/g, '');
          if (stripped) el.append(makeText(stripped));
        } else if (last < html.length) {
          const tail = html.slice(last).replace(/<[^>]+>/g, '');
          if (tail) el.append(makeText(tail));
        }
      },
      append(...nodes) {
        for (const n of nodes) {
          const c = typeof n === 'string' ? makeText(n) : n;
          c.parentNode = el;
          c.ownerDocument = globalThis.document;
          el.childNodes.push(c);
        }
      },
      appendChild(n) { el.append(n); return n; },
      replaceChildren(...nodes) { el.childNodes = []; html = ''; el.append(...nodes); },
      setAttribute(k, v) { attrs.set(String(k), String(v)); if (k === 'class') el.className = v; },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      addEventListener(name, fn) {
        if (!listeners.has(name)) listeners.set(name, []);
        listeners.get(name).push(fn);
      },
      click() { for (const fn of listeners.get('click') || []) fn({ currentTarget: el, target: el }); },
      querySelector(sel) { return el.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || n.nodeType !== 1) return false;
          if (sel.startsWith('.')) return String(n.className || '').split(/\s+/).includes(sel.slice(1));
          const am = sel.match(/^([a-zA-Z0-9_-]+)?\[([^=\]]+)(?:="([^"]*)")?\]$/);
          if (am) {
            if (am[1] && n.tagName !== am[1].toUpperCase()) return false;
            const v = n.getAttribute(am[2]);
            return am[3] === undefined ? v !== null : v === am[3];
          }
          return n.tagName === sel.toUpperCase();
        };
        const visit = (cur) => {
          for (const c of cur.childNodes) {
            if (c.nodeType === 1) {
              if (match(c)) out.push(c);
              visit(c);
            }
          }
        };
        visit(el);
        return out;
      },
      remove() {},
    };
    el.ownerDocument = globalThis.document;
    return el;
  };

  const byId = new Map();
  globalThis.document = {
    createElement: (tag) => makeEl(tag),
    createTextNode: (txt) => makeText(txt),
    getElementById: (id) => byId.get(id) || null,
  };
  globalThis.window = {
    katex: {
      renderToString: (tex) => `<span class="katex">${tex}</span>`,
    },
  };
  t.after(() => Object.assign(globalThis, prev));
  return { makeEl, makeText, byId };
}

test('assets_table.rs registers step_cites.js and step_cites.js has zero innerHTML', () => {
  const tableRs = fs.readFileSync(path.join(crateRoot, 'src', 'assets_table.rs'), 'utf8');
  assert.ok(tableRs.includes('"/assets/step_cites.js"'));
  const raw = fs.readFileSync(path.join(assetsDir, 'step_cites.js'), 'utf8');
  const codeOnly = raw.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  assert.ok(!/\b(innerHTML|outerHTML|insertAdjacentHTML)\b/.test(codeOnly));
});

test('#24: linkStepCitations turns prose [e-2] and [e-3, e-4] into clickable buttons and skips code/pre/.katex', (t) => {
  const { makeEl } = installMiniDom(t);
  const root = makeEl('div');
  const p = makeEl('p');
  p.append('Sum is ');
  const kx = makeEl('span', 'katex'); kx.append('[e-5]');
  p.append(kx, ' [e-2]. Multi [e-3, e-4]. Code: ');
  const code = makeEl('code'); code.append('[e-9]');
  p.append(code, '.');
  root.append(p);

  const inspected = [];
  linkStepCitations(root, (id) => inspected.push(id));

  const btns = root.querySelectorAll('.step-cite');
  assert.deepEqual(btns.map((b) => b.getAttribute('data-entry-id')), ['e-2', 'e-3', 'e-4']);
  assert.deepEqual(btns.map((b) => b.textContent), ['[e-2]', '[e-3]', '[e-4]']);
  assert.equal(btns[0].type, 'button');
  assert.equal(btns[0].title, 'Opens this proof step; the app has not checked that it supports the sentence');
  assert.equal(code.querySelectorAll('.step-cite').length, 0);
  assert.equal(kx.querySelectorAll('.step-cite').length, 0);
  for (const b of btns) b.click();
  assert.deepEqual(inspected, ['e-2', 'e-3', 'e-4']);
});

test('#24 & #25: buildAssistantMessageRow and Conversation view stream link [e-N] and [L...] cites cleanly', async (t) => {
  const { makeEl, byId } = installMiniDom(t);
  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
  const stepCitesUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'step_cites.js')).href);
  const paperCitesUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'paper_cites.js')).href);
  const traceStub = JSON.stringify(`data:text/javascript;base64,${Buffer.from('export const buildHonestyNoticeCard = () => null; export const buildStructuredTraceCard = () => document.createElement("div"); export const buildVerificationVerdictCard = () => null;').toString('base64')}`);
  const apiStub = JSON.stringify(`data:text/javascript;base64,${Buffer.from('export const respondApproval = async () => ({});').toString('base64')}`);

  const turnsSrc = fs.readFileSync(path.join(assetsDir, 'stream_turns.js'), 'utf8')
    .replaceAll("'/assets/math.js'", mathUrl)
    .replaceAll("'/assets/rich_render.js'", richUrl)
    .replaceAll("'/assets/step_cites.js'", stepCitesUrl)
    .replaceAll("'/assets/paper_cites.js'", paperCitesUrl)
    .replaceAll("'/assets/trace_cards.js'", traceStub);
  const turnsUrl = `data:text/javascript;base64,${Buffer.from(turnsSrc).toString('base64')}`;
  const turnsMod = await import(turnsUrl);

  const inspected = [];
  const row = turnsMod.buildAssistantMessageRow(
    'Sum is $x$ [e-2]. See `[e-9]`.',
    '',
    [],
    { seq: 1 },
    { onInspectStep: (id) => inspected.push(id) },
  );
  const stepBtns = row.querySelectorAll('.step-cite');
  assert.deepEqual(stepBtns.map((b) => b.getAttribute('data-entry-id')), ['e-2']);
  stepBtns[0].click();
  assert.deepEqual(inspected, ['e-2']);

  // Wire stream.js for Conversation view of an Investigate session (#25).
  const streamSrc = fs.readFileSync(path.join(assetsDir, 'stream.js'), 'utf8')
    .replaceAll("'/assets/api.js'", apiStub)
    .replaceAll("'/assets/math.js'", mathUrl)
    .replaceAll("'/assets/rich_render.js'", richUrl)
    .replaceAll("'/assets/step_cites.js'", stepCitesUrl)
    .replaceAll("'/assets/paper_cites.js'", paperCitesUrl)
    .replaceAll("'/assets/trace_cards.js'", traceStub)
    .replaceAll("'/assets/stream_turns.js'", JSON.stringify(turnsUrl));
  const streamMod = await import(`data:text/javascript;base64,${Buffer.from(streamSrc).toString('base64')}`);

  const streamRoot = makeEl('div');
  const inner = makeEl('div', 'stream-inner');
  streamRoot.append(inner);
  streamRoot.scrollTop = 0; streamRoot.scrollHeight = 0; streamRoot.clientHeight = 100;
  byId.set('message-stream', streamRoot);

  const openedLines = [];
  streamMod.initStream({
    onInspectStep: (id) => inspected.push(id),
    onOpenLineCite: (sid, src, start, end) => openedLines.push({ sid, src, start, end }),
  });

  // Real desktop-server GET /api/sessions/{id} returns mode: "investigation" and answers[].seq (without request_seq).
  streamMod.renderSessionStream('inv-1', {
    mode: 'investigation',
    sources: [{ source_id: 'src-1', primary_path: 'src-1/paper.tex' }],
    investigation: {
      source_id: 'src-1',
      answers: [{
        seq: 3,
        text: 'Confirmed [L12] and unconfirmed [L368–370] supporting [e-7].',
        cites: [
          { start: 12, end: 12, read: true },
          { start: 368, end: 370, read: false },
        ],
      }],
    },
    messages: [
      { role: 'assistant', seq: 9, text: 'Confirmed [L12] and unconfirmed [L368–370] supporting [e-7].' },
      { role: 'assistant', seq: 15, text: 'Conversation follow-up on [L42–45].' },
    ],
  });

  const lineBtns = streamRoot.querySelectorAll('.line-cite');
  assert.equal(lineBtns.length, 3);
  assert.equal(lineBtns[0].className, 'line-cite');
  assert.equal(lineBtns[1].className, 'line-cite line-cite--unconfirmed');
  assert.equal(lineBtns[2].className, 'line-cite line-cite--unconfirmed');
  lineBtns[1].click();
  lineBtns[2].click();
  assert.deepEqual(openedLines, [
    { sid: 'inv-1', src: { source_id: 'src-1', path: 'src-1/paper.tex' }, start: 368, end: 370 },
    { sid: 'inv-1', src: { source_id: 'src-1', path: 'src-1/paper.tex' }, start: 42, end: 45 },
  ]);
  const convStepBtns = streamRoot.querySelectorAll('.step-cite');
  assert.deepEqual(convStepBtns.map((b) => b.getAttribute('data-entry-id')), ['e-7']);

  // Live finalizeLiveAssistant also links [e-N] and [L...] on mode: "investigation".
  streamMod.handleTextDelta({ delta: 'Live [e-8] cites [L9].' });
  streamMod.finalizeLiveAssistant('Live [e-8] cites [L9].', { seq: 20 }, {
    mode: 'investigation',
    sources: [{ source_id: 'src-1', primary_path: 'src-1/paper.tex' }],
    investigation: { source_id: 'src-1', answers: [{ seq: 19, text: 'Live [e-8] cites [L9].', cites: [{ start: 9, end: 9, read: true }] }] },
  });
  const allLineBtns = streamRoot.querySelectorAll('.line-cite');
  assert.equal(allLineBtns.length, 4);
  assert.equal(allLineBtns[3].className, 'line-cite');
  assert.deepEqual(streamRoot.querySelectorAll('.step-cite').map((b) => b.getAttribute('data-entry-id')), ['e-7', 'e-8']);
});
