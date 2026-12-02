// Node UI tests for Lesson 5 Slice 2: Explore "Send citations to Solve" handoff UI
// (api_idea.js, idea_chat_ui.js, idea_verdict_ui.js) and Solve inherited premises display (solve_setup.js).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  getActiveExploreSessionId,
  getExploreSession,
  sendExploreCitationsToSolve,
  setActiveExploreSessionId,
} from '../assets/api_idea.js';
import {
  SEND_CITATIONS_TO_SOLVE_LABEL as CHAT_SEND_LABEL,
  buildChatCitationsHandoffPayload,
  renderExploreChatCitations,
} from '../assets/idea_chat_ui.js';
import {
  SEND_CITATIONS_TO_SOLVE_LABEL as VERDICT_SEND_LABEL,
  collectVerdictCitations,
  renderVerdictTable,
} from '../assets/idea_verdict_ui.js';
import { createSolveSetupView } from '../assets/solve_setup.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ASSETS_DIR = path.resolve(__dirname, '../assets');
const FORBIDDEN_S8_RE = /\b(verified|proved|new|novel)\b/i;

function flushMicrotasks() { return new Promise((resolve) => setTimeout(resolve, 0)); }

function installMiniDom({ csrfToken = '' } = {}) {
  let innerHtmlWrites = 0;
  const dispatchedEvents = [];
  let doc = null;

  class MiniNode {
    constructor(nodeType, tag, text = '') {
      this.nodeType = nodeType;
      this.tagName = tag ? String(tag).toUpperCase() : '';
      this.ownerDocument = doc;
      this.children = [];
      this.childNodes = this.children;
      this.attrs = new Map();
      this.classes = new Set();
      this.listeners = new Map();
      this._text = String(text);
      this._html = '';
      this.nodeValue = nodeType === 3 ? this._text : null;
      this.style = {};
      this.type = ''; this.title = ''; this.value = ''; this.placeholder = '';
      this.disabled = false; this.checked = false; this.selected = false; this.open = false;
      this.rows = 0; this.parentNode = null;
    }
    get className() { return [...this.classes].join(' '); }
    set className(v) {
      this.classes.clear();
      for (const c of String(v || '').split(/\s+/).filter(Boolean)) this.classes.add(c);
    }
    get classList() {
      return {
        add: (...cs) => cs.forEach((c) => this.classes.add(c)),
        remove: (...cs) => cs.forEach((c) => this.classes.delete(c)),
        contains: (c) => this.classes.has(c),
      };
    }
    get textContent() {
      if (this.nodeType === 3 || this.children.length === 0) return this._text;
      return this._text + this.children.map((c) => c.textContent).join('');
    }
    set textContent(v) {
      this._text = String(v ?? ''); this._html = '';
      this.nodeValue = this.nodeType === 3 ? this._text : null;
      this.children.length = 0;
    }
    get innerHTML() { return this._html; }
    set innerHTML(v) { innerHtmlWrites += 1; this._html = String(v ?? ''); this.children.length = 0; }
    append(...nodes) {
      for (const n of nodes) {
        if (n == null) continue;
        const child = typeof n === 'string' ? new MiniNode(3, '', n) : n;
        child.parentNode = this;
        this.children.push(child);
      }
    }
    appendChild(n) { this.append(n); return n; }
    replaceChildren(...nodes) { this.children.length = 0; this._text = ''; this.append(...nodes); }
    setAttribute(k, v) {
      const key = String(k), val = String(v);
      this.attrs.set(key, val);
      if (key === 'class') this.className = val;
    }
    getAttribute(k) { return this.attrs.has(String(k)) ? this.attrs.get(String(k)) : null; }
    removeAttribute(k) { this.attrs.delete(String(k)); }
    contains(target) {
      if (!target) return false;
      return target === this || this.children.some((c) => typeof c?.contains === 'function' && c.contains(target));
    }
    addEventListener(evt, fn) {
      const list = this.listeners.get(evt) || [];
      list.push(fn);
      this.listeners.set(evt, list);
    }
    click() { for (const fn of this.listeners.get('click') || []) fn({ target: this }); }
    findAll(pred, acc = []) {
      if (pred(this)) acc.push(this);
      for (const c of this.children) c.findAll(pred, acc);
      return acc;
    }
    findOne(pred) { return this.findAll(pred)[0] || null; }
  }

  const prevDoc = globalThis.document, prevWin = globalThis.window, prevFetch = globalThis.fetch;
  const prevActiveSid = globalThis.__reSearchActiveSessionId;
  const prevRail = globalThis.__reSearchSessionRail, prevStages = globalThis.__reSearchModeStages;
  setActiveExploreSessionId('');
  delete globalThis.__reSearchActiveSessionId;
  delete globalThis.__reSearchSessionRail;
  delete globalThis.__reSearchModeStages;

  doc = {
    activeElement: null,
    createElement: (tag) => new MiniNode(1, tag),
    createElementNS: (_ns, tag) => new MiniNode(1, tag),
    createTextNode: (t) => new MiniNode(3, '', t),
    querySelector: (sel) => (sel === 'meta[name="re-search-csrf"]' && csrfToken ? { content: csrfToken } : null),
    dispatchEvent: (ev) => { dispatchedEvents.push(ev); return true; },
  };
  globalThis.document = doc;
  globalThis.window = {};

  return {
    doc,
    dispatchedEvents,
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() {
      globalThis.document = prevDoc;
      globalThis.window = prevWin;
      globalThis.fetch = prevFetch;
      globalThis.__reSearchActiveSessionId = prevActiveSid;
      globalThis.__reSearchSessionRail = prevRail;
      globalThis.__reSearchModeStages = prevStages;
      setActiveExploreSessionId('');
    },
  };
}

function sampleVerdictView(overrides = {}) {
  return {
    session_id: 'sess-explore-9',
    title: 'Lanczos growth check',
    statement: { rev: 1, text: 'Lanczos coefficients grow linearly in volume-law.' },
    sharpened_idea: {
      subclaims: [
        { id: 'sc-1', text: 'Linear Lanczos growth', idea_quote: 'Lanczos coefficients grow linearly' },
        { id: 'sc-2', text: 'Area-law saturation', idea_quote: 'saturate in area-law' },
        { id: 'sc-3', text: 'Abstract hint', idea_quote: 'area-law' },
      ],
    },
    evidence: [
      { id: 'xe-10', paper_key: 'arxiv:2405.01111', source_id: 'src-1', path: 'src-1/paper.tex', start_line: 12, end_line: 18, quote: 'Lanczos coefficients grow linearly across the volume-law regime.', gist: 'Linear Lanczos growth' },
      { id: 'xe-11', paper_key: 'arxiv:2405.02222', source_id: 'src-2', path: 'src-2/paper.tex', start_line: 40, end_line: 44, quote: 'Saturation appears in the area-law phase.' },
    ],
    abstract_evidence: [{ id: 'xa-12', paper_key: 'arxiv:2405.03333', quote: 'Abstract-only discussion of area-law bounds.' }],
    verdicts: {
      map_seq: 7,
      verdicts: [
        { subclaim_id: 'sc-1', status: 'judged_same', overlaps: [{ paper_key: 'arxiv:2405.01111', evidence_ids: ['xe-10', 'xa-12'] }] },
        { subclaim_id: 'sc-2', status: 'judged_partial', overlaps: [{ paper_key: 'arxiv:2405.02222', evidence_ids: ['xe-10', 'xe-11'] }] },
        { subclaim_id: 'sc-3', status: 'abstract_only', overlaps: [], abstract_matches: [{ evidence_id: 'xa-12', paper_key: 'arxiv:2405.03333', quote: 'Abstract-only discussion.' }] },
      ],
    },
    ...overrides,
  };
}

test('sendExploreCitationsToSolve posts JSON with X-ReSearch-Token and rejects empty sessionId', async () => {
  const dom = installMiniDom({ csrfToken: 'tok-pkg7-csrf' });
  try {
    await assert.rejects(
      () => sendExploreCitationsToSolve('   ', { citations: [] }),
      /sessionId is required/i,
    );

    const calls = [];
    globalThis.fetch = async (url, init) => {
      calls.push({ url, init });
      return {
        ok: true,
        status: 201,
        text: async () => JSON.stringify({ child_session_id: 'solve-42', mode: 'solve' }),
      };
    };

    const payload = {
      title: 'Check bound',
      citations: [{ source_id: 'src-1', path: 'src-1/paper.tex', start_line: 2, end_line: 3 }],
    };
    const res = await sendExploreCitationsToSolve('exp/1', payload);
    assert.equal(res.child_session_id, 'solve-42');
    assert.equal(calls.length, 1);
    assert.equal(calls[0].url, '/api/sessions/exp%2F1/idea/citations-to-solve');
    assert.equal(calls[0].init.method, 'POST');
    assert.equal(calls[0].init.headers['X-ReSearch-Token'], 'tok-pkg7-csrf');
    assert.equal(calls[0].init.headers['Content-Type'], 'application/json');
    assert.deepEqual(JSON.parse(calls[0].init.body), payload);
  } finally {
    dom.restore();
  }
});

test('Explore Verdict table "Send citations to Solve" sends deduplicated full-text citations, excludes xa-*, and handles empty/abstract-only states', async () => {
  const dom = installMiniDom({ csrfToken: 'tok-verdict' });
  try {
    assert.equal(VERDICT_SEND_LABEL, 'Send citations to Solve');
    const view = sampleVerdictView();

    const collected = collectVerdictCitations(view);
    assert.deepEqual(collected.evidence_ids, ['xe-10', 'xe-11']);
    assert.deepEqual(collected.subclaim_ids, ['sc-1', 'sc-2']);
    assert.equal(collected.citations.length, 2);
    assert.ok(collected.citations.every((c) => !c.evidence_id.startsWith('xa-')));

    // Callback path with matched full-text citations.
    const sentPayloads = [];
    const openedSessions = [];
    const tableEl = renderVerdictTable(view, {
      onSendCitationsToSolve: async (p) => {
        sentPayloads.push(p);
        return { session_id: 'solve-child-1', mode: 'solve' };
      },
      onOpenChildSession: (r) => openedSessions.push(r),
    });

    const btn = tableEl.findOne((n) => n.getAttribute('data-testid') === 'verdict-send-citations-to-solve-btn');
    const status = tableEl.findOne((n) => n.getAttribute('data-testid') === 'verdict-handoff-status');
    assert.ok(btn, 'verdict handoff button must render');
    assert.equal(btn.disabled, false);
    assert.equal(btn.getAttribute('data-action'), 'send-citations-to-solve');
    assert.equal(btn.textContent, 'Send citations to Solve');

    btn.click();
    await flushMicrotasks();

    assert.equal(sentPayloads.length, 1);
    assert.equal(sentPayloads[0].title, 'Lanczos growth check');
    assert.equal(sentPayloads[0].statement, 'Lanczos coefficients grow linearly in volume-law.');
    assert.deepEqual(sentPayloads[0].evidence_ids, ['xe-10', 'xe-11']);
    assert.deepEqual(sentPayloads[0].subclaim_ids, ['sc-1', 'sc-2']);
    assert.equal(sentPayloads[0].citations.length, 2);
    assert.equal(openedSessions.length, 1);
    assert.equal(openedSessions[0].session_id, 'solve-child-1');
    assert.equal(status.textContent, 'Sent to Solve.');
    assert.equal(FORBIDDEN_S8_RE.test(btn.textContent + ' ' + status.textContent), false);

    // Default endpoint path dispatches research:open-session event.
    const fetchCalls = [];
    globalThis.fetch = async (url, init) => {
      fetchCalls.push({ url, init });
      return { ok: true, status: 200, text: async () => JSON.stringify({ session_id: 'solve-child-2' }) };
    };
    const defaultTable = renderVerdictTable(view, {});
    defaultTable.findOne((n) => n.getAttribute('data-testid') === 'verdict-send-citations-to-solve-btn').click();
    await flushMicrotasks();
    assert.equal(fetchCalls.length, 1);
    assert.equal(fetchCalls[0].url, '/api/sessions/sess-explore-9/idea/citations-to-solve');
    assert.equal(dom.dispatchedEvents.length, 1);
    assert.equal(dom.dispatchedEvents[0].type, 'research:open-session');
    assert.equal(dom.dispatchedEvents[0].detail.session_id, 'solve-child-2');

    // Empty verdicts AND abstract-only verdicts keep button disabled and make ZERO fetch/callback calls.
    let zeroCalls = 0;
    globalThis.fetch = async () => { zeroCalls += 1; throw new Error('must not fetch'); };
    for (const emptyView of [
      sampleVerdictView({ verdicts: { map_seq: 1, verdicts: [] } }),
      sampleVerdictView({
        verdicts: {
          map_seq: 2,
          verdicts: [{
            subclaim_id: 'sc-3',
            status: 'abstract_only',
            overlaps: [{ paper_key: 'arxiv:2405.03333', evidence_ids: ['xa-12'] }],
            abstract_matches: [{ evidence_id: 'xa-12', paper_key: 'arxiv:2405.03333', quote: 'Abstract only.' }],
          }],
        },
      }),
    ]) {
      const el = renderVerdictTable(emptyView, {
        onSendCitationsToSolve: () => { zeroCalls += 1; },
      });
      const eBtn = el.findOne((n) => n.getAttribute('data-testid') === 'verdict-send-citations-to-solve-btn');
      const eStatus = el.findOne((n) => n.getAttribute('data-testid') === 'verdict-handoff-status');
      assert.equal(eBtn.disabled, true);
      assert.equal(eBtn.getAttribute('data-empty-citations'), 'true');
      eBtn.click();
      await flushMicrotasks();
      assert.equal(eStatus.textContent, 'No matched citations to send.');
      assert.equal(FORBIDDEN_S8_RE.test(eBtn.title + ' ' + eStatus.textContent), false);
    }
    assert.equal(zeroCalls, 0);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('Explore Chat citations "Send citations to Solve" sends only matched citations, guards unread-only, and renders errors XSS-safely', async () => {
  const dom = installMiniDom({ csrfToken: 'tok-chat' });
  try {
    assert.equal(CHAT_SEND_LABEL, 'Send citations to Solve');
    const mixed = [
      {
        paper_ref: 'arxiv:2501.00001',
        paper_key: 'arxiv:2501.00001',
        source_id: 'src-p1',
        path: 'src-p1/paper1.tex',
        start_line: 2,
        end_line: 3,
        matched: true,
        status: 'matched',
        quote: 'Matched theorem statement.',
        label: 'Theorem 1',
      },
      {
        paper_ref: 'arxiv:2501.00002',
        paper_key: 'arxiv:2501.00002',
        source_id: 'src-p2',
        path: 'src-p2/paper2.tex',
        start_line: 9,
        end_line: 10,
        matched: false,
        status: 'unread',
        reason: 'Lines not read from this paper in this conversation',
      },
    ];

    const built = buildChatCitationsHandoffPayload(mixed, { title: 'Chat follow-up', statement: 'Derive corollary' });
    assert.equal(built.title, 'Chat follow-up');
    assert.equal(built.statement, 'Derive corollary');
    assert.equal(built.citations.length, 1);
    assert.deepEqual(built.citations[0], {
      source_id: 'src-p1',
      path: 'src-p1/paper1.tex',
      start_line: 2,
      end_line: 3,
      quote: 'Matched theorem statement.',
      paper_key: 'arxiv:2501.00001',
      label: 'Theorem 1',
    });

    const fetchCalls = [];
    globalThis.fetch = async (url, init) => {
      fetchCalls.push({ url, init });
      return { ok: true, status: 201, text: async () => JSON.stringify({ session_id: 'solve-from-chat' }) };
    };
    const opened = [];
    const panel = renderExploreChatCitations(mixed, {
      sessionId: 'exp-chat-7',
      title: 'Chat follow-up',
      onOpenChildSession: (r) => opened.push(r),
    });
    const btn = panel.findOne((n) => n.getAttribute('data-testid') === 'chat-send-citations-to-solve-btn');
    const status = panel.findOne((n) => n.getAttribute('data-testid') === 'chat-handoff-status');
    assert.ok(btn && !btn.disabled);
    btn.click();
    await flushMicrotasks();

    assert.equal(fetchCalls.length, 1);
    assert.equal(fetchCalls[0].url, '/api/sessions/exp-chat-7/idea/citations-to-solve');
    const body = JSON.parse(fetchCalls[0].init.body);
    assert.equal(body.citations.length, 1);
    assert.equal(body.citations[0].source_id, 'src-p1');
    assert.equal(opened.length, 1);
    assert.equal(opened[0].session_id, 'solve-from-chat');
    assert.equal(status.textContent, 'Sent to Solve.');

    // Unread-only citations: disabled button and zero network/callback calls.
    let blockedCalls = 0;
    globalThis.fetch = async () => { blockedCalls += 1; throw new Error('must not fetch'); };
    const unreadPanel = renderExploreChatCitations([mixed[1]], {
      sessionId: 'exp-chat-7',
      onSendCitationsToSolve: () => { blockedCalls += 1; },
    });
    const uBtn = unreadPanel.findOne((n) => n.getAttribute('data-testid') === 'chat-send-citations-to-solve-btn');
    const uStatus = unreadPanel.findOne((n) => n.getAttribute('data-testid') === 'chat-handoff-status');
    assert.equal(uBtn.disabled, true);
    assert.equal(uBtn.getAttribute('data-empty-citations'), 'true');
    uBtn.click();
    await flushMicrotasks();
    assert.equal(uStatus.textContent, 'No matched citations to send.');
    assert.equal(blockedCalls, 0);

    // Endpoint error with XSS payload renders safely via textContent and re-enables button.
    const xssErr = 'Bad payload <img src=x onerror=alert(1)>';
    globalThis.fetch = async () => ({
      ok: false,
      status: 400,
      text: async () => JSON.stringify({ error: xssErr }),
    });
    const errPanel = renderExploreChatCitations([mixed[0]], { sessionId: 'exp-chat-7' });
    const errBtn = errPanel.findOne((n) => n.getAttribute('data-testid') === 'chat-send-citations-to-solve-btn');
    const errStatus = errPanel.findOne((n) => n.getAttribute('data-testid') === 'chat-handoff-status');
    errBtn.click();
    await flushMicrotasks();
    assert.equal(errBtn.disabled, false);
    assert.equal(errStatus.textContent, xssErr);
    assert.equal(errPanel.findAll((n) => n.tagName === 'IMG').length, 0);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('Solve setup renders inherited Premises from Explore & Investigate with Found/Given badges, provenance, dropped warning, and collapsed reference_lookup', () => {
  const dom = installMiniDom();
  try {
    const host = dom.doc.createElement('div');
    const xssQuote = 'Exact bound <img src=x onerror=alert(1)> holds.';
    const view = createSolveSetupView(host, {
      initial: {
        statement: 'Compute the asymptotic slope.',
        inheritedPremises: {
          heading: 'Premises from Explore',
          source_mode: 'explore',
          quotes_dropped: 1,
          premises: [
            { status: 'cited', badge_label: 'Found', label: 'Linear Lanczos growth', path: 'src-1/paper.tex', start_line: 2, end_line: 3, paper_key: 'arxiv:2405.01111', quote: xssQuote },
            { status: 'given', label: 'Unmatched background note' },
          ],
        },
      },
    });

    const inheritedSec = host.findOne((n) => n.getAttribute('data-testid') === 'solve-inherited-premises');
    assert.ok(inheritedSec, 'inherited premises section must render on setup card');
    assert.ok(inheritedSec.textContent.includes('Premises from Explore'));
    assert.ok(inheritedSec.textContent.includes('1 quote(s) not matched — downgraded to Given'));
    assert.ok(inheritedSec.textContent.includes('src-1/paper.tex:L2-L3'));
    assert.ok(inheritedSec.textContent.includes('arxiv:2405.01111'));
    assert.ok(inheritedSec.textContent.includes(xssQuote));
    assert.equal(inheritedSec.findAll((n) => n.tagName === 'IMG').length, 0);

    const badges = inheritedSec.findAll((n) => n.classList.contains('ui-badge'));
    assert.equal(badges.length, 2);
    assert.equal(badges[0].textContent, 'Found');
    assert.equal(badges[0].getAttribute('data-icon'), 'quote');
    assert.equal(badges[0].getAttribute('data-tone'), 'ok');
    assert.equal(badges[0].getAttribute('data-border'), 'solid');
    assert.equal(badges[1].textContent, 'Given');
    assert.equal(badges[1].getAttribute('data-icon'), 'user');
    assert.equal(badges[1].getAttribute('data-tone'), 'neutral');
    assert.equal(FORBIDDEN_S8_RE.test(inheritedSec.textContent), false, `R22/S8 violation in: ${inheritedSec.textContent}`);

    // applyView updates inherited premises to Investigate heading and defaults cited badge to Found.
    view.applyView({
      inherited_premises: {
        heading: 'Premises from Investigate',
        source_mode: 'investigate',
        quotes_dropped: 0,
        premises: [{ status: 'cited', label: 'Lemma 2.1', source_ref: { path: 'src-7/main.tex', start_line: 10, end_line: 14 } }],
      },
    });
    const invSec = host.findOne((n) => n.getAttribute('data-testid') === 'solve-inherited-premises');
    assert.ok(invSec.textContent.includes('Premises from Investigate'));
    assert.ok(invSec.textContent.includes('src-7/main.tex:L10-L14'));
    assert.equal(invSec.findOne((n) => n.classList.contains('ui-badge')).textContent, 'Found');
    assert.equal(invSec.findOne((n) => n.getAttribute('data-testid') === 'solve-inherited-dropped'), null);
    assert.equal(FORBIDDEN_S8_RE.test(invSec.textContent), false);

    // Collapsed view renders inherited reference_lookup step with backend Found badge & provenance, excluding solver steps.
    view.applyView({
      setup: { revision: 1, task_kind: 'calculate', statement: 'Compute the asymptotic slope.' },
      steps: [
        {
          entry_id: 'e-1', entry_type: 'reference_lookup', origin: 'given',
          summary: 'Inherited citation from Explore',
          source_ref: { source_id: 'src-1', path: 'src-1/paper.tex', start_line: 2, end_line: 3, quote: 'Matched line.' },
          badge: { own: 'cited', label: 'Found' },
        },
        {
          entry_id: 'e-2', entry_type: 'derivation', origin: 'solver',
          summary: 'Solver step hidden from given list',
          badge: { own: 'verified', label: 'Verified' },
        },
      ],
    });
    const givenList = host.findOne((n) => n.getAttribute('data-testid') === 'solve-given-steps');
    assert.ok(givenList);
    const cards = givenList.findAll((n) => n.classList.contains('solve-given-card'));
    assert.equal(cards.length, 1);
    assert.ok(cards[0].textContent.includes('Inherited citation from Explore'));
    assert.ok(cards[0].textContent.includes('src-1/paper.tex:L2-L3'));
    const cardBadge = cards[0].findOne((n) => n.classList.contains('ui-badge'));
    assert.equal(cardBadge.textContent, 'Found');
    assert.equal(cardBadge.getAttribute('data-icon'), 'quote');
    assert.equal(cardBadge.getAttribute('data-tone'), 'ok');
    assert.ok(!givenList.textContent.toLowerCase().includes('verified'));
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('Live fallback resolves active Explore session via getExploreSession and navigates via __reSearchSessionRail for Verdict & live-shape Chat citations', async () => {
  const dom = installMiniDom({ csrfToken: 'tok-live' });
  try {
    const fetchCalls = [];
    const railCalls = [];
    globalThis.__reSearchSessionRail = {
      upsertSession: async (sess, opts) => { railCalls.push({ sess, opts }); },
    };
    let nextChild = 0;
    globalThis.fetch = async (url, init) => {
      fetchCalls.push({ url, init });
      if (init.method === 'GET') {
        return { ok: true, status: 200, text: async () => JSON.stringify({ id: 's-live-fallback', mode: 'explore' }) };
      }
      nextChild += 1;
      return {
        ok: true,
        status: 201,
        text: async () => JSON.stringify({
          session_id: `solve-live-${nextChild}`,
          mode: 'solve',
          prefill: { title: `Solve child ${nextChild}` },
        }),
      };
    };

    await getExploreSession('s-live-fallback');
    assert.equal(getActiveExploreSessionId(), 's-live-fallback');

    // 1. Verdict table WITHOUT view.session_id, callbacks.sessionId, or callbacks.onOpenChildSession.
    const liveView = sampleVerdictView({ session_id: undefined });
    const verdictEl = renderVerdictTable(liveView, {});
    verdictEl.findOne((n) => n.getAttribute('data-testid') === 'verdict-send-citations-to-solve-btn').click();
    await flushMicrotasks();

    assert.equal(fetchCalls[1].url, '/api/sessions/s-live-fallback/idea/citations-to-solve');
    assert.equal(railCalls.length, 1);
    assert.deepEqual(railCalls[0], {
      sess: { id: 'solve-live-1', title: 'Solve child 1', mode: 'solve', archived: false },
      opts: { select: true },
    });

    // 2. Live-shape Chat citation (NO quote property) WITHOUT options.sessionId or options.onOpenChildSession.
    const liveChatCite = [{
      paper_ref: 'arxiv:2405.01111', paper_key: 'arxiv:2405.01111',
      source_id: 'src-live', path: 'src-live/paper.tex', start_line: 3, end_line: 3, matched: true, status: 'matched',
    }];
    const livePayload = buildChatCitationsHandoffPayload(liveChatCite);
    assert.deepEqual(livePayload.citations, [{
      source_id: 'src-live', path: 'src-live/paper.tex', start_line: 3, end_line: 3, paper_key: 'arxiv:2405.01111',
    }]);
    assert.equal('quote' in livePayload.citations[0], false);

    const chatEl = renderExploreChatCitations(liveChatCite, {});
    chatEl.findOne((n) => n.getAttribute('data-testid') === 'chat-send-citations-to-solve-btn').click();
    await flushMicrotasks();

    assert.equal(fetchCalls[2].url, '/api/sessions/s-live-fallback/idea/citations-to-solve');
    const chatBody = JSON.parse(fetchCalls[2].init.body);
    assert.deepEqual(chatBody.citations, [{
      source_id: 'src-live', path: 'src-live/paper.tex', start_line: 3, end_line: 3, paper_key: 'arxiv:2405.01111',
    }]);
    assert.equal(railCalls.length, 2);
    assert.deepEqual(railCalls[1], {
      sess: { id: 'solve-live-2', title: 'Solve child 2', mode: 'solve', archived: false },
      opts: { select: true },
    });
  } finally {
    dom.restore();
  }
});

test('Hygiene: zero innerHTML and <= 600 lines across all touched Slice 2 JS files', () => {
  const touched = [
    path.join(ASSETS_DIR, 'api_idea.js'),
    path.join(ASSETS_DIR, 'idea_chat_ui.js'),
    path.join(ASSETS_DIR, 'idea_verdict_ui.js'),
    path.join(ASSETS_DIR, 'solve_setup.js'),
    fileURLToPath(import.meta.url),
  ];
  for (const filePath of touched) {
    const src = fs.readFileSync(filePath, 'utf8');
    const lines = src.split('\n').length;
    assert.ok(lines <= 600, `${path.basename(filePath)} has ${lines} lines (limit <= 600)`);
    if (filePath.startsWith(ASSETS_DIR)) {
      const codeOnly = src.replace(/\/\/[^\n]*/g, '');
      assert.equal(codeOnly.includes('innerHTML'), false, `${path.basename(filePath)} must never use innerHTML`);
    }
  }
});
