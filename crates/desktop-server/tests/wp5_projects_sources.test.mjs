import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(__dirname, '../assets');

function moduleUrl(code) {
  return `data:text/javascript;base64,${Buffer.from(code, 'utf8').toString('base64')}`;
}

function makeNode(tag = 'div', id = '') {
  let text = '';
  const classes = new Set();
  const attrs = new Map();
  const listeners = new Map();
  const node = {
    tagName: tag.toUpperCase(),
    id,
    children: [],
    parentNode: null,
    dataset: {},
    value: '',
    get textContent() {
      return text + this.children.map((c) => (typeof c === 'string' ? c : (c?.textContent ?? ''))).join('');
    },
    set textContent(val) {
      this.children = [];
      text = String(val ?? '');
    },
    hidden: false,
    disabled: false,
    open: false,
    tabIndex: 0,
    get className() { return [...classes].join(' '); },
    set className(val) {
      classes.clear();
      for (const part of String(val || '').split(/\s+/).filter(Boolean)) classes.add(part);
    },
    classList: {
      add(...items) { items.forEach((i) => classes.add(i)); },
      remove(...items) { items.forEach((i) => classes.delete(i)); },
      toggle(item, force) {
        const next = force === undefined ? !classes.has(item) : Boolean(force);
        if (next) classes.add(item); else classes.delete(item);
        return next;
      },
      contains(item) { return classes.has(item); },
    },
    get firstChild() { return this.children[0] || null; },
    get firstElementChild() { return this.children.find((c) => typeof c !== 'string') || null; },
    get lastElementChild() {
      for (let i = this.children.length - 1; i >= 0; i--) {
        if (typeof this.children[i] !== 'string') return this.children[i];
      }
      return null;
    },
    get previousElementSibling() {
      if (!this.parentNode) return null;
      const idx = this.parentNode.children.indexOf(this);
      for (let i = idx - 1; i >= 0; i--) {
        if (typeof this.parentNode.children[i] !== 'string') return this.parentNode.children[i];
      }
      return null;
    },
    setAttribute(k, v) { attrs.set(k, String(v)); },
    getAttribute(k) { return attrs.get(k) ?? null; },
    removeAttribute(k) { attrs.delete(k); },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    async trigger(type, event = {}) {
      const ev = { currentTarget: this, target: this, preventDefault() {}, ...event };
      for (const fn of listeners.get(type) || []) await fn(ev);
    },
    append(...items) {
      for (const item of items) {
        if (item && typeof item === 'object') {
          if (item.parentNode) {
            const idx = item.parentNode.children.indexOf(item);
            if (idx >= 0) item.parentNode.children.splice(idx, 1);
          }
          item.parentNode = this;
        }
        this.children.push(item);
      }
    },
    appendChild(item) { this.append(item); return item; },
    prepend(...items) {
      for (let i = items.length - 1; i >= 0; i--) {
        const item = items[i];
        if (item && typeof item === 'object') item.parentNode = this;
        this.children.unshift(item);
      }
    },
    insertBefore(item, ref) {
      if (item && typeof item === 'object') {
        if (item.parentNode) {
          const oldIdx = item.parentNode.children.indexOf(item);
          if (oldIdx >= 0) item.parentNode.children.splice(oldIdx, 1);
        }
        item.parentNode = this;
      }
      const idx = ref ? this.children.indexOf(ref) : -1;
      if (idx >= 0) this.children.splice(idx, 0, item);
      else this.children.push(item);
      return item;
    },
    replaceChildren(...items) {
      this.children = [];
      this.textContent = '';
      this.append(...items);
    },
    contains(target) {
      if (target === this) return true;
      return this.children.some((child) => child && typeof child === 'object' && child.contains?.(target));
    },
    closest(selector) {
      let cur = this;
      while (cur) {
        if (selector.startsWith('.') ? cur.classList.contains(selector.slice(1)) : cur.tagName === selector.toUpperCase()) {
          return cur;
        }
        cur = cur.parentNode;
      }
      return null;
    },
    querySelector(selector) { return this.querySelectorAll(selector)[0] || null; },
    querySelectorAll(selector) {
      const out = [];
      const matches = (el) => {
        if (selector.startsWith('.')) return el.classList?.contains(selector.slice(1));
        if (selector.startsWith('#')) return el.id === selector.slice(1);
        if (selector === '[role="tab"]') return el.getAttribute?.('role') === 'tab';
        if (selector === '[type="submit"]') return el.type === 'submit';
        if (selector === 'button[type="submit"]') return el.tagName === 'BUTTON' && el.type === 'submit';
        return el.tagName === selector.toUpperCase();
      };
      const walk = (root) => {
        for (const child of root.children || []) {
          if (!child || typeof child === 'string') continue;
          if (matches(child)) out.push(child);
          walk(child);
        }
      };
      walk(this);
      return out;
    },
    focus() { globalThis.document.activeElement = this; },
    click() { return this.trigger('click'); },
    getBoundingClientRect() { return { top: 0 }; },
    set innerHTML(_v) { assert.fail('innerHTML must not be used in WP5-C modules'); },
  };
  return node;
}

function collectText(node) {
  if (!node) return '';
  if (typeof node === 'string') return node;
  return [node.textContent || '', ...(node.children || []).map(collectText)].filter(Boolean).join(' ');
}

function flatten(node) {
  if (!node || typeof node === 'string') return [];
  return [node, ...(node.children || []).flatMap(flatten)];
}

test('WP5-C Sources: hides unconfigured Physlib, shows configured Physlib, and merges Used + Saved into one unified list', async (t) => {
  const root = makeNode('section', 'panel-sources');
  const layout = makeNode('div');
  layout.className = 'sources-layout';
  root.append(layout);

  const usedHeading = makeNode('h3');
  usedHeading.className = 'rail-section-label';
  usedHeading.textContent = 'Sources Used';
  const usedList = makeNode('div', 'used-sources-list');

  const formalSection = makeNode('details');
  formalSection.className = 'dag-detail-card formal-library';
  const formalForm = makeNode('form', 'formal-library-form');
  const formalQuery = makeNode('input', 'formal-library-query');
  formalQuery.disabled = true;
  const formalSubmit = makeNode('button');
  formalSubmit.type = 'submit';
  formalSubmit.disabled = true;
  formalForm.append(formalQuery, formalSubmit);
  formalSection.append(makeNode('summary'), formalForm);

  const savedHeading = makeNode('h3');
  savedHeading.className = 'rail-section-label';
  savedHeading.textContent = 'Saved files';
  const savedList = makeNode('div', 'sources-list');

  const readerDialog = makeNode('dialog', 'source-reader-dialog');
  readerDialog.showModal = () => { readerDialog.open = true; };
  readerDialog.close = () => { readerDialog.open = false; };
  const readerTitle = makeNode('h2', 'source-reader-title');
  const readerBody = makeNode('div', 'source-reader-body');
  const readerStatus = makeNode('p', 'source-reader-status');
  const readerLinks = makeNode('div', 'source-reader-ext-links');

  layout.append(usedHeading, usedList, formalSection, savedHeading, savedList);

  const byId = new Map([
    ['panel-sources', root],
    ['used-sources-list', usedList],
    ['sources-list', savedList],
    ['formal-library-form', formalForm],
    ['formal-library-query', formalQuery],
    ['source-reader-dialog', readerDialog],
    ['source-reader-title', readerTitle],
    ['source-reader-body', readerBody],
    ['source-reader-status', readerStatus],
    ['source-reader-ext-links', readerLinks],
  ]);

  const previousDoc = globalThis.document;
  t.after(() => {
    globalThis.document = previousDoc;
    delete globalThis.wp5SourcesMock;
  });

  globalThis.document = {
    createElement: (tag) => makeNode(tag),
    getElementById: (id) => byId.get(id) || null,
    querySelector: (sel) => root.querySelector(sel),
    activeElement: null,
  };

  let mockSession = {
    workspace_root: '',
    events: [
      { kind: 'model.response', payload: { stop_reason: 'end_turn' } },
      { kind: 'model.text', payload: { text: 'See DOI:10.1000/cited-only and Counting notes.' } },
      { kind: 'session.end', payload: { outcome: 'completed' } },
      { kind: 'proof.entry', payload: { entry_id: 'e-4', summary: 'Use counting notes.' } },
    ],
    sources: [
      {
        source_id: 'src-both',
        title: 'Counting notes',
        format: 'tex',
        origin: 'https://arxiv.org/abs/2501.00001v1',
        primary_path: 'src-both/main.tex',
        files: ['src-both/main.tex'],
      },
      {
        source_id: 'src-saved-only',
        title: 'Appendix tables',
        format: 'txt',
        origin: 'upload:appendix.txt',
        primary_path: 'src-saved-only/appendix.txt',
        files: ['src-saved-only/appendix.txt'],
      },
    ],
    linked_sources: [
      { entry_id: 'e-4', source_id: 'src-both', reader: { source_id: 'src-both', path: 'src-both/main.tex', start_line: 2, end_line: 3 } },
    ],
  };

  const readCalls = [];
  const stepClicks = [];
  let lastCounts = null;
  globalThis.wp5SourcesMock = {
    async getSession() { return structuredClone(mockSession); },
    async readSourceFile(sid, filePath) {
      readCalls.push([sid, filePath]);
      return { content: 'Line 1\nLine 2\nLine 3\n' };
    },
    async getSidetalk() { return { turns: [] }; },
    async searchPaperPassages() { return { passages: [], coverage: {} }; },
    async searchLiterature() { return { results: [] }; },
  };

  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const linksCode = fs.readFileSync(path.join(assetsDir, 'source_links.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl);
  const linksUrl = JSON.stringify(moduleUrl(linksCode));
  const apiUrl = JSON.stringify(moduleUrl('export const { getSession, readSourceFile, getSidetalk, searchPaperPassages, searchLiterature } = globalThis.wp5SourcesMock;'));
  const searchCode = fs.readFileSync(path.join(assetsDir, 'canvas_sources_search.js'), 'utf8')
    .replace("'/assets/api.js'", apiUrl)
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/source_links.js'", linksUrl);
  const richRenderUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
  const sourcesCode = fs.readFileSync(path.join(assetsDir, 'canvas_sources.js'), 'utf8')
    .replace("'/assets/api.js'", apiUrl)
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/rich_render.js'", richRenderUrl)
    .replace("'/assets/model_picker.js'", JSON.stringify(moduleUrl('export const getModelChoice = () => null;')))
    .replace("'/assets/source_links.js'", linksUrl)
    .replace("'/assets/canvas_sources_search.js'", JSON.stringify(moduleUrl(searchCode)));

  const mod = await import(moduleUrl(sourcesCode));
  mod.initSourcesAndSidetalk({
    onSelectStepRef: (step) => stepClicks.push(step),
    onCountsChange: (c) => { lastCounts = c; },
  });

  // Unconfigured Physlib is hidden by default and headings/containers are unified.
  assert.equal(formalSection.hidden, true);
  assert.equal(usedHeading.textContent, 'Sources');
  assert.equal(savedHeading.hidden, true);
  assert.equal(savedList.hidden, true);

  await mod.refreshSourcesAndSidetalk('s-1');
  assert.equal(formalSection.hidden, true, 'Physlib stays hidden when no workspace/formal library is configured');
  assert.equal(savedList.children.length, 0, 'Saved files container stays empty and merged into unified list');

  const cards = usedList.children.filter((c) => c.tagName === 'ARTICLE');
  assert.equal(cards.length, 3, 'Unified list merges cited-only, cited+saved (deduplicated), and saved-only');
  assert.equal(lastCounts.sources, 3);

  const byOrigin = Object.fromEntries(cards.map((c) => [c.dataset.sourceOrigin, c]));
  assert.match(collectText(byOrigin.used), /Cited in answer/);
  assert.doesNotMatch(collectText(byOrigin.used), /Saved/);

  assert.match(collectText(byOrigin.used_and_saved), /Counting notes/);
  assert.match(collectText(byOrigin.used_and_saved), /Cited in answer/);
  assert.match(collectText(byOrigin.used_and_saved), /Saved · tex/);

  assert.match(collectText(byOrigin.saved), /Appendix tables/);
  assert.match(collectText(byOrigin.saved), /Saved · txt/);
  assert.doesNotMatch(collectText(byOrigin.saved), /Cited in answer/);

  // Clicking Proof button and Read Source button still works cleanly.
  const proofBtn = flatten(byOrigin.used_and_saved).find((n) => n.tagName === 'BUTTON' && n.textContent === 'Proof e-4');
  assert.ok(proofBtn);
  await proofBtn.trigger('click');
  assert.deepEqual(stepClicks, ['e-4']);

  const readSavedBtn = flatten(byOrigin.saved).find((n) => n.tagName === 'BUTTON' && n.textContent === 'Read Source');
  assert.ok(readSavedBtn);
  await readSavedBtn.trigger('click');
  assert.deepEqual(readCalls, [['s-1', 'src-saved-only/appendix.txt']]);
  assert.equal(readerDialog.open, true);

  // Configured Physlib becomes visible.
  mockSession = { ...mockSession, workspace_root: '/workspace/lean-physlib' };
  await mod.loadSessionSources('s-1');
  assert.equal(formalSection.hidden, false, 'Configured Physlib workspace unhides Formal library');

  // Explicit false hides it again.
  mockSession = { ...mockSession, formal_library_available: false };
  await mod.loadSessionSources('s-1');
  assert.equal(formalSection.hidden, true, 'Explicitly unavailable Physlib hides Formal library');
});

test('WP5-C Projects: renders 4 tabs (Overview, Findings, Sources, Experiments), combines subpanels, and tucks backup/restore in ⋯ menu', async (t) => {
  const html = fs.readFileSync(path.join(assetsDir, 'index.html'), 'utf8');
  const byId = new Map();
  for (const [, id] of html.matchAll(/\bid="(app-shell|projects?-[^"]+)"/g)) {
    byId.set(id, makeNode('div', id));
  }
  const el = (id) => byId.get(id);

  // Wire realistic parent container for header actions so ⋯ menu wraps backup + restore.
  const headerActions = makeNode('div');
  headerActions.className = 'project-actions';
  headerActions.append(
    el('project-select'),
    el('project-create-btn'),
    el('project-backup-btn'),
    el('project-restore-btn'),
    el('project-restore-file'),
  );
  el('project-backup-btn').textContent = 'Back up project';
  el('project-restore-btn').textContent = 'Restore backup';
  el('project-overview').hidden = true;
  el('project-edit-conflicts').append(makeNode('dl'));
  for (const id of ['project-finding-form', 'project-open-question-form']) {
    const submit = makeNode('button');
    submit.type = 'submit';
    el(id).append(submit);
  }

  let validationLoads = 0;
  let experimentLoads = 0;
  let wiredTabs = null;
  let backupPrepared = null;

  const previous = { document: globalThis.document, window: globalThis.window };
  t.after(() => {
    Object.assign(globalThis, previous);
    delete globalThis.wp5ProjectsMock;
  });

  const docListeners = new Map();
  globalThis.document = {
    getElementById: (id) => byId.get(id) || flatten(headerActions).find((n) => n.id === id)
      || flatten(el('project-tabs')).find((n) => n.id === id)
      || flatten(el('project-open-questions-panel')).find((n) => n.id === id)
      || flatten(el('project-validation-panel')).find((n) => n.id === id)
      || null,
    createElement: (tag) => makeNode(tag),
    addEventListener: (type, fn) => docListeners.set(type, fn),
    activeElement: null,
  };
  globalThis.window = { localStorage: { getItem: () => null, setItem() {} }, confirm: () => true };

  const sampleProject = {
    id: 'p-1',
    title: 'Gauge invariance',
    revision: 1,
    question: 'Does the lattice action preserve gauge symmetry?',
    conventions: 'Use $a=1$.',
    session_ids: [],
    items: [
      { id: 'i-1', kind: 'finding', text: 'Plaquette action is gauge invariant.' },
      { id: 'i-2', kind: 'open_question', text: 'What happens with open boundary conditions?' },
    ],
    sources: [],
  };

  globalThis.wp5ProjectsMock = {
    listProjects: async () => ({ projects: [structuredClone(sampleProject)] }),
    getProject: async () => structuredClone(sampleProject),
    prepareProjectBackup: async (id) => { backupPrepared = id; return { ticket: 'tok-1' }; },
    onValidationLoad: () => { validationLoads += 1; },
    onExperimentLoad: () => { experimentLoads += 1; },
    wireTabKeys: (tabs) => { wiredTabs = tabs; },
  };

  const stubs = {
    'api.js': 'export const { listProjects, getProject, prepareProjectBackup } = globalThis.wp5ProjectsMock; export const getCsrfToken = () => "tok";',
    'connect.js': 'export const wireTabKeys = (tabs) => globalThis.wp5ProjectsMock.wireTabKeys(tabs);',
    'math.js': 'export const renderRichInto = (n, t) => { n.textContent = t; }; export const renderMathTextInto = renderRichInto;',
    'project_library.js': 'export const focusProjectSource = () => false; export const initProjectLibrary = () => {}; export const renderProjectLibrary = () => {};',
    'project_validation.js': 'export const initProjectValidation = () => {}; export const loadProjectValidation = () => globalThis.wp5ProjectsMock.onValidationLoad(); export const setValidationProject = () => {};',
    'experiments.js': 'export const initProjectExperiments = () => {}; export const loadProjectExperiments = () => globalThis.wp5ProjectsMock.onExperimentLoad(); export const refreshExperimentSessions = () => {}; export const setExperimentProject = () => {};',
  };
  let tabsSource = fs.readFileSync(path.join(assetsDir, 'projects_tabs.js'), 'utf8');
  for (const [name, stub] of Object.entries(stubs)) tabsSource = tabsSource.replace(`'/assets/${name}'`, JSON.stringify(moduleUrl(stub)));
  let projectsSource = fs.readFileSync(path.join(assetsDir, 'projects.js'), 'utf8')
    .replace("'/assets/project_edits.js'", JSON.stringify(pathToFileURL(path.join(assetsDir, 'project_edits.js')).href))
    .replace("'/assets/projects_tabs.js'", JSON.stringify(moduleUrl(tabsSource)));
  for (const [name, stub] of Object.entries(stubs)) projectsSource = projectsSource.replace(`'/assets/${name}'`, JSON.stringify(moduleUrl(stub)));

  const ui = await import(moduleUrl(projectsSource));
  ui.initProjects({
    getActiveProjectId: () => null,
    getSessions: () => [],
    onNotify: () => {},
    onSessionsChanged: () => {},
    onOpenSession: () => {},
  });

  // Exactly 4 tabs rendered & keyboard-wired.
  const tabButtons = el('project-tabs').querySelectorAll('[role="tab"]');
  assert.deepEqual(tabButtons.map((b) => b.textContent), ['Overview', 'Findings', 'Sources', 'Experiments']);
  assert.equal(wiredTabs.length, 4);

  // Backup and Restore tucked inside ⋯ menu while staying accessible.
  const moreMenu = headerActions.querySelector('#project-more-menu');
  assert.ok(moreMenu, 'Expected #project-more-menu disclosure');
  assert.equal(moreMenu.querySelector('summary').textContent, '⋯');
  assert.ok(moreMenu.contains(el('project-backup-btn')));
  assert.ok(moreMenu.contains(el('project-restore-btn')));

  // Opening Projects defaults to Overview showing Question + Open Questions together.
  await ui.openProjects('p-1');
  assert.equal(el('project-question-panel').hidden, false);
  assert.equal(el('project-open-questions-panel').hidden, false);
  assert.equal(el('project-findings-panel').hidden, true);
  assert.equal(el('project-validation-panel').hidden, true);
  assert.equal(el('project-sources-panel').hidden, true);
  assert.equal(el('project-experiments-panel').hidden, true);
  assert.equal(el('project-open-questions-panel').firstChild.textContent, 'Open questions');
  assert.match(collectText(el('project-open-question-list')), /open boundary conditions/);

  // Clicking Findings shows Findings + Validation together and loads validation plans.
  await tabButtons[1].trigger('click');
  assert.equal(el('project-question-panel').hidden, true);
  assert.equal(el('project-open-questions-panel').hidden, true);
  assert.equal(el('project-findings-panel').hidden, false);
  assert.equal(el('project-validation-panel').hidden, false);
  assert.equal(el('project-validation-panel').firstChild.textContent, 'Validation');
  assert.equal(validationLoads, 1);

  // Legacy section names normalize cleanly.
  assert.equal(ui.normalizeProjectTab('question'), 'overview');
  assert.equal(ui.normalizeProjectTab('open_questions'), 'overview');
  assert.equal(ui.normalizeProjectTab('open-questions'), 'overview');
  assert.equal(ui.normalizeProjectTab('validation'), 'findings');

  await ui.openProjects('p-1', 'validation');
  assert.equal(el('project-findings-panel').hidden, false);
  assert.equal(el('project-validation-panel').hidden, false);

  await ui.openProjects('p-1', 'open_questions');
  assert.equal(el('project-question-panel').hidden, false);
  assert.equal(el('project-open-questions-panel').hidden, false);

  // Clicking Experiments loads experiments.
  await tabButtons[3].trigger('click');
  assert.equal(el('project-experiments-panel').hidden, false);
  assert.equal(experimentLoads, 1);

  // Backup action inside ⋯ menu still triggers backup and closes menu.
  moreMenu.open = true;
  await el('project-backup-btn').trigger('click');
  assert.equal(backupPrepared, 'p-1');
  assert.equal(moreMenu.open, false);
});

test('WP5-C hygiene: zero innerHTML and <= 600 lines across touched/created assets', () => {
  const jsFiles = ['projects.js', 'projects_tabs.js', 'canvas_sources.js', 'canvas_sources_search.js'];
  for (const name of jsFiles) {
    const content = fs.readFileSync(path.join(assetsDir, name), 'utf8');
    const lines = content.split(/\r?\n/).length;
    assert.ok(lines <= 550, `${name} has ${lines} lines (must be <= 550)`);
    assert.doesNotMatch(content, /\.innerHTML\b/, `${name} must not reference .innerHTML`);
  }
  const modalsLines = fs.readFileSync(path.join(assetsDir, 'modals.css'), 'utf8').split(/\r?\n/).length;
  assert.ok(modalsLines <= 600, `modals.css has ${modalsLines} lines (must be <= 600)`);
});
