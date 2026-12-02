import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { createSolveLegend } from '../assets/solve_badges.js';
import { createSolveWhyPopover } from '../assets/solve_why.js';
import { createSolveWorkspace, mapRunStateToBarProps } from '../assets/solve_steps.js';
import { renderSolveArtifacts, mountSolveArtifactsSection } from '../assets/solve_artifacts.js';
import { formatCriterionLabel } from '../assets/solve_state_roles.js';
import { formatRunStateLabel, renderRunBar } from '../assets/run_bar.js';
import { createSolveExprsView } from '../assets/solve_exprs.js';
import { mountFormulaTranscriptionPanel } from '../assets/formula_transcription.js';
import { renderIdeaSetupCard } from '../assets/idea_setup.js';
import { renderExploreSession } from '../assets/idea.js';
import { renderIdeaMapSection } from '../assets/idea_map.js';
import { linkExploreChatCitations } from '../assets/idea_chat_ui.js';
import { selectRunBarModel } from '../assets/idea_state.js';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ASSETS_DIR = path.resolve(__dirname, '../assets');
const SRC_DIR = path.resolve(__dirname, '../src');

function makeMockDoc() {
  class MockNode {
    constructor(tagName) {
      this.tagName = String(tagName || '').toUpperCase();
      this.nodeType = 1;
      this.children = [];
      this.attrs = new Map();
      this.listeners = new Map();
      this.style = {};
      this.dataset = {};
      this.parentNode = null;
      this.hidden = false;
      this.disabled = false;
      this.checked = false;
      this.open = false;
      this.value = '';
      this.type = '';
      this.placeholder = '';
      this.title = '';
      this._text = '';
      this.ownerDocument = doc;
      this.classList = {
        add: (...names) => {
          const cur = new Set(String(this.className || '').split(/\s+/).filter(Boolean));
          for (const n of names) if (n) cur.add(n);
          this.className = [...cur].join(' ');
        },
        remove: (...names) => {
          const cur = new Set(String(this.className || '').split(/\s+/).filter(Boolean));
          for (const n of names) cur.delete(n);
          this.className = [...cur].join(' ');
        },
        contains: (n) => String(this.className || '').split(/\s+/).includes(n),
        toggle: (n, force) => {
          const has = this.classList.contains(n);
          const next = force === undefined ? !has : Boolean(force);
          if (next) this.classList.add(n); else this.classList.remove(n);
          return next;
        },
      };
    }
    get className() { return this.attrs.get('class') || ''; }
    set className(v) { this.attrs.set('class', String(v || '')); }
    get id() { return this.attrs.get('id') || ''; }
    set id(v) { this.attrs.set('id', String(v || '')); }
    get firstChild() { return this.children[0] || null; }
    get textContent() {
      if (this.children.length === 0) return this._text;
      return this._text + this.children.map((c) => c.textContent).join('');
    }
    set textContent(v) {
      this.children = [];
      this._text = String(v ?? '');
    }
    setAttribute(k, v) {
      const key = String(k);
      const val = String(v);
      this.attrs.set(key, val);
      if (key === 'open') this.open = true;
      if (key === 'type') this.type = val;
      if (key === 'title') this.title = val;
    }
    getAttribute(k) { return this.attrs.has(k) ? this.attrs.get(k) : null; }
    removeAttribute(k) {
      this.attrs.delete(k);
      if (k === 'open') this.open = false;
    }
    appendChild(child) {
      if (child == null) return child;
      if (typeof child === 'string') child = doc.createTextNode(child);
      if (child.parentNode) child.parentNode.removeChild(child);
      child.parentNode = this;
      this.children.push(child);
      return child;
    }
    append(...nodes) { for (const n of nodes) this.appendChild(n); }
    removeChild(child) {
      const i = this.children.indexOf(child);
      if (i >= 0) { this.children.splice(i, 1); child.parentNode = null; }
      return child;
    }
    remove() { if (this.parentNode) this.parentNode.removeChild(this); }
    replaceChildren(...nodes) {
      for (const c of this.children) c.parentNode = null;
      this.children = [];
      this._text = '';
      for (const n of nodes) this.appendChild(n);
    }
    addEventListener(ev, fn) {
      if (!this.listeners.has(ev)) this.listeners.set(ev, []);
      this.listeners.get(ev).push(fn);
    }
    removeEventListener(ev, fn) {
      const list = this.listeners.get(ev);
      if (!list) return;
      const i = list.indexOf(fn);
      if (i >= 0) list.splice(i, 1);
    }
    dispatchEvent(ev) {
      const list = this.listeners.get(ev.type) || [];
      for (const fn of [...list]) fn(ev);
    }
    click() {
      if (this.disabled) return;
      this.dispatchEvent({ type: 'click', target: this, currentTarget: this, preventDefault() {} });
    }
    focus() { doc.activeElement = this; }
    matches(sel) {
      if (sel.startsWith('#')) return this.id === sel.slice(1);
      if (sel.startsWith('.')) return this.classList.contains(sel.slice(1));
      const attrMatch = /^([a-z0-9_-]*)\[([a-z0-9_-]+)(?:="([^"]*)")?\]$/i.exec(sel);
      if (attrMatch) {
        const [, tag, attr, val] = attrMatch;
        if (tag && this.tagName !== tag.toUpperCase()) return false;
        const got = this.getAttribute(attr);
        return val === undefined ? got !== null : got === val;
      }
      return this.tagName === sel.toUpperCase();
    }
    querySelectorAll(sel) {
      const out = [];
      const parts = sel.split(',').map((s) => s.trim()).filter(Boolean);
      const walk = (n) => {
        for (const c of n.children) {
          if (c.nodeType === 1 && parts.some((p) => c.matches(p))) out.push(c);
          if (c.children?.length) walk(c);
        }
      };
      walk(this);
      return out;
    }
    querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  }
  const doc = {
    activeElement: null,
    body: null,
    createElement(tag) { return new MockNode(tag); },
    createElementNS(_ns, tag) { return new MockNode(tag); },
    createTextNode(text) {
      const t = new MockNode('#text');
      t.nodeType = 3;
      t._text = String(text ?? '');
      return t;
    },
    getElementById(id) { return doc.body ? doc.body.querySelector(`#${id}`) : null; },
    querySelector(sel) { return doc.body ? doc.body.querySelector(sel) : null; },
    querySelectorAll(sel) { return doc.body ? doc.body.querySelectorAll(sel) : []; },
  };
  doc.body = new MockNode('body');
  return doc;
}

function withMockDoc(fn) {
  const prev = globalThis.document;
  const doc = makeMockDoc();
  globalThis.document = doc;
  try { return fn(doc); } finally { globalThis.document = prev; }
}

test('Pkg5C-1: Solve badge legend collapses behind closed ? Legend <details> with accessible name "Badge legend"', () => {
  withMockDoc((doc) => {
    const el = createSolveLegend([], [{ entry_id: 'e-1', badge: { own: 'checked_numerically', effective: 'checked_numerically' } }], { document: doc });
    assert.equal(el.tagName, 'DETAILS', 'legend must be wrapped in a <details> disclosure');
    assert.equal(el.open, false, 'legend <details> must be closed by default');
    assert.equal(el.getAttribute('open'), null, 'legend <details> must not have open attribute');
    const summary = el.querySelector('summary');
    assert.ok(summary, 'legend must have a <summary> toggle');
    assert.equal(summary.textContent.trim(), '? Legend');
    assert.equal(summary.getAttribute('aria-label'), 'Badge legend');
    assert.ok(el.querySelector('[data-testid="solve-legend"]'), 'inner legend box must remain present');
    const whyCss = fs.readFileSync(path.join(ASSETS_DIR, 'solve_why.css'), 'utf8');
    assert.ok(whyCss.includes('.solve-legend-disclosure'), 'solve_why.css must style .solve-legend-disclosure');
    assert.ok(whyCss.includes('.solve-legend-summary'), 'solve_why.css must style .solve-legend-summary');
  });
});

test('Pkg5C-2: Solve "Why?" exposes Save Finding action that promotes the step into Projects -> Findings', () => {
  withMockDoc((doc) => {
    const host = doc.createElement('div');
    const promoted = [];
    const step = {
      entry_id: 'e-3',
      entry_type: 'derivation',
      summary: 'Contour integral equals 2 pi i',
      details: 'Residue at z=0.',
      badge: { own: 'verified', effective: 'verified', label: 'Verified' },
    };
    createSolveWhyPopover(host, {
      document: doc,
      sessionId: 'sess-solve-1',
      step,
      view: { steps: [step], checks: [], receipts: [], handles: [] },
      onSaveFinding: (s) => promoted.push(s),
    });
    const saveBtn = host.querySelector('[data-why-action="save_finding"]');
    assert.ok(saveBtn, 'Why? actions bar must include Save Finding button');
    assert.equal(saveBtn.textContent.trim(), 'Save Finding');
    assert.equal(saveBtn.disabled, false);
    saveBtn.click();
    assert.equal(promoted.length, 1);
    assert.equal(promoted[0].entry_id, 'e-3');

    // Workspace fallback invokes globalThis.__reSearchPromoteStep when no callback passed.
    const prevPromote = globalThis.__reSearchPromoteStep;
    const calls = [];
    globalThis.__reSearchPromoteStep = (sid, s, pid) => calls.push({ sid, entry_id: s.entry_id, pid });
    try {
      const wsHost = doc.createElement('div');
      const ws = createSolveWorkspace(wsHost, { steps: [step], checks: [], receipts: [], handles: [], graph: { nodes: [], edges: [], legend: [] } }, {
        document: doc,
        sessionId: 'sess-solve-2',
      });
      ws.openWhy('e-3');
      const wsBtn = wsHost.querySelector('[data-why-action="save_finding"]');
      assert.ok(wsBtn, 'Workspace Why? must include Save Finding');
      wsBtn.click();
      assert.deepEqual(calls, [{ sid: 'sess-solve-2', entry_id: 'e-3', pid: null }]);
    } finally {
      globalThis.__reSearchPromoteStep = prevPromote;
    }

    const projectsSrc = fs.readFileSync(path.join(ASSETS_DIR, 'projects.js'), 'utf8');
    assert.ok(projectsSrc.includes('__reSearchPromoteStep'), 'projects.js must expose __reSearchPromoteStep entry point');
    assert.ok(projectsSrc.includes('getActiveProjectId'), 'projects.js promoteProjectStep must fall back to active project');
  });
});

test('Pkg5C-3: Why? header spacing, styled controls across Solve & write-up, and token-only Artifacts CSS', () => {
  withMockDoc((doc) => {
    const host = doc.createElement('div');
    const step = {
      entry_id: 'e-1',
      entry_type: 'derivation',
      summary: 'First step',
      badge: { own: 'checked_numerically', effective: 'checked_numerically', label: 'Numerically checked' },
      claims: [],
    };
    createSolveWhyPopover(host, {
      document: doc,
      sessionId: 'sess-1',
      step,
      view: { steps: [step], checks: [], receipts: [], handles: [] },
    });
    const titleWrap = host.querySelector('.solve-why-title-wrap');
    assert.ok(titleWrap, 'Why? header must have .solve-why-title-wrap');
    assert.equal(titleWrap.textContent.trim(), 'e-1 · derivation');
    assert.ok(!titleWrap.textContent.includes('e-1derivation'));

    for (const btn of host.querySelectorAll('button')) {
      if (btn.classList.contains('solve-step-link')) continue;
      assert.ok(btn.classList.contains('pill-btn'), `Why? button "${btn.textContent}" must use shared .pill-btn class`);
      assert.ok(btn.textContent.trim() || btn.getAttribute('aria-label'), 'Why? button must have accessible name');
    }

    // Open Attach source & Add check forms and verify inputs/selects/textareas use shared classes + aria-labels.
    host.querySelector('[data-why-action="attach_source"]').click();
    for (const inp of host.querySelectorAll('input, textarea')) {
      assert.ok(inp.classList.contains('text-input'), `Attach source field ${inp.getAttribute('name')} must use .text-input`);
      assert.ok(inp.getAttribute('aria-label'), `Attach source field ${inp.getAttribute('name')} must have aria-label`);
    }
    host.querySelector('[data-why-action="add_check"]').click();
    const sel = host.querySelector('select');
    assert.ok(sel?.classList.contains('compact-select'), 'Add check select must use .compact-select');
    assert.ok(sel?.getAttribute('aria-label'), 'Add check select must have aria-label');

    // Other Solve controls: Artifacts download button, Exprs search, Formula transcription button.
    const artHost = doc.createElement('div');
    renderSolveArtifacts(artHost, [{ artifact_id: 'a-1', name: 'plot.csv', mime: 'text/csv', bytes: 12 }], { document: doc, sessionId: 's1' });
    const dlBtn = artHost.querySelector('.solve-artifact-download');
    assert.ok(dlBtn?.classList.contains('pill-btn'), 'Artifacts download button must use .pill-btn');

    const exprHost = doc.createElement('div');
    createSolveExprsView(exprHost, [], { document: doc });
    const exprSearch = exprHost.querySelector('.solve-exprs-search');
    assert.ok(exprSearch?.classList.contains('text-input'), 'Expressions search input must use .text-input');
    assert.ok(exprSearch?.getAttribute('aria-label'), 'Expressions search input must have aria-label');

    const ftHost = doc.createElement('div');
    mountFormulaTranscriptionPanel(ftHost, { document: doc, sessionId: 's1', sourceId: 'src-1' });
    const ftBtn = ftHost.querySelector('.formula-transcription-btn');
    assert.ok(ftBtn?.classList.contains('pill-btn'), 'Formula transcription button must use .pill-btn');

    // CSS checks: solve_why.css registered & imported; write-up controls + custom checkboxes styled; no undefined --surface-* tokens in solve.css.
    const solveCss = fs.readFileSync(path.join(ASSETS_DIR, 'solve.css'), 'utf8');
    const whyCss = fs.readFileSync(path.join(ASSETS_DIR, 'solve_why.css'), 'utf8');
    const driverRs = fs.readFileSync(path.join(SRC_DIR, 'mode_driver_solve.rs'), 'utf8');
    assert.ok(driverRs.includes('/assets/solve_why.css'), 'mode_driver_solve.rs must register /assets/solve_why.css');
    assert.ok(solveCss.includes("/assets/solve_why.css"), 'solve.css must import /assets/solve_why.css');
    assert.equal(solveCss.includes('--surface-'), false, 'solve.css must not reference undefined --surface-* tokens');
    assert.ok(solveCss.includes('appearance: none'), 'solve.css must style checkboxes/selects without raw browser defaults');
    assert.ok(whyCss.includes('.solve-why-title-wrap'), 'solve_why.css must style .solve-why-title-wrap');
  });
});

test('Pkg5C-4: Solve Artifacts tab shows plain empty-state message when empty while standalone section hides', () => {
  withMockDoc((doc) => {
    const tabPanel = doc.createElement('div');
    tabPanel.setAttribute('role', 'tabpanel');
    tabPanel.setAttribute('data-active-tab', 'artifacts');
    renderSolveArtifacts(tabPanel, { artifacts: [] }, { document: doc });
    assert.equal(tabPanel.hidden, false, 'Artifacts tab panel must stay visible when empty');
    const emptyMsg = tabPanel.querySelector('[data-testid="solve-artifacts-empty"]');
    assert.ok(emptyMsg, 'Artifacts tab must show empty-state message');
    assert.match(emptyMsg.textContent, /No artifacts/i);

    const slot = doc.createElement('div');
    const mounted = mountSolveArtifactsSection(slot, { artifacts: [] }, { document: doc });
    assert.equal(mounted.section.hidden, true, 'Standalone artifacts section remains hidden when empty');
  });
});

test('Pkg5C-5: Plain wording hides criterion ids, event names, and max_turns in Solve and Explore', () => {
  withMockDoc((doc) => {
    const forbidden = [
      'final_different_model_review',
      'solve.done',
      'proof.entry',
      'max_turns',
    ];
    // RunBar sanitizes internal reasons.
    for (const raw of ['max_turns', 'reached max_turns (16)', 'solve.done', 'proof.entry', 'final_different_model_review', 'stopped_at_cap', 'end_turn']) {
      const pausedLabel = formatRunStateLabel({ state: 'paused', reason: raw });
      const failedLabel = formatRunStateLabel({ state: 'failed', reason: raw });
      for (const word of forbidden) {
        assert.ok(!pausedLabel.includes(word), `paused label leaked ${word}: ${pausedLabel}`);
        assert.ok(!failedLabel.includes(word), `failed label leaked ${word}: ${failedLabel}`);
      }
      assert.ok(!pausedLabel.includes('stopped_at_cap') && !pausedLabel.includes('end_turn'), `leaked raw reason: ${pausedLabel}`);
    }
    const barEl = renderRunBar({ state: 'done_open_items', reason: 'max_turns', detail: 'solve.done', openItems: ['final_different_model_review'] });
    assert.ok(!barEl.textContent.includes('max_turns'));
    assert.ok(!barEl.textContent.includes('solve.done'));
    assert.ok(!barEl.textContent.includes('final_different_model_review'));

    // Empty sessionId without callback disables Save Finding in Solve workspace.
    const emptyWsHost = doc.createElement('div');
    const emptyStep = { entry_id: 'e-9', entry_type: 'derivation', summary: 'No session', badge: { own: 'unchecked', effective: 'unchecked' } };
    const emptyWs = createSolveWorkspace(emptyWsHost, { steps: [emptyStep], checks: [], receipts: [], handles: [], graph: { nodes: [], edges: [], legend: [] } }, { document: doc });
    emptyWs.openWhy('e-9');
    assert.equal(emptyWsHost.querySelector('[data-why-action="save_finding"]')?.disabled, true);

    // Solve formatCriterionLabel never falls back to raw criterion.id.
    const unknownCrit = formatCriterionLabel({ id: 'final_different_model_review', kind: 'custom_unknown_kind', params: {} });
    assert.ok(!unknownCrit.includes('final_different_model_review'));

    // Why? formats snake_case entry_type, check names, and placeholders cleanly.
    const whyHost = doc.createElement('div');
    createSolveWhyPopover(whyHost, {
      document: doc,
      sessionId: 's1',
      step: { entry_id: 'e-4', entry_type: 'final_answer', summary: 'Result', claim_sha256: 'c4', badge: { own: 'unchecked', effective: 'unchecked' } },
      view: {
        steps: [],
        checks: [{ check_id: 'k1', entry_id: 'e-4', claim_sha256: 'c4', name: 'identity_symbolic', outcome: 'pass', evidence: {} }],
        receipts: [],
        handles: [],
      },
    });
    assert.equal(whyHost.querySelector('.solve-why-title-wrap').textContent.trim(), 'e-4 · final answer');
    assert.equal(whyHost.querySelector('.solve-why-check-name').textContent.trim(), 'Symbolic identity');
    whyHost.querySelector('[data-why-action="attach_source"]').click();
    const srcInput = whyHost.querySelector('[name="source"]');
    assert.ok(!srcInput.placeholder.includes('library_key') && !srcInput.placeholder.includes('source_id'));

    // Explore RunBar model & Map/Sharpen UI sanitize raw snake_case identifiers.
    const rbModel = selectRunBarModel({ view: { run_bar: { state: 'paused', reason: 'max_turns' }, budget: {} } });
    assert.ok(!String(rbModel.reason || '').includes('max_turns'));

    const mapHost = doc.createElement('div');
    renderIdeaMapSection(mapHost, {
      map: {
        nodes: [{ id: 'k-1', kind: 'known_result', label: 'Spectral bound', relation_to_idea: 'other_name', papers: [] }],
        edges: [],
      },
      notes: [{ target_kind: 'node', target_id: 'k-1', action: 'not_relevant', comment: 'Different regime' }],
    }, { selectedNodeId: 'k-1' });
    const mapText = mapHost.textContent;
    assert.ok(!mapText.includes('known_result'), `Map leaked raw kind: ${mapText}`);
    assert.ok(!mapText.includes('other_name'), `Map leaked raw relation: ${mapText}`);
    assert.ok(!mapText.includes('not_relevant'), `Map leaked raw note action: ${mapText}`);
  });
});

test('Pkg5C-6: Explore controls styled with tokens, RunBar owns status, accessible names, and no clipped titles', () => {
  withMockDoc((doc) => {
    // 1. Explore setup checkboxes carry .idea-checkbox.
    const setupHost = doc.createElement('div');
    renderIdeaSetupCard(setupHost, { hasModel: false });
    const offlineBox = setupHost.querySelector('#idea-setup-offline');
    assert.ok(offlineBox?.classList.contains('idea-checkbox'), 'Offline checkbox must carry .idea-checkbox');

    // 2. Explore session: sharpen select uses .compact-select; search checkboxes use .idea-checkbox.
    const sessHost = doc.createElement('div');
    renderExploreSession(sessHost, {
      sessionId: 'exp-1',
      hasModel: true,
      view: {
        statement: { text: 'Test idea on topological bands', rev: 1 },
        preset: 'standard',
        stages: [
          { id: 'sharpen', stored_state: 'done', run_state: 'done' },
          { id: 'triage', stored_state: 'done', run_state: 'done' },
        ],
        run_bar: { state: 'done', modelCallsUsed: 2, modelCallsMax: 24 },
        budget: { preset_label: 'Standard', queries_used: 1, max_queries: 10, papers_read: 0, max_papers: 5 },
        sharpened_idea: {
          restatement: 'Topological band idea',
          subclaims: [{ id: 'sc-1', text: 'Chern number is quantized' }],
          perspectives: [{ id: 'p-1', kind: 'other_names', question: 'Equivalent terms?', queries: [{ provider: 'arxiv', q: 'chern' }] }],
          clarifying_questions: [{ id: 'cq-1', question: 'Which dimension?', options: ['2D', '3D'], answer: '2D' }],
        },
        triage: { items: [{ key: 'arxiv:2401.00001', relevance: 'core' }], reading_list: ['arxiv:2401.00001'] },
        candidates: [{ key: 'arxiv:2401.00001', title: 'Band topology', authors: ['A. Author'], year: 2024, in_library: true }],
      },
    });
    const cqSelect = sessHost.querySelector('select');
    assert.ok(cqSelect?.classList.contains('compact-select'), 'Clarifying question select must use .compact-select');
    const searchCheckboxes = sessHost.querySelectorAll('input');
    const checkboxNodes = searchCheckboxes.filter((n) => n.type === 'checkbox');
    assert.ok(checkboxNodes.length >= 4, 'Expected Explore search/reading checkboxes');
    for (const cb of checkboxNodes) {
      assert.ok(cb.classList.contains('idea-checkbox'), 'Every Explore checkbox must carry .idea-checkbox');
    }

    // 3. Inline chat citation button has explicit aria-label.
    const p = doc.createElement('p');
    linkExploreChatCitations(p, 'See [arxiv:2401.00001 L2-3].', [
      { paper_ref: 'arxiv:2401.00001', start_line: 2, end_line: 3, matched: true, quote: 'Q' },
    ], { onOpenCitation: () => {} });
    const citeBtn = p.querySelector('button');
    assert.ok(citeBtn?.getAttribute('aria-label'), 'Inline Explore chat citation button must have aria-label');

    // 4. CSS checks: idea.css styles checkboxes/triage/quote-mark/table-wrap with valid tokens only, and solve.css hides #stream-status-pill in Explore.
    const ideaCss = fs.readFileSync(path.join(ASSETS_DIR, 'idea.css'), 'utf8');
    const tokensCss = fs.readFileSync(path.join(ASSETS_DIR, 'tokens.css'), 'utf8');
    const solveCss = fs.readFileSync(path.join(ASSETS_DIR, 'solve.css'), 'utf8');
    for (const sel of ['.idea-checkbox', '.idea-triage-group', '.idea-quote-mark', '.idea-table-wrap', 'overflow-wrap: anywhere']) {
      assert.ok(ideaCss.includes(sel), `idea.css must include ${sel}`);
    }
    for (const m of ideaCss.matchAll(/var\((--[a-z0-9-]+)\b/g)) {
      assert.ok(tokensCss.includes(m[1]), `idea.css references unknown token ${m[1]}`);
    }
    assert.match(solveCss, /\[data-mode-stage="explore"\][^{]*#stream-status-pill/, 'solve.css must hide #stream-status-pill in Explore mode so RunBar owns status');
  });
});

test('N12: All 9 SolvePauseReason values and leg_cap open_items map to plain wording with zero underscores', () => {
  assert.equal(
    formatRunStateLabel({ state: 'paused', reason: 'leg_cap' }),
    'Paused: model-call limit for this leg reached',
  );
  const allPauseReasons = [
    'leg_cap',
    'budget',
    'gate_bounces',
    'verification_stuck',
    'approval_needed',
    'worker_restarted',
    'user',
    'interrupted',
    'transport_error',
  ];
  for (const reason of allPauseReasons) {
    const label = formatRunStateLabel({ state: 'paused', reason });
    assert.ok(label.startsWith('Paused: '), `expected Paused prefix for ${reason}, got: ${label}`);
    assert.doesNotMatch(label, /_/, `pause reason ${reason} leaked underscore: ${label}`);
  }
  const barProps = mapRunStateToBarProps({
    state: 'paused',
    reason: 'leg_cap',
    open_items: [{ kind: 'leg_cap', used: 17, max: 16 }],
  });
  assert.deepEqual(barProps.openItems, ['Model-call limit for this leg reached (17/16)']);
});
