// Regression tests for qa-fix-5-explore (QA-05, QA-45, QA-46, QA-47, QA-51, QA-58, QA-59, 3-17.5).
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ASSETS_DIR = path.resolve(__dirname, '../assets');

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

test('Explore decisions are scoped to one request and session grants require an explicit choice', async () => {
  const dom = installMockDom();
  try {
    const { createExploreSessionController } = await import('../assets/idea.js');
    const host = dom.makeNode('div');
    const decisions = [];
    const ctrl = createExploreSessionController(host, {
      providers: [], openSessionEvents: false,
      decideIdeaApproval: async (...args) => { decisions.push(args); },
    });
    ctrl.setSessionView('s-approval', { statement: { text: 'My idea' } });
    const req = {
      call_id: 'p1', session: 's-approval', tool_id: 'idea_search', digest: 'exact-request',
      canonical_args: JSON.stringify({ queries: [{ provider: 'arxiv', q: '<i>boundary law</i>' }] }),
    };
    ctrl.handleSseEvent('approval_requested', { ...req, session: 'another' });
    assert.equal(host.querySelector('.approval-card'), null);
    ctrl.handleSseEvent('approval_requested', req);
    ctrl.handleSseEvent('approval_requested', req);
    assert.equal(host.querySelectorAll('.approval-card').length, 1);
    const card = host.querySelector('.approval-card');
    assert.match(card.querySelector('li').textContent, /arxiv · <i>boundary law<\/i>/);
    assert.deepEqual(card.querySelectorAll('button').map(b => b.textContent), ['Decline', 'Approve once']);
    card.querySelectorAll('button')[1].click();
    await new Promise(resolve => setTimeout(resolve, 0));
    assert.equal(host.querySelector('.approval-card'), null);
    ctrl.handleSseEvent('approval_requested', { ...req, call_id: 'p2', allow_session_approve: true });
    host.querySelector('.approval-card').querySelectorAll('button')[2].click();
    await new Promise(resolve => setTimeout(resolve, 0));
    assert.deepEqual(decisions, [
      ['s-approval', 'p1', { digest: 'exact-request', approved: true, approve_for_session: false }],
      ['s-approval', 'p2', { digest: 'exact-request', approved: true, approve_for_session: true }],
    ]);
    assert.equal(dom.innerHtmlWrites, 0);
    ctrl.destroy();
  } finally { dom.restore(); }
});

test('QA-05 & QA-47: offline Search stage renders Offline (not Done) and idle Start button invokes continue', async () => {
  const dom = installMockDom();
  try {
    const { createExploreSessionController } = await import('../assets/idea.js');
    const host = dom.makeNode('div');
    const ops = [];
    const ctrl = createExploreSessionController(host, {
      hasModel: false,
      providers: [],
      openSessionEvents: false,
      postIdeaOp: async (_sid, op, payload) => { ops.push({ op, payload }); return { ok: true }; },
    });

    const offlineView = {
      offline: true,
      next_stage: 'sharpen',
      statement: { rev: 1, text: 'Offline synthetic idea.' },
      stages: [
        { id: 'idea', label: 'Idea', stored_state: 'finished', run_state: 'done', run_state_label: 'Done' },
        { id: 'search', label: 'Search', stored_state: 'offline', run_state: null, run_state_label: 'Offline' },
      ],
      run_bar: { state: 'idle', label: 'Not started', action: 'continue', stage: 'sharpen' },
      budget: { preset_label: 'Standard', queries_used: 0, max_queries: 18, papers_fetched: 0, max_papers: 6, model_calls: { used: 0, cap: 24 } },
      empty_state: { code: 'offline_library_only', message: 'Offline: showing library matches only; nothing was searched' },
      candidates: [],
      where_i_looked: { providers: [], queries: [], not_searched: [] },
      map: { nodes: [], edges: [], legend: [] },
      directions: [],
    };

    // Without a model: Start Sharpen button is rendered and disabled with a helpful tooltip.
    ctrl.setSessionView('s-off', offlineView, false);
    const searchPill = host.querySelector('[data-stage-id="search"]');
    assert.equal(searchPill.getAttribute('data-stage-state'), 'offline');
    assert.match(searchPill.textContent, /Offline/);
    assert.doesNotMatch(searchPill.textContent, /Done/);

    const startDisabled = host.querySelector('[data-action="start-next-stage"]');
    assert.ok(startDisabled, 'Idle Start Sharpen button must render');
    assert.equal(startDisabled.textContent, 'Start Sharpen');
    assert.equal(startDisabled.disabled, true);
    assert.match(startDisabled.title, /Connect a model/i);

    // With a model connected: Start Sharpen is enabled and posts `continue`.
    ctrl.setSessionView('s-off', offlineView, true);
    const startEnabled = host.querySelector('[data-action="start-next-stage"]');
    assert.equal(startEnabled.disabled, false);
    startEnabled.click();
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(ops.length, 1);
    assert.equal(ops[0].op, 'continue');
    assert.equal(dom.innerHtmlWrites, 0);
    ctrl.destroy();
  } finally {
    dom.restore();
  }
});

test('QA-45: idea_chat_ui tolerates legacy { since_seq, cites: [{ raw_ref, read }] } payloads cleanly', async () => {
  const dom = installMockDom();
  try {
    const {
      extractChatCitationsFromEvents,
      mountExploreChatCitations,
      normalizeChatCitation,
      EVENT_IDEA_CHAT_CITATIONS,
    } = await import('../assets/idea_chat_ui.js');

    const legacyMatched = normalizeChatCitation({
      raw_ref: 'arxiv:2501.01234',
      paper_key: 'arxiv:2501.01234',
      source_id: 'src-a',
      path: 'src-a/main.tex',
      start_line: 1,
      end_line: 2,
      read: true,
      status: 'matched',
    });
    assert.equal(legacyMatched.matched, true);
    assert.equal(legacyMatched.paper_ref, 'arxiv:2501.01234');

    const legacyBare = normalizeChatCitation({
      raw_ref: '',
      start_line: 3,
      end_line: 4,
      read: false,
      status: 'unread',
      reason: 'ambiguous unqualified citation across multiple session papers',
    });
    assert.ok(legacyBare);
    assert.equal(legacyBare.matched, false);
    assert.equal(legacyBare.raw, '[L3-4]');

    const extracted = extractChatCitationsFromEvents([
      {
        seq: 12,
        kind: EVENT_IDEA_CHAT_CITATIONS,
        payload: {
          since_seq: 9,
          caller: 'claude-code-cli:s-1',
          matched_count: 1,
          unread_count: 1,
          cites: [
            { raw_ref: 'arxiv:2501.01234', source_id: 'src-a', start_line: 1, end_line: 2, read: true, status: 'matched' },
            { raw_ref: 'arxiv:2502.09999', start_line: 5, end_line: 6, read: false, status: 'unread' },
          ],
        },
      },
    ], 9);
    assert.equal(extracted.length, 1);
    assert.equal(extracted[0].turn_seq, 9);
    assert.equal(extracted[0].citations.length, 2);

    const host = dom.makeNode('div');
    const opened = [];
    const ctrl = mountExploreChatCitations(host, null, { onOpen: (t) => opened.push(t) });
    ctrl.applySseEvent(EVENT_IDEA_CHAT_CITATIONS, {
      since_seq: 9,
      cites: [{ raw_ref: 'arxiv:2501.01234', source_id: 'src-a', path: 'main.tex', start_line: 1, end_line: 2, read: true, status: 'matched' }],
    });
    const chip = host.querySelector('[data-chat-cite-status="matched"]');
    assert.ok(chip, 'legacy SSE cites payload must render matched quote chip');
    assert.equal(host.textContent.toLowerCase().includes('verified'), false);
    assert.equal(dom.innerHtmlWrites, 0);
  } finally {
    dom.restore();
  }
});

test('A rejected send restores the draft without a phantom turn, including across remounts', async () => {
  const dom = installMockDom();
  try {
    const { createExploreSessionController } = await import('../assets/idea.js');
    const host = dom.makeNode('div');
    const conversationDrafts = new Map();
    const deps = {
      conversationDrafts, hasModel: true, providers: [], openSessionEvents: false,
      postExploreMessage: async () => { throw new Error('Please reconnect'); },
    };
    const view = { statement: { text: 'My idea' }, conversation: [] };
    let ctrl = createExploreSessionController(host, deps);
    ctrl.setSessionView('s-try', view);
    host.querySelector('[data-explore-view="conversation"]').click();
    const input = host.querySelector('.idea-chat-input');
    input.value = 'Check the limiting case.';
    input.dispatch('input');
    host.querySelector('form').dispatch('submit');
    await new Promise(resolve => setTimeout(resolve, 0));
    assert.match(host.textContent, /Please reconnect/);
    assert.equal(host.querySelectorAll('[data-chat-role="user"]').length, 0);
    assert.equal(host.querySelector('.idea-chat-input').value, input.value);
    assert.equal(host.querySelector('.idea-chat-send-btn').disabled, false);
    ctrl.destroy();
    ctrl = createExploreSessionController(host, deps);
    ctrl.setSessionView('s-other', view);
    host.querySelector('[data-explore-view="conversation"]').click();
    assert.equal(host.querySelector('.idea-chat-input').value, '');
    ctrl.setSessionView('s-try', view);
    assert.equal(host.querySelector('.idea-chat-input').value, input.value);
    ctrl.destroy();
  } finally { dom.restore(); }
});

test('Explore finishes a turn while in the workflow tab and keeps a second draft', async () => {
  const dom = installMockDom();
  try {
    const { createExploreSessionController } = await import('../assets/idea.js');
    const host = dom.makeNode('div');
    let stream;
    const view = { statement: { text: 'Test' }, conversation: [] };
    const ctrl = createExploreSessionController(host, {
      hasModel: true, providers: [],
      openSessionEvents: (_id, handlers) => {
        stream = handlers;
        return { close: () => { stream = null; } };
      },
      getExploreHandoffs: async () => null,
      getExploreSession: async () => ({ running: false, idea: { ...view, conversation: [
        { role: 'user', text: 'Show me', seq: 5 }, { role: 'assistant', text: 'A result', seq: 9 },
      ] } }),
      postExploreMessage: async () => ({ accepted: true }),
    });
    ctrl.setSessionView('s-test', view);
    host.querySelector('[data-explore-view="conversation"]').click();
    host.querySelector('.idea-chat-input').value = 'Show me';
    host.querySelector('form').dispatch('submit');
    await Promise.resolve();
    const field = host.querySelector('.idea-chat-input');
    field.value = 'Next question';
    field.dispatch('input');
    host.querySelector('[data-explore-view="explore"]').click();
    assert.ok(stream);
    stream.turn_complete();
    await new Promise(resolve => setTimeout(resolve, 0));
    host.querySelector('[data-explore-view="conversation"]').click();
    assert.match(host.textContent, /A result/);
    assert.equal(host.querySelector('.idea-chat-input').value, 'Next question');
    assert.equal(host.querySelector('.idea-chat-send-btn').disabled, false);
    ctrl.destroy();
  } finally { dom.restore(); }
});

test('Explore links repeated citations to the matching turn only', async () => {
  const dom = installMockDom();
  try {
    const { renderExploreConversationView } = await import('../assets/idea_actions.js');
    const host = dom.makeNode('div');
    const cite = { paper_ref: 'src-a', source_id: 'src-a', path: 'body.tex', start_line: 1, end_line: 2 };
    renderExploreConversationView(host, {
      messages: [2, 8].flatMap(seq => [
        { role: 'user', text: 'Read it', seq }, { role: 'assistant', text: 'See [src-a: L1-2].', seq: seq + 3 },
      ]),
      chatCitations: [
        { turn_seq: 2, citations: [{ ...cite, matched: false, status: 'unread' }] },
        { turn_seq: 8, citations: [{ ...cite, matched: true, status: 'matched' }] },
      ],
    });
    const answers = host.querySelectorAll('[data-chat-role="assistant"]');
    assert.equal(answers[0].querySelector('.idea-chat-inline-matched'), null);
    assert.ok(answers[1].querySelector('.idea-chat-inline-matched'));
  } finally { dom.restore(); }
});

test('QA-46: Explore | Conversation toggle renders messages, links citations, handles SSE, and submits messages', async () => {
  const dom = installMockDom();
  try {
    const { createExploreSessionController } = await import('../assets/idea.js');
    const host = dom.makeNode('div');
    const sent = [];
    const opened = [];
    const ctrl = createExploreSessionController(host, {
      hasModel: true,
      providers: [],
      modelChoice: { provider: 'openai', model: 'gpt-5', effort: 'high' },
      openSessionEvents: false,
      onOpenSource: (target) => opened.push(target),
      postExploreMessage: async (sid, payload) => {
        sent.push({ sid, payload });
        return { ok: true, reply: 'Read lines [arxiv:2501.01234: L1-2].' };
      },
    });

    ctrl.setSessionView('s-chat', {
      statement: { rev: 1, text: 'Explore chat test.' },
      run_bar: { state: 'done' },
      conversation: [
        { role: 'user', text: 'Check Paper A' },
        { role: 'assistant', text: 'Paper A proves the scaling [arxiv:2501.01234: L1-2].' },
      ],
      chat_citations: [
        {
          turn_seq: 5,
          citations: [
            { raw: '[arxiv:2501.01234: L1-2]', paper_ref: 'arxiv:2501.01234', paper_key: 'arxiv:2501.01234', source_id: 'src-a', path: 'main.tex', start_line: 1, end_line: 2, matched: true, status: 'matched' },
          ],
        },
      ],
      candidates: [],
      where_i_looked: {},
      map: { nodes: [], edges: [], legend: [] },
      directions: [],
    }, true);

    const convTab = host.querySelector('[data-explore-view="conversation"]');
    assert.ok(convTab, 'Conversation tab must exist');
    convTab.click();

    assert.ok(host.querySelector('[data-idea-section="conversation"]'), 'Conversation panel must mount');
    const inlineBtn = host.querySelector('.idea-chat-inline-matched');
    assert.ok(inlineBtn, 'Inline citation button must be linked');
    inlineBtn.click();
    assert.equal(opened.length, 1);
    assert.equal(opened[0].source_id, 'src-a');

    // Live SSE citation update adds an unread warning chip.
    ctrl.handleSseEvent('idea.chat_citations', {
      turn_seq: 7,
      citations: [
        { raw: '[arxiv:9999.00001: L4-5]', paper_ref: 'arxiv:9999.00001', start_line: 4, end_line: 5, matched: false, status: 'unread' },
      ],
    });
    assert.ok(host.querySelector('[data-chat-cite-status="unread"]'), 'Live SSE must render unread warning');

    // Submit message through inline composer with selected modelPayload.
    const input = host.querySelector('[data-idea-chat-input="true"]');
    input.value = 'Compare Paper A and Paper B';
    input.dispatch('input');
    const form = host.querySelector('form');
    form.dispatch('submit');
    await new Promise((r) => setTimeout(r, 0));

    assert.equal(sent.length, 1);
    assert.equal(sent[0].sid, 's-chat');
    assert.equal(sent[0].payload.prompt, 'Compare Paper A and Paper B');
    assert.equal(sent[0].payload.provider, 'openai');
    assert.equal(sent[0].payload.model, 'gpt-5');
    assert.equal(sent[0].payload.reasoning_effort, 'high');
    assert.equal(dom.innerHtmlWrites, 0);
    ctrl.destroy();
  } finally {
    dom.restore();
  }
});

test('QA-51 & QA-59: Write-up/Export Blob buttons, Cited-Since/Round2/More, and Attach PDF work', async () => {
  const dom = installMockDom();
  try {
    const { createExploreSessionController } = await import('../assets/idea.js');
    const host = dom.makeNode('div');
    const ops = [];
    const fetchedUrls = [];
    const blobs = [];
    const ctrl = createExploreSessionController(host, {
      hasModel: true,
      providers: [],
      openSessionEvents: false,
      postIdeaOp: async (_sid, op, payload) => { ops.push({ op, payload }); return { ok: true }; },
      fetchFn: async (url) => {
        fetchedUrls.push(url);
        return {
          ok: true,
          status: 200,
          headers: new Map([['content-type', 'application/json'], ['content-disposition', 'attachment; filename="s-ops-explore.json"']]),
          text: async () => '{"ok":true}',
        };
      },
      urlApi: { createObjectURL: (b) => { blobs.push(b); return 'blob:test-1'; }, revokeObjectURL: () => {} },
      scheduleRevoke: (fn) => fn(),
    });

    ctrl.setSessionView('s-ops', {
      statement: { rev: 1, text: 'Check citation network and PDF upload.' },
      run_bar: { state: 'done' },
      candidates: [{ key: 'arxiv:2501.00001', title: 'Synthetic Paper', year: 2024, read_status: 'unavailable' }],
      papers: [{ key: 'arxiv:2501.00001', status: 'unavailable' }],
      where_i_looked: {
        providers: [],
        queries: [],
        round2: {
          eligible: true,
          status: 'idle',
          thin_statements: [{ target_kind: 'node', target_id: 'k-1', label: 'Thin', summary: 'Needs more support' }],
        },
      },
      map: { nodes: [], edges: [], legend: [] },
      directions: [],
    }, true);

    assert.ok(host.querySelector('[data-testid="writeup-btn-bar"]'), 'Write-up bar must mount');
    const jsonBtn = host.querySelector('[data-action="export-idea-json"]');
    const bibBtn = host.querySelector('[data-action="export-idea-bib"]');
    assert.ok(jsonBtn && bibBtn, 'Export JSON and BibTeX buttons must mount');
    jsonBtn.click();
    bibBtn.click();
    await new Promise((r) => setTimeout(r, 0));
    assert.ok(fetchedUrls.some((u) => u.includes('/idea/export?format=json')));
    assert.ok(fetchedUrls.some((u) => u.includes('/idea/export?format=bib')));

    host.querySelector('[data-action="cited-since"]').click();
    host.querySelector('[data-action="run-round2"]').click();
    host.querySelector('[data-action="search-more-node"]').click();
    await new Promise((r) => setTimeout(r, 0));
    assert.deepEqual(ops.map((x) => x.op), ['cited-since', 'round2', 'more']);
    assert.equal(ops[2].payload.node_id, 'k-1');

    // QA-59: clicking Attach PDF triggers hidden file input and posts base64 payload to `read`.
    const attachBtn = host.querySelector('[data-action="attach-pdf"]');
    assert.ok(attachBtn, 'Attach PDF button must appear on unavailable paper');
    attachBtn.click();
    const fileInput = host.querySelector('[data-idea-attach-input="true"]');
    assert.ok(fileInput && fileInput.accept === '.pdf,.tex' && fileInput.clicked === 1);
    fileInput.files = [{ name: 'local.tex', arrayBuffer: async () => new TextEncoder().encode('\\section{Hi}').buffer }];
    fileInput.dispatch('change');
    await new Promise((r) => setTimeout(r, 0));
    const readCall = ops.find((x) => x.op === 'read');
    assert.ok(readCall, 'Attach PDF change must post to idea/read');
    assert.equal(readCall.payload.attach_pdf.paper_key, 'arxiv:2501.00001');
    assert.equal(readCall.payload.attach_pdf.file_name, 'local.tex');
    assert.equal(readCall.payload.attach_pdf.bytes_base64, Buffer.from('\\section{Hi}').toString('base64'));
    assert.equal(dom.innerHtmlWrites, 0);
    ctrl.destroy();
  } finally {
    dom.restore();
  }
});

test('QA-58 & 3-17.5: loading message avoids flash, strips LaTeX wrapper, renders math via KaTeX without innerHTML', async () => {
  const dom = installMockDom();
  try {
    const { renderExploreSession } = await import('../assets/idea.js');
    const { stripOuterLatexWrapper } = await import('../assets/idea_actions.js');
    const host = dom.makeNode('div');

    // Loading flash fix: while busy with no statement yet, display Loading message without flashing fallback.
    renderExploreSession(host, { busy: true, hasModel: false, view: null });
    assert.equal(host.querySelector('.idea-loading-note').textContent, 'Loading idea statement…');
    assert.equal(host.querySelector('.idea-verbatim-text'), null);
    assert.equal(host.querySelector('[data-idea-section="idea-card"]').textContent.includes('No idea statement recorded.'), false);

    // Strip outer wrapper and render inline math via KaTeX DOM render().
    const wrapped = '\\begin{conjecture}[Spectral flow]\\label{conj:1}\nFor $d = 2$, $b_n \\sim \\alpha n$.\n\\end{conjecture}';
    assert.equal(stripOuterLatexWrapper(wrapped), 'For $d = 2$, $b_n \\sim \\alpha n$.');
    // Math environments and repeated same-named sibling environments must NOT be stripped.
    assert.equal(stripOuterLatexWrapper('\\begin{equation}E=mc^2\\end{equation}'), '\\begin{equation}E=mc^2\\end{equation}');
    const sibling = '\\begin{remark}A.\\end{remark} Then \\begin{remark}B.\\end{remark}';
    assert.equal(stripOuterLatexWrapper(sibling), sibling);

    const renderedTex = [];
    const fakeKatex = {
      render(tex, el) {
        renderedTex.push(tex);
        const span = document.createElement('span');
        span.className = 'katex';
        span.textContent = tex;
        el.replaceChildren(span);
      },
    };
    renderExploreSession(
      host,
      { busy: false, hasModel: false, view: { statement: { rev: 1, text: wrapped }, candidates: [], where_i_looked: {}, map: { nodes: [], edges: [], legend: [] }, directions: [] } },
      { katex: fakeKatex },
    );
    const ideaText = host.querySelector('.idea-verbatim-text').textContent;
    assert.equal(ideaText.includes('\\begin{conjecture}'), false);
    assert.equal(ideaText.includes('\\label{conj:1}'), false);
    assert.deepEqual(renderedTex, ['d = 2', 'b_n \\sim \\alpha n']);
    assert.equal(dom.innerHtmlWrites, 0);

    // Static source audit: zero innerHTML in touched Explore JS files.
    for (const file of ['idea.js', 'idea_actions.js', 'idea_chat_ui.js', 'idea_search.js']) {
      const src = fs.readFileSync(path.join(ASSETS_DIR, file), 'utf8');
      assert.equal(/\.innerHTML\b|outerHTML\b|insertAdjacentHTML\b/.test(src), false, `${file} must never use innerHTML`);
    }
  } finally {
    dom.restore();
  }
});
