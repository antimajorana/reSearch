import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const crateRoot = path.resolve(__dirname, '..');
export const assetsDir = path.join(crateRoot, 'assets');

export async function importSessionRail() {
  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
  const src = fs
    .readFileSync(path.join(assetsDir, 'session_rail.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/rich_render.js'", richUrl);
  return import(`data:text/javascript;base64,${Buffer.from(src).toString('base64')}`);
}

export function makeStageDom() {
  let innerHtmlWrites = 0;
  const byId = new Map();

  const makeEl = (tag = 'div', ns = null) => {
    let text = '';
    let html = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const el = {
      tagName: String(tag).toUpperCase(),
      namespaceURI: ns,
      id: '',
      ownerDocument: null,
      parentNode: null,
      dataset: {},
      style: {},
      children: [],
      options: [],
      type: '',
      value: '',
      placeholder: '',
      title: '',
      hidden: false,
      disabled: false,
      checked: false,
      selected: false,
      rows: 0,
      tabIndex: 0,
      get firstChild() { return this.children[0] || null; },
      get firstElementChild() { return this.children[0] || null; },
      get className() { return [...classes].join(' '); },
      set className(v) {
        classes.clear();
        for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c);
      },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        toggle: (c, force) => {
          const on = force === undefined ? !classes.has(c) : Boolean(force);
          if (on) classes.add(c); else classes.delete(c);
          return on;
        },
        contains: (c) => classes.has(c),
      },
      get textContent() {
        return this.children.length ? this.children.map((c) => c.textContent ?? '').join('') : text;
      },
      set textContent(v) { this.children = []; text = String(v ?? ''); html = ''; },
      get innerHTML() { return html; },
      set innerHTML(v) { innerHtmlWrites += 1; this.children = []; html = String(v ?? ''); },
      setAttribute(k, v) {
        attrs.set(String(k), String(v));
        if (k === 'id') { this.id = String(v); byId.set(this.id, this); }
        if (k === 'class') this.className = v;
      },
      getAttribute(k) { return attrs.has(String(k)) ? attrs.get(String(k)) : null; },
      removeAttribute(k) { attrs.delete(String(k)); },
      append(...nodes) {
        for (const n of nodes) {
          if (n && typeof n === 'object') {
            if (n.parentNode && typeof n.remove === 'function') n.remove();
            n.parentNode = this;
          }
          this.children.push(n);
          if (this.tagName === 'SELECT' && n?.tagName === 'OPTION' && (!this.value || n.selected)) this.options.push(n);
        }
      },
      prepend(...nodes) {
        for (const n of nodes) if (n && typeof n === 'object') n.parentNode = this;
        this.children.unshift(...nodes);
      },
      appendChild(n) { this.append(n); return n; },
      removeChild(n) {
        const idx = this.children.indexOf(n);
        if (idx >= 0) { this.children.splice(idx, 1); if (n && typeof n === 'object') n.parentNode = null; }
        return n;
      },
      remove() {
        if (this.parentNode && typeof this.parentNode.removeChild === 'function') this.parentNode.removeChild(this);
      },
      replaceChildren(...nodes) {
        for (const c of this.children) if (c && typeof c === 'object') c.parentNode = null;
        this.children = [];
        this.options = [];
        text = '';
        html = '';
        this.append(...nodes);
      },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      async dispatchAsync(type, event = {}) {
        const ev = { target: this, preventDefault() {}, stopPropagation() {}, ...event };
        for (const fn of listeners.get(type) || []) await fn(ev);
      },
      dispatch(type, event = {}) {
        const ev = { target: this, preventDefault() {}, stopPropagation() {}, ...event };
        for (const fn of listeners.get(type) || []) fn(ev);
      },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        const out = [];
        const match = (n) => {
          if (!n || !n.tagName) return false;
          if (sel.startsWith('#')) return n.id === sel.slice(1);
          if (sel.startsWith('.')) return n.classList.contains(sel.slice(1));
          const attr = sel.match(/^([a-zA-Z0-9_-]+)?\[([^=\]]+)(?:="?([^"\]]*)"?)?\]$/);
          if (attr) {
            if (attr[1] && n.tagName !== attr[1].toUpperCase()) return false;
            const val = n.getAttribute(attr[2]);
            return attr[3] === undefined ? val !== null : val === attr[3];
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

  const head = makeEl('head');
  const shell = makeEl('div');
  shell.setAttribute('id', 'app-shell');
  const homeExplore = makeEl('div');
  homeExplore.setAttribute('id', 'home-explore-card');
  homeExplore.hidden = true;
  const exploreStage = makeEl('div');
  exploreStage.setAttribute('id', 'explore-session-stage');
  exploreStage.hidden = true;
  const solveStage = makeEl('div');
  solveStage.setAttribute('id', 'solve-session-stage');
  solveStage.hidden = true;
  const activeTitle = makeEl('h1');
  activeTitle.setAttribute('id', 'active-session-title');

  const prevDoc = globalThis.document;
  const prevStages = globalThis.__reSearchModeStages;
  const docListeners = new Map();
  const doc = {
    head,
    createElement: (tag) => { const n = makeEl(tag, null); n.ownerDocument = doc; return n; },
    createElementNS: (ns, tag) => { const n = makeEl(tag, ns); n.ownerDocument = doc; return n; },
    createTextNode: (txt) => { const n = makeEl('#text', null); n.textContent = String(txt ?? ''); n.ownerDocument = doc; return n; },
    getElementById: (id) => byId.get(id) || null,
    querySelector: (sel) => head.querySelector(sel) || shell.querySelector(sel) || null,
    addEventListener: (t, fn) => { if (!docListeners.has(t)) docListeners.set(t, []); docListeners.get(t).push(fn); },
    removeEventListener: (t, fn) => { if (docListeners.has(t)) docListeners.set(t, docListeners.get(t).filter((f) => f !== fn)); },
    dispatchEvent: (ev) => { for (const fn of docListeners.get(ev?.type) || []) fn(ev); },
  };
  for (const n of [head, shell, homeExplore, exploreStage, solveStage, activeTitle]) n.ownerDocument = doc;
  globalThis.document = doc;

  return {
    makeEl,
    byId,
    shell,
    homeExplore,
    exploreStage,
    solveStage,
    activeTitle,
    resetInnerHtmlCount() { innerHtmlWrites = 0; },
    get innerHtmlWrites() { return innerHtmlWrites; },
    restore() {
      globalThis.document = prevDoc;
      globalThis.__reSearchModeStages = prevStages;
    },
  };
}
