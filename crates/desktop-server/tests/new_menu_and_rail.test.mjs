// Node tests for F5 UI pieces: left-rail New mode menu (new_menu.js) and mode rail tags (session_rail.js).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

import {
  MODE_MENU_ENTRIES,
  MORE_MENU_LABEL,
  NOT_BUILT_YET_LABEL,
  bindNewMenu,
  buildModeMenuEntries,
  isSolveMenuEnabled,
  renderNewMenu,
} from '../assets/new_menu.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(here, '..');
const assetsDir = path.join(crateRoot, 'assets');

function makeFakeDom() {
  let innerHtmlWrites = 0;
  const byId = new Map();

  const makeEl = (tag = 'div') => {
    let idVal = '';
    let text = '';
    let html = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();

    const el = {
      tagName: String(tag).toUpperCase(),
      children: [],
      style: {},
      type: '',
      title: '',
      hidden: false,
      disabled: false,
      get id() { return idVal; },
      set id(v) {
        if (idVal && byId.get(idVal) === el) byId.delete(idVal);
        idVal = String(v || '');
        if (idVal) byId.set(idVal, el);
      },
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        toggle: (c, force) => (force ? classes.add(c) : classes.delete(c)),
        contains: (c) => classes.has(c),
      },
      get textContent() {
        return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text;
      },
      set textContent(v) { this.children = []; text = String(v ?? ''); html = ''; },
      get innerHTML() { return html; },
      set innerHTML(v) { innerHtmlWrites += 1; this.children = []; html = String(v ?? ''); },
      setAttribute(k, v) { attrs.set(k, String(v)); if (k === 'id') this.id = v; },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      append(...nodes) { this.children.push(...nodes); },
      appendChild(node) { this.children.push(node); return node; },
      replaceChildren(...nodes) { this.children = [...nodes]; text = ''; html = ''; },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      dispatch(type, event = {}) {
        const ev = {
          prevented: false,
          stopped: false,
          preventDefault() { this.prevented = true; },
          stopPropagation() { this.stopped = true; },
          target: this,
          ...event,
        };
        for (const fn of listeners.get(type) || []) fn(ev);
        return ev;
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
          if (sel.startsWith('#')) return n.id === sel.slice(1);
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
    return el;
  };

  const prevDoc = globalThis.document;
  globalThis.document = {
    createElement: (tag) => makeEl(tag),
    getElementById: (id) => byId.get(id) || null,
  };
  return {
    makeEl,
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() { globalThis.document = prevDoc; },
  };
}

async function importSessionRail() {
  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
  const src = fs
    .readFileSync(path.join(assetsDir, 'session_rail.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/rich_render.js'", richUrl);
  return import(`data:text/javascript;base64,${Buffer.from(src).toString('base64')}`);
}

test('new_menu.js enables Solve and Explore by default, tests unbuilt guard, and keeps Research under More', () => {
  const dom = makeFakeDom();
  try {
    const mount = dom.makeEl('div');
    const selected = [];
    renderNewMenu(mount, { onSelect: (mode) => selected.push(mode) });

    assert.equal(dom.innerHtmlWrites, 0, 'new_menu.js must not write innerHTML');
    assert.equal(MODE_MENU_ENTRIES.length, 4);
    assert.equal(isSolveMenuEnabled(), true, 'Solve must be enabled by default without localStorage');

    const inv = mount.querySelector('#new-investigation-btn');
    const exp = mount.querySelector('#new-explore-btn');
    const sol = mount.querySelector('#new-solve-btn');
    const more = mount.querySelector('#rail-more-menu');
    const res = more?.querySelector('#new-research-btn');

    assert.ok(inv && !inv.disabled, 'Investigate button must be enabled');
    assert.ok(sol && !sol.disabled, 'Solve button must be enabled by default');
    assert.equal(sol.getAttribute('aria-disabled'), null, 'Solve must not set aria-disabled');
    assert.ok(!sol.textContent.includes(NOT_BUILT_YET_LABEL), 'Solve must not show not built yet');
    assert.ok(more && more.tagName === 'DETAILS', 'New research must live inside More details menu');
    assert.equal(more.querySelector('summary')?.textContent, MORE_MENU_LABEL);
    assert.ok(res && !res.disabled, 'New research button inside More must be enabled');

    assert.ok(exp, 'Explore button must be listed');
    assert.equal(exp.disabled, false, 'Explore must be enabled by default');
    assert.equal(exp.getAttribute('aria-disabled'), null, 'Explore must not set aria-disabled');
    assert.ok(
      !exp.textContent.includes(NOT_BUILT_YET_LABEL),
      `Explore button must not include "${NOT_BUILT_YET_LABEL}", got "${exp.textContent}"`
    );

    inv.dispatch('click');
    exp.dispatch('click');
    sol.dispatch('click');
    res.dispatch('click');
    assert.deepEqual(selected, ['investigation', 'explore', 'solve', 'research']);

    // Opting out via buildModeMenuEntries({ solveBuilt: false, exploreBuilt: false }) preserves unbuilt guard.
    const optedOutMount = dom.makeEl('div');
    const optedOutClicks = [];
    renderNewMenu(optedOutMount, {
      entries: buildModeMenuEntries({ solveBuilt: false, exploreBuilt: false }),
      onSelect: (m) => optedOutClicks.push(m),
    });
    const solOptOut = optedOutMount.querySelector('#new-solve-btn');
    const expOptOut = optedOutMount.querySelector('#new-explore-btn');
    assert.equal(solOptOut.disabled, true);
    assert.ok(solOptOut.textContent.includes(NOT_BUILT_YET_LABEL));
    assert.equal(expOptOut.disabled, true);
    assert.equal(expOptOut.getAttribute('aria-disabled'), 'true');
    assert.ok(expOptOut.textContent.includes(NOT_BUILT_YET_LABEL));
    expOptOut.disabled = false;
    const ev = expOptOut.dispatch('click');
    assert.equal(ev.prevented, true, 'click on unbuilt Explore must be prevented');
    assert.deepEqual(optedOutClicks, [], 'click on unbuilt modes must start nothing');
    assert.equal(isSolveMenuEnabled({ solveEnabled: false }), false);

    // bindNewMenu guards statically rendered markup identically when entries mark modes unbuilt.
    const staticRoot = dom.makeEl('div');
    const staticExplore = dom.makeEl('button');
    staticExplore.id = 'new-explore-btn';
    staticRoot.append(staticExplore);
    const boundClicks = [];
    bindNewMenu(staticRoot, {
      entries: buildModeMenuEntries({ solveBuilt: false, exploreBuilt: false }),
      onSelect: (m) => boundClicks.push(m),
    });
    assert.equal(staticExplore.disabled, true);
    assert.equal(staticExplore.getAttribute('aria-disabled'), 'true');
    staticExplore.dispatch('click');
    assert.deepEqual(boundClicks, []);
  } finally {
    dom.restore();
  }
});

test('new_menu.js escapes XSS payloads in custom entries without innerHTML', () => {
  const dom = makeFakeDom();
  try {
    const mount = dom.makeEl('div');
    renderNewMenu(mount, {
      entries: [
        {
          id: 'explore',
          apiMode: 'explore',
          buttonId: 'new-explore-btn',
          label: '<img src=x onerror=alert(1)>',
          title: '<script>alert(2)</script>',
          built: false,
          underMore: false,
        },
      ],
    });
    assert.equal(dom.innerHtmlWrites, 0);
    assert.equal(mount.querySelectorAll('img').length, 0);
    assert.equal(mount.querySelectorAll('script').length, 0);
  } finally {
    dom.restore();
  }
});

test('session_rail.js renders mode rail tags for all modes, falls back legacy sessions, filters by mode, and escapes XSS', async () => {
  const rail = await importSessionRail();
  const dom = makeFakeDom();
  try {
    assert.deepEqual(rail.formatModeTag('investigation'), {
      mode: 'investigate',
      label: 'Investigate',
      tone: 'mode-investigate',
    });
    assert.deepEqual(rail.formatModeTag('investigate'), {
      mode: 'investigate',
      label: 'Investigate',
      tone: 'mode-investigate',
    });
    assert.deepEqual(rail.formatModeTag('explore'), {
      mode: 'explore',
      label: 'Explore',
      tone: 'mode-explore',
    });
    assert.deepEqual(rail.formatModeTag('solve'), {
      mode: 'solve',
      label: 'Solve',
      tone: 'mode-solve',
    });
    assert.deepEqual(rail.formatModeTag('research'), {
      mode: 'research',
      label: 'Research (earlier)',
      tone: 'mode-research',
    });
    assert.deepEqual(rail.formatModeTag(undefined), {
      mode: 'research',
      label: 'Research (earlier)',
      tone: 'mode-research',
    });
    assert.deepEqual(rail.formatModeTag('<script>alert(1)</script>'), {
      mode: 'research',
      label: 'Research (earlier)',
      tone: 'mode-research',
    });

    const listEl = dom.makeEl('nav');
    const sessions = [
      { id: 's-inv', mode: 'investigation', title: 'Paper map', archived: false },
      { id: 's-exp', mode: 'explore', title: 'Idea check', archived: false },
      { id: 's-sol', mode: 'solve', title: 'Integral calc', archived: false },
      { id: 's-old', title: 'Legacy thread <img src=x onerror=alert(1)>', archived: false },
    ];
    rail.renderSessionRailList(listEl, { sessions, activeSessionId: 's-inv' });

    assert.equal(listEl.children.length, 4);
    const htmlByRow = listEl.children.map((row) => row.children[0].innerHTML);
    assert.match(htmlByRow[0], /data-mode-tag="investigate"[^>]*>Investigate<\/span>/);
    assert.match(htmlByRow[1], /data-mode-tag="explore"[^>]*>Explore<\/span>/);
    assert.match(htmlByRow[2], /data-mode-tag="solve"[^>]*>Solve<\/span>/);
    assert.match(htmlByRow[3], /data-mode-tag="research"[^>]*>Research \(earlier\)<\/span>/);
    assert.ok(!htmlByRow[3].includes('<img '), 'untrusted session title must be escaped');

    // #13: .session-badges lives inside .session-item-meta, never inside .session-title-row.
    for (const rowHtml of htmlByRow) {
      const titleRow = rowHtml.match(/<div class="session-title-row">([\s\S]*?)<\/div>/)?.[1] || '';
      const metaIdx = rowHtml.indexOf('class="session-item-meta"');
      assert.ok(metaIdx >= 0, 'expected .session-item-meta container');
      const metaRow = rowHtml.slice(metaIdx);
      assert.ok(!titleRow.includes('session-badges'), '.session-badges must not be inside .session-title-row');
      assert.ok(metaRow.includes('session-badges'), '.session-badges must be inside .session-item-meta');
    }

    // Mode tag labels participate in search filtering.
    rail.renderSessionRailList(listEl, { sessions, query: 'solve' });
    assert.equal(listEl.children.length, 1);
    assert.match(listEl.children[0].children[0].innerHTML, /Integral calc/);

    // #15: empty-state distinguishes folder-filtered empty from brand-new active rail.
    rail.renderSessionRailList(listEl, { sessions: [], folderFiltered: true });
    assert.equal(listEl.children[0].textContent, 'No chats in this folder.');
    rail.renderSessionRailList(listEl, { sessions: [], folderFiltered: false });
    assert.equal(listEl.children[0].textContent, 'No active chats yet.');

    // N16: startup loading state shows 'Loading chats…' (aria-busy="true") until sessionsLoaded settles.
    rail.renderSessionRailList(listEl, { sessions: [], loading: true });
    assert.equal(listEl.children[0].textContent, 'Loading chats…');
    assert.equal(listEl.children[0].getAttribute('aria-busy'), 'true');
    rail.renderSessionRailList(listEl, { sessions: [], loading: false });
    assert.equal(listEl.children[0].textContent, 'No active chats yet.');
    assert.equal(listEl.children[0].getAttribute('aria-busy'), null);

    // Verify app.js wires sessionsLoaded in finally so a failed fetch never hangs on 'Loading chats…'.
    const appSrc = fs.readFileSync(path.join(assetsDir, 'app.js'), 'utf8');
    assert.match(appSrc, /sessionsLoaded:\s*false/);
    assert.match(appSrc, /finally\s*\{\s*if\s*\(request === sessionListRequest\)\s*state\.sessionsLoaded\s*=\s*true;\s*\}/);
    assert.match(appSrc, /loading:\s*!state\.sessionsLoaded/);
  } finally {
    dom.restore();
  }
});

test('index.html and assets.rs wire /assets/new_menu.js and enable Solve and Explore', () => {
  const indexHtml = fs.readFileSync(path.join(assetsDir, 'index.html'), 'utf8');
  const assetsRs = fs.readFileSync(path.join(crateRoot, 'src', 'assets.rs'), 'utf8');

  assert.ok(assetsRs.includes('"/assets/new_menu.js"'), 'assets.rs must register /assets/new_menu.js');
  assert.match(indexHtml, /id="rail-new-menu"/);
  assert.match(indexHtml, /id="new-investigation-btn"/);
  const exploreBtnMatch = indexHtml.match(/<button\s+id="new-explore-btn"[^>]*>/);
  assert.ok(exploreBtnMatch, 'index.html must contain #new-explore-btn');
  assert.ok(!/\bdisabled\b/.test(exploreBtnMatch[0]), '#new-explore-btn must be enabled by default');
  const solveBtnMatch = indexHtml.match(/<button\s+id="new-solve-btn"[^>]*>/);
  assert.ok(solveBtnMatch, 'index.html must contain #new-solve-btn');
  assert.ok(!/\bdisabled\b/.test(solveBtnMatch[0]), '#new-solve-btn must be enabled by default');
  assert.match(indexHtml, /id="rail-more-menu"/);
  assert.match(indexHtml, /id="new-research-btn"/);
  assert.doesNotMatch(indexHtml, /not built yet/i);
  assert.match(indexHtml, /src="\/assets\/new_menu\.js"/);
});

test('M7: reconcileRunning clears stale sidebar ● Run badge and app.js reconciles + polls while running', async () => {
  const rail = await importSessionRail();
  const dom = makeFakeDom();
  try {
    const sessions = [{ id: 's-a', title: 'Antigravity Solve', mode: 'solve', running: true }];
    assert.equal(rail.railHasRunning(sessions), true);

    // Before reconciliation, the row renders ● Run.
    const listEl = dom.makeEl('nav');
    rail.renderSessionRailList(listEl, { sessions, activeSessionId: 's-a' });
    assert.ok(listEl.children[0].children[0].innerHTML.includes('● Run'), 'expected ● Run before reconcile');

    // Reconcile clears running and is idempotent on second call.
    assert.equal(rail.reconcileRunning(sessions, 's-a', false), true);
    assert.equal(sessions[0].running, false);
    assert.equal(rail.reconcileRunning(sessions, 's-a', false), false);
    assert.equal(rail.railHasRunning(sessions), false);

    // After reconciliation, ● Run badge is gone.
    rail.renderSessionRailList(listEl, { sessions, activeSessionId: 's-a' });
    assert.ok(!listEl.children[0].children[0].innerHTML.includes('● Run'), 'expected ● Run cleared after reconcile');

    // Source guard: app.js reconciles on selectSession and schedules follow-up refresh while running.
    const appSrc = fs.readFileSync(path.join(assetsDir, 'app.js'), 'utf8');
    assert.ok(appSrc.includes('reconcileRunning(state.sessions, id, sess.running)'));
    assert.ok(appSrc.includes('railHasRunning(state.sessions)'));
    assert.match(appSrc, /setTimeout\(refreshSessionList,\s*5000\)/);
  } finally {
    dom.restore();
  }
});
