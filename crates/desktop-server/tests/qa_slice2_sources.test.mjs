import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(__dirname, '../assets');
const HEX_64_RE = /\b[0-9a-f]{64}\b/i;

function moduleUrl(code) {
  return `data:text/javascript;base64,${Buffer.from(code, 'utf8').toString('base64')}`;
}

function makeNode(tag = 'div', id = '') {
  let text = '';
  const classes = new Set();
  const attrs = new Map();
  const listeners = new Map();
  const node = {
    tagName: String(tag).toUpperCase(),
    id,
    children: [],
    parentNode: null,
    dataset: {},
    style: {},
    value: '',
    title: '',
    hidden: false,
    disabled: false,
    open: false,
    type: '',
    href: '',
    download: '',
    rel: '',
    get textContent() {
      return text + this.children.map((c) => (typeof c === 'string' ? c : (c?.textContent ?? ''))).join('');
    },
    set textContent(v) { this.children = []; text = String(v ?? ''); },
    get className() { return [...classes].join(' '); },
    set className(v) {
      classes.clear();
      for (const part of String(v || '').split(/\s+/).filter(Boolean)) classes.add(part);
    },
    classList: {
      add: (...xs) => xs.forEach((x) => classes.add(x)),
      remove: (...xs) => xs.forEach((x) => classes.delete(x)),
      toggle: (x, f) => { const n = f === undefined ? !classes.has(x) : Boolean(f); n ? classes.add(x) : classes.delete(x); return n; },
      contains: (x) => classes.has(x),
    },
    setAttribute(k, v) { attrs.set(k, String(v)); if (k === 'title') this.title = String(v); if (k === 'class') this.className = v; },
    getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
    removeAttribute(k) { attrs.delete(k); },
    addEventListener(type, fn) { (listeners.has(type) ? listeners : listeners.set(type, [])).get(type).push(fn); },
    async trigger(type, ev = {}) {
      const event = { currentTarget: this, target: this, preventDefault() {}, ...ev };
      for (const fn of listeners.get(type) || []) await fn(event);
    },
    click() { this.clicked = (this.clicked || 0) + 1; return this.trigger('click'); },
    remove() {
      if (!this.parentNode) return;
      const i = this.parentNode.children.indexOf(this);
      if (i >= 0) this.parentNode.children.splice(i, 1);
      this.parentNode = null;
    },
    append(...items) {
      for (const it of items) {
        if (it && typeof it === 'object') it.parentNode = this;
        this.children.push(it);
      }
    },
    appendChild(it) { this.append(it); return it; },
    replaceChildren(...items) { this.children = []; text = ''; this.append(...items); },
    focus() { if (globalThis.document) globalThis.document.activeElement = this; },
    querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
    querySelectorAll(sel) {
      const out = [];
      const match = (el) => {
        if (!el || typeof el === 'string') return false;
        if (sel.startsWith('.')) return el.classList?.contains(sel.slice(1));
        if (sel.startsWith('#')) return el.id === sel.slice(1);
        if (sel === 'button[type="submit"]') return el.tagName === 'BUTTON' && el.type === 'submit';
        if (sel === '[type="submit"]') return el.type === 'submit';
        if (sel === '[role="tab"]') return el.getAttribute?.('role') === 'tab';
        return el.tagName === sel.toUpperCase();
      };
      const walk = (root) => {
        for (const c of root.children || []) {
          if (!c || typeof c === 'string') continue;
          if (match(c)) out.push(c);
          walk(c);
        }
      };
      walk(this);
      return out;
    },
    set innerHTML(_v) { throw new Error('innerHTML forbidden in QA slice 2 modules'); },
  };
  return node;
}

function flatten(node) {
  if (!node || typeof node === 'string') return [];
  return [node, ...(node.children || []).flatMap(flatten)];
}

test('QA-19: downloadSessionExport handles errors without navigating and downloads blobs cleanly', async (t) => {
  const prev = {
    document: globalThis.document,
    window: globalThis.window,
    fetch: globalThis.fetch,
    URL: globalThis.URL,
  };
  t.after(() => Object.assign(globalThis, prev));

  const body = makeNode('body');
  const createdAnchors = [];
  const revoked = [];
  let navigated = 0;
  globalThis.document = {
    body,
    createElement: (tag) => {
      const n = makeNode(tag);
      if (tag === 'a') createdAnchors.push(n);
      return n;
    },
    getElementById: () => null,
  };
  globalThis.window = { location: { assign: () => { navigated += 1; } } };
  globalThis.URL = {
    createObjectURL: () => 'blob:qa19-test-url',
    revokeObjectURL: (u) => revoked.push(u),
  };

  const apiStub = moduleUrl('export const getCsrfToken = () => "csrf-qa19"; export const exportUrl = (s, f) => `/api/sessions/${s}/export?format=${f}`;');
  const draftStub = moduleUrl('export const createLatexDraftStore = () => ({ rememberDraft(){}, getDraft(){}, hasRecoveredFor(){}, recoveryStatus(){}, renderRecoveryOptions(){}, restoreSelectedDraft(){}, bindDetachedDraft(){}, discardSelectedDraft(){}, deleteDraft(){}, queueRecovery(){}, receiveRecovery(){}, migrateScratchDraft(){}, showBindingOptions(){}, hasDraft(){}, syncAfterSave(){} });');
  const richStub = moduleUrl('export const renderLatexPreview = () => {};');
  const latexCode = fs.readFileSync(path.join(assetsDir, 'canvas_latex.js'), 'utf8')
    .replace("'/assets/api.js'", JSON.stringify(apiStub))
    .replace("'/assets/rich_render.js'", JSON.stringify(richStub))
    .replace("'/assets/canvas_latex_draft.js'", JSON.stringify(draftStub));
  assert.doesNotMatch(latexCode, /window\.location\.assign/, 'canvas_latex.js must not call window.location.assign');
  const { downloadSessionExport } = await import(moduleUrl(latexCode));

  // 400 JSON error notifies without navigating.
  const notes = [];
  const seenHeaders = [];
  globalThis.fetch = async (_url, init) => {
    seenHeaders.push(init.headers);
    return {
      ok: false,
      status: 400,
      async text() { return JSON.stringify({ error: 'Session has no recorded turns to export yet.' }); },
    };
  };
  const errOk = await downloadSessionExport('/api/sessions/s-1/export?format=tex', 's-1-report.tex', (m) => notes.push(m));
  assert.equal(errOk, false);
  assert.equal(navigated, 0);
  assert.equal(seenHeaders[0]['X-ReSearch-Token'], 'csrf-qa19');
  assert.deepEqual(notes, ['Session has no recorded turns to export yet.']);

  // 200 OK downloads via Blob anchor and revokes object URL cleanly.
  globalThis.fetch = async () => ({
    ok: true,
    status: 200,
    headers: { get: (k) => (k.toLowerCase() === 'content-disposition' ? 'attachment; filename="s-1-report.tex"' : null) },
    async blob() { return new Blob(['\\documentclass{article}'], { type: 'application/x-tex' }); },
  });
  const okRes = await downloadSessionExport('/api/sessions/s-1/export?format=tex', 'fallback.tex', (m) => notes.push(m));
  assert.equal(okRes, true);
  assert.equal(navigated, 0);
  assert.equal(createdAnchors.length, 1);
  assert.equal(createdAnchors[0].download, 's-1-report.tex');
  assert.equal(createdAnchors[0].clicked, 1);
  assert.deepEqual(revoked, ['blob:qa19-test-url']);

  // Explain export buttons in canvas_sources.js delegate to downloadSessionExport (zero window.location.assign).
  const sourcesSrc = fs.readFileSync(path.join(assetsDir, 'canvas_sources.js'), 'utf8');
  assert.doesNotMatch(sourcesSrc, /window\.location\.assign/, 'canvas_sources.js must not call window.location.assign');
  assert.match(sourcesSrc, /downloadSessionExport/, 'canvas_sources.js must use downloadSessionExport');
});

test('QA-20: library_send_back sets accessible path input and sends fallback_sources + target alongside paper_keys/paper_key', async (t) => {
  const prevDoc = globalThis.document;
  t.after(() => { globalThis.document = prevDoc; });
  globalThis.document = { createElement: (tag) => makeNode(tag) };

  const { mountPaperSendBackActions } = await import(pathToFileURL(path.join(assetsDir, 'library_send_back.js')).href);
  const calls = [];
  const slot = makeNode('div');
  const projectPaper = {
    key: 'arxiv:2501.00042',
    version: 'v2',
    ids: { arxiv: '2501.00042' },
    title: 'Synthetic Oscillator Bounds',
    citekey: 'synth2025',
    url: 'https://arxiv.org/abs/2501.00042v2',
    bibtex: '@article{synth2025,\n  title={Synthetic Oscillator Bounds}\n}',
    fallback_source: {
      paper_key: 'arxiv:2501.00042',
      title: 'Synthetic Oscillator Bounds',
      arxiv_id: '2501.00042v2',
      url: 'https://arxiv.org/abs/2501.00042v2',
      bibtex: '@article{synth2025,\n  title={Synthetic Oscillator Bounds}\n}',
    },
  };
  const mounted = mountPaperSendBackActions(slot, projectPaper, {
    postJson: async (endpoint, body) => {
      calls.push({ endpoint, body });
      if (endpoint.endsWith('/bibtex')) return { ok: true, written: false, count: 1, citekeys: ['synth2025'] };
      return { ok: true, mode: 'deep_link', target: 'arXiv:2501.00042v2', deep_link: 'kandinsky://capture-paper?target=arXiv%3A2501.00042v2' };
    },
  });

  const pathInput = mounted.exportCtrl.querySelector('.send-back-path-input');
  assert.ok(pathInput.getAttribute('aria-label')?.trim().length > 0, 'send-back-path-input must have aria-label');
  assert.ok(parseInt(pathInput.style.minHeight, 10) >= 28, 'send-back-path-input minHeight must be >= 28px');

  await mounted.exportCtrl.querySelector('.send-back-export-btn').click();
  await mounted.exportCtrl.querySelector('.send-back-confirm-export').click();
  assert.equal(calls.length, 1);
  assert.deepEqual(calls[0].body.paper_keys, ['arxiv:2501.00042']);
  assert.equal(calls[0].body.fallback_sources.length, 1);
  assert.equal(calls[0].body.fallback_sources[0].paper_key, 'arxiv:2501.00042');
  assert.equal(calls[0].body.fallback_sources[0].arxiv_id, '2501.00042v2');

  await mounted.kandinskyCtrl.querySelector('.send-back-kandinsky-btn').click();
  assert.equal(calls.length, 2);
  assert.equal(calls[1].body.paper_key, 'arxiv:2501.00042');
  assert.equal(calls[1].body.target, 'arXiv:2501.00042v2');
  assert.equal(calls[1].body.title, 'Synthetic Oscillator Bounds');
  assert.equal(calls[1].body.user_initiated, true);

  // HTTPS-only project paper without arXiv/DOI still enables Send to Kandinsky.
  const httpsSlot = makeNode('div');
  const httpsMounted = mountPaperSendBackActions(httpsSlot, {
    key: '',
    ids: {},
    title: 'Web Reference Paper',
    url: 'https://example.org/papers/web-ref',
  }, { postJson: async (_ep, body) => ({ ok: true, target: body.target, deep_link: `kandinsky://capture-paper?target=${encodeURIComponent(body.target)}` }) });
  assert.equal(httpsMounted.kandinskyCtrl.querySelector('.send-back-kandinsky-btn').disabled, false);
});

test('QA-21 & QA-24: non-ingested literature hits save without source_id/session_id and SHA-256 digests are truncated', async (t) => {
  const prevDoc = globalThis.document;
  t.after(() => {
    globalThis.document = prevDoc;
    delete globalThis.qaSlice2Mock;
  });

  const byId = new Map([
    ['used-sources-list', makeNode('div', 'used-sources-list')],
    ['sources-list', makeNode('div', 'sources-list')],
    ['paper-passage-form', makeNode('form', 'paper-passage-form')],
    ['paper-passage-query', makeNode('input', 'paper-passage-query')],
    ['paper-passage-status', makeNode('div', 'paper-passage-status')],
    ['paper-passage-results', makeNode('div', 'paper-passage-results')],
    ['literature-search-form', makeNode('form', 'literature-search-form')],
    ['lit-source-select', makeNode('select', 'lit-source-select')],
    ['lit-query-input', makeNode('input', 'lit-query-input')],
    ['literature-results', makeNode('div', 'literature-results')],
    ['formal-library-form', makeNode('form', 'formal-library-form')],
    ['formal-library-query', makeNode('input', 'formal-library-query')],
    ['formal-library-status', makeNode('div', 'formal-library-status')],
    ['formal-library-results', makeNode('div', 'formal-library-results')],
  ]);
  const formalSubmit = makeNode('button');
  formalSubmit.type = 'submit';
  byId.get('formal-library-form').append(formalSubmit);

  globalThis.document = {
    createElement: (tag) => makeNode(tag),
    getElementById: (id) => byId.get(id) || null,
    querySelector: () => null,
  };

  const fileSha = 'a'.repeat(64);
  const srcSha = 'c'.repeat(64);
  const formalSha = 'd'.repeat(64);
  const savedPayloads = [];

  globalThis.qaSlice2Mock = {
    async getSession() { return { sources: [], events: [] }; },
    async getSidetalk() { return { turns: [] }; },
    async searchLiterature() {
      return {
        results: [
          { title: 'Crossref Hit', doi: '10.1000/crossref.1' },
          { title: 'INSPIRE Hit', url: 'https://inspirehep.net/literature/12345' },
          { title: 'S2 BibTeX Hit', bibtex: '@article{s2key, title={S2 BibTeX Hit}}' },
          { title: 'Withdrawn Hit', doi: '10.1000/withdrawn.1', withdrawn: true },
          { title: 'Ingested arXiv Hit', arxiv_id: '2501.00099', savedSource: { source_id: 'src-ing-1', files: ['src-ing-1/main.tex'] } },
        ],
      };
    },
    async searchPaperPassages() {
      return {
        passages: [{
          source_id: 'src-internal-99',
          path: 'src-internal-99/section_two.tex',
          source_seq: 4,
          start_line: 10,
          end_line: 12,
          start_byte: 100,
          end_byte: 150,
          excerpt: 'Let $E = mc^2$.',
          file_sha256: fileSha,
          source_sha256: srcSha,
        }],
        coverage: { files_searched: 1, matching_passages: 1 },
      };
    },
    async searchFormalLibrary() {
      return {
        status: 'lexical_unverified',
        results: [{
          qualified_name: 'Physlib.Demo.thm',
          name: 'thm',
          signature: 'theorem thm : True',
          path: 'Physlib/Demo.lean',
          line: 12,
          module: 'Physlib.Demo',
          source_sha256: formalSha,
        }],
      };
    },
  };

  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const linksCode = fs.readFileSync(path.join(assetsDir, 'source_links.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl);
  const linksUrl = JSON.stringify(moduleUrl(linksCode));
  const apiUrl = JSON.stringify(moduleUrl('export const { getSession, getSidetalk, searchLiterature, searchPaperPassages, searchFormalLibrary } = globalThis.qaSlice2Mock;'));
  const searchCode = fs.readFileSync(path.join(assetsDir, 'canvas_sources_search.js'), 'utf8')
    .replace("'/assets/api.js'", apiUrl)
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/source_links.js'", linksUrl);
  const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
  const sourcesCode = fs.readFileSync(path.join(assetsDir, 'canvas_sources.js'), 'utf8')
    .replace("'/assets/api.js'", apiUrl)
    .replace("'/assets/rich_render.js'", richUrl)
    .replace("'/assets/model_picker.js'", JSON.stringify(moduleUrl('export const getModelChoice = () => null;')))
    .replace("'/assets/source_links.js'", linksUrl)
    .replace("'/assets/canvas_sources_search.js'", JSON.stringify(moduleUrl(searchCode)));

  const sourcesMod = await import(moduleUrl(sourcesCode));
  sourcesMod.initSourcesAndSidetalk({
    onAddToProjectLibrary: async (pid, payload) => { savedPayloads.push({ pid, payload }); },
  });
  sourcesMod.setProjectLibraryTarget('proj-qa21');
  await sourcesMod.refreshSourcesAndSidetalk('sess-qa21');

  // QA-21: Literature search hits.
  byId.get('lit-source-select').value = 'crossref';
  byId.get('lit-query-input').value = 'synthetic';
  await byId.get('literature-search-form').trigger('submit');
  const cards = byId.get('literature-results').children;
  assert.equal(cards.length, 5);
  assert.ok(cards[0].querySelector('.save-project-source'), 'Crossref hit must offer Add to Project Library');
  assert.ok(cards[1].querySelector('.save-project-source'), 'INSPIRE hit must offer Add to Project Library');
  assert.ok(cards[2].querySelector('.save-project-source'), 'S2 BibTeX hit must offer Add to Project Library');
  assert.equal(cards[3].querySelector('.save-project-source'), null, 'Withdrawn hit must NOT offer Add to Project Library');
  assert.ok(cards[4].querySelector('.save-project-source'), 'Ingested hit must offer Add to Project Library');

  await cards[0].querySelector('.save-project-source').click();
  await cards[4].querySelector('.save-project-source').click();
  assert.equal(savedPayloads.length, 2);
  assert.equal('source_id' in savedPayloads[0].payload, false, 'non-ingested hit must omit source_id');
  assert.equal('session_id' in savedPayloads[0].payload, false, 'non-ingested hit must omit session_id');
  assert.equal(savedPayloads[1].payload.source_id, 'src-ing-1');
  assert.equal(savedPayloads[1].payload.session_id, 'sess-qa21');

  // QA-24 (1): Passage search prefers basename over raw source_id and truncates 64-hex SHA-256.
  byId.get('paper-passage-query').value = 'E = mc^2';
  await byId.get('paper-passage-form').trigger('submit');
  const [hit] = byId.get('paper-passage-results').children;
  assert.equal(hit.children[0].textContent, 'section_two.tex', 'passage header must prefer path basename over raw source_id');
  assert.equal(HEX_64_RE.test(hit.textContent), false, 'passage card must not display raw 64-hex SHA-256');
  assert.equal(hit.children[3].children[1].textContent, `File SHA-256 ${fileSha.slice(0, 14)}…`);
  assert.equal(hit.children[3].children[1].getAttribute('title'), fileSha);
  assert.equal(hit.children[3].children[2].textContent, `Original SHA-256 ${srcSha.slice(0, 14)}…`);
  assert.equal(hit.children[3].children[2].getAttribute('title'), srcSha);

  // QA-24 (2): canvas_dag_detail.js truncates 64-hex SHA-256 with full digest in title.
  const dagCode = fs.readFileSync(path.join(assetsDir, 'canvas_dag_detail.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl);
  const { renderProofEvidence } = await import(moduleUrl(dagCode));
  const mount = makeNode('div');
  renderProofEvidence(mount, { entry_id: 'e-1' }, {
    support: [{
      kind: 'citation',
      status: 'verified',
      source: { title: 'Paper', path: 'p/main.tex', raw_sha256: srcSha, file_sha256: fileSha },
    }],
  });
  assert.equal(HEX_64_RE.test(mount.textContent), false, 'DAG evidence must not render raw 64-hex SHA-256');
  const pres = flatten(mount).filter((n) => n.tagName === 'PRE');
  assert.equal(pres[0].textContent, `${srcSha.slice(0, 14)}…`);
  assert.equal(pres[0].getAttribute('title'), srcSha);
  assert.equal(pres[1].textContent, `${fileSha.slice(0, 14)}…`);
  assert.equal(pres[1].getAttribute('title'), fileSha);

  // QA-24 (3): formal_library.js truncates 64-hex source_sha256 with full digest in title.
  const formalCode = fs.readFileSync(path.join(assetsDir, 'formal_library.js'), 'utf8')
    .replace("'/assets/api.js'", apiUrl);
  const formalMod = await import(moduleUrl(formalCode));
  formalMod.initFormalLibrary();
  formalMod.setFormalLibraryWorkspace('sess-qa21', '/ws');
  byId.get('formal-library-query').value = 'thm';
  await byId.get('formal-library-form').trigger('submit');
  const [fCard] = byId.get('formal-library-results').children;
  assert.equal(HEX_64_RE.test(fCard.textContent), false, 'formal library card must not render raw 64-hex SHA-256');
  const codeNode = flatten(fCard).find((n) => n.tagName === 'CODE');
  assert.equal(codeNode.textContent, `${formalSha.slice(0, 14)}…`);
  assert.equal(codeNode.getAttribute('title'), formalSha);
});

test('QA-23: projects.js auto-opens create form when promoting with 0 projects and clears promotion on closeProjects', async (t) => {
  const html = fs.readFileSync(path.join(assetsDir, 'index.html'), 'utf8');
  const byId = new Map();
  for (const [, id] of html.matchAll(/\bid="(app-shell|projects?-[^"]+)"/g)) byId.set(id, makeNode('div', id));
  const el = (id) => byId.get(id);
  el('project-overview').hidden = true;
  el('project-edit-form').hidden = true;
  el('project-promote-form').hidden = true;
  el('project-edit-conflicts').append(makeNode('dl'));
  for (const id of ['project-finding-form', 'project-open-question-form']) {
    const s = makeNode('button'); s.type = 'submit'; el(id).append(s);
  }
  const headerActions = makeNode('div');
  headerActions.className = 'project-actions';
  headerActions.append(el('project-select'), el('project-create-btn'), el('project-backup-btn'), el('project-restore-btn'), el('project-restore-file'));

  const prev = { document: globalThis.document, window: globalThis.window };
  t.after(() => { Object.assign(globalThis, prev); delete globalThis.qa23Mock; });

  globalThis.document = {
    getElementById: (id) => byId.get(id) || flatten(headerActions).find((n) => n.id === id) || flatten(el('project-tabs')).find((n) => n.id === id) || null,
    createElement: (tag) => makeNode(tag),
    addEventListener: () => {},
    activeElement: null,
  };
  globalThis.window = { localStorage: { getItem: () => null, setItem() {} }, confirm: () => true };

  let stored = [];
  globalThis.qa23Mock = {
    listProjects: async () => ({ projects: structuredClone(stored) }),
    createProject: async (payload) => {
      const created = { id: 'p-new', revision: 1, session_ids: [], items: [], sources: [], ...payload };
      stored = [created];
      return structuredClone(created);
    },
  };
  const stubs = {
    'api.js': 'export const { listProjects, createProject } = globalThis.qa23Mock; export const getCsrfToken = () => "tok";',
    'connect.js': 'export const wireTabKeys = () => {};',
    'math.js': 'export const renderRichInto = (n, t) => { n.textContent = t; }; export const renderMathTextInto = renderRichInto;',
    'project_library.js': 'export const focusProjectSource = () => false; export const initProjectLibrary = () => {}; export const renderProjectLibrary = () => {};',
    'project_validation.js': 'export const initProjectValidation = () => {}; export const loadProjectValidation = () => {}; export const setValidationProject = () => {};',
    'experiments.js': 'export const initProjectExperiments = () => {}; export const loadProjectExperiments = () => {}; export const refreshExperimentSessions = () => {}; export const setExperimentProject = () => {};',
  };
  let tabsSrc = fs.readFileSync(path.join(assetsDir, 'projects_tabs.js'), 'utf8');
  for (const [k, v] of Object.entries(stubs)) tabsSrc = tabsSrc.replace(`'/assets/${k}'`, JSON.stringify(moduleUrl(v)));
  let projSrc = fs.readFileSync(path.join(assetsDir, 'projects.js'), 'utf8')
    .replace("'/assets/project_edits.js'", JSON.stringify(pathToFileURL(path.join(assetsDir, 'project_edits.js')).href))
    .replace("'/assets/projects_tabs.js'", JSON.stringify(moduleUrl(tabsSrc)));
  for (const [k, v] of Object.entries(stubs)) projSrc = projSrc.replace(`'/assets/${k}'`, JSON.stringify(moduleUrl(v)));

  const ui = await import(moduleUrl(projSrc));
  ui.initProjects({
    getActiveProjectId: () => null,
    getSessions: () => [],
    onNotify: () => {},
    onSessionsChanged: () => {},
    onOpenSession: () => {},
  });

  // 1. Promoting with 0 projects auto-opens #project-edit-form with guidance status.
  await ui.promoteProjectStep('s-1', null, { entry_id: 'e-7', summary: 'Key energy bound.' });
  assert.equal(el('project-overview').hidden, false);
  assert.equal(el('project-edit-form').hidden, false, 'must auto-open #project-edit-form when 0 projects exist');
  assert.equal(el('project-page-status').textContent, 'Create a project to save this proof finding.');

  // 2. Saving the new project flows directly into Findings with promote form visible.
  el('project-title-input').value = 'Bounds Project';
  await el('project-edit-form').trigger('submit');
  assert.equal(el('project-edit-form').hidden, true);
  assert.equal(el('project-findings-panel').hidden, false);
  assert.equal(el('project-promote-form').hidden, false);

  // 3. Closing Projects clears stale promotion so reopening does not leak it.
  ui.closeProjects();
  assert.equal(el('project-promote-form').hidden, true);
  await ui.openProjects('p-new', 'findings');
  assert.equal(el('project-promote-form').hidden, true, 'stale promotion must not reappear after closeProjects + reopen');
});
