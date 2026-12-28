// Top-bar session menu, mode-aware chrome deduplication, Canvas tab switching,
// theme/health helpers, and postMessage bridge (extracted from app.js).
import { renderRichInline } from './rich_render.js';

const CANVAS_TABS = [
  ['tab-latex', 'panel-latex'],
  ['tab-dag', 'panel-dag'],
  ['tab-sources', 'panel-sources'],
  ['tab-sidetalk', 'panel-sidetalk'],
];

export function normalizeSessionMode(raw) {
  const norm = String(raw || '').trim().toLowerCase();
  if (norm === 'solve') return 'solve';
  if (norm === 'investigation' || norm === 'investigate') return 'investigate';
  if (norm === 'explore') return 'explore';
  return 'research';
}

export function isCanvasAllowedForMode(mode) {
  return normalizeSessionMode(mode) === 'research';
}

export function isPipelineAllowedForMode(mode) {
  return normalizeSessionMode(mode) === 'research';
}

export function applyTheme(theme, themeToggleEl, state) {
  const next = theme === 'dark' ? 'dark' : 'light';
  if (state) state.theme = next;
  document.documentElement.classList.add('theme-switching');
  document.documentElement.setAttribute('data-theme', next);
  void document.documentElement.offsetHeight;
  document.documentElement.classList.remove('theme-switching');
  if (themeToggleEl) themeToggleEl.textContent = next === 'dark' ? 'Light' : 'Dark';
  try { window.localStorage.setItem('re-search-theme', next); } catch { /* ignore */ }
}

export function restoreTheme(themeToggleEl, state) {
  let saved = 'light';
  try { saved = window.localStorage.getItem('re-search-theme') || 'light'; } catch { /* ignore */ }
  applyTheme(saved === 'dark' ? 'dark' : 'light', themeToggleEl, state);
}

export async function checkHealth(apiMod, healthBadgeEl) {
  try {
    const h = await apiMod.getHealth();
    if (healthBadgeEl && h && h.ok) {
      healthBadgeEl.textContent = `v${h.version || '0.0.1'}`;
      healthBadgeEl.className = 'badge ok';
    }
  } catch {
    if (healthBadgeEl) {
      healthBadgeEl.textContent = 'Offline';
      healthBadgeEl.className = 'badge warn';
    }
  }
}

export function renderMissingLaunchTokenError() {
  const wrap = document.createElement('div');
  wrap.style.cssText = 'max-width:34rem;margin:18vh auto;padding:0 1.5rem;font:16px/1.5 system-ui,sans-serif';
  const heading = document.createElement('h1');
  heading.style.fontSize = '1.4rem';
  heading.textContent = 'This tab has no launch token';
  const body = document.createElement('p');
  body.append(
    document.createTextNode('re:Search only talks to the tab it opened. Close this tab and start re:Search again ('),
  );
  const cmd = document.createElement('code');
  cmd.textContent = 're-search desktop';
  body.append(
    cmd,
    document.createTextNode(' or the Start menu shortcut), or switch back to the window it opened.'),
  );
  wrap.append(heading, body);
  document.body.replaceChildren(wrap);
}

function visibleCanvasTabs() {
  return CANVAS_TABS
    .map(([tId]) => document.getElementById(tId))
    .filter((tab) => tab && !tab.hidden);
}

function resolveAvailableTabId(requestedId) {
  const reqEl = document.getElementById(requestedId);
  if (reqEl && !reqEl.hidden) return requestedId;
  const fallback = visibleCanvasTabs()[0];
  return fallback ? fallback.id : 'tab-latex';
}

function setActiveCanvasTabState(activeTabId) {
  const targetId = resolveAvailableTabId(activeTabId);
  for (const [tId, pId] of CANVAS_TABS) {
    const tEl = document.getElementById(tId);
    const pEl = document.getElementById(pId);
    const active = tId === targetId && !tEl?.hidden;
    if (tEl) {
      tEl.classList.toggle('is-active', active);
      tEl.setAttribute('aria-selected', active ? 'true' : 'false');
      tEl.tabIndex = active ? 0 : -1;
    }
    pEl?.classList.toggle('is-active', active);
  }
  return targetId;
}

export function activateCanvasTab(activeTabId, opts = {}) {
  const shell = opts.shell || document.getElementById('app-shell');
  const currentMode = normalizeSessionMode(opts.mode ?? shell?.getAttribute?.('data-session-mode') ?? 'research');
  if (!isCanvasAllowedForMode(currentMode)) return null;
  const targetId = setActiveCanvasTabState(activeTabId);
  const openDrawer = opts.openDrawer !== false;
  const openingOverlay = openDrawer
    && typeof window !== 'undefined'
    && window.innerWidth <= 1120
    && shell?.getAttribute('data-canvas-open') === 'false';
  if (openDrawer && typeof opts.setDrawerOpen === 'function') {
    opts.setDrawerOpen('canvas', true);
  }
  if (openingOverlay) document.getElementById(targetId)?.focus();
  if (targetId === 'tab-dag' && typeof opts.onDagShown === 'function') opts.onDagShown();
  return targetId;
}

export function wireCanvasTabs(opts = {}) {
  const tabs = Array.from(document.querySelectorAll('.canvas-tabs [role="tab"]'));
  for (const tab of tabs) {
    tab.addEventListener('click', () => activateCanvasTab(tab.id, opts));
    tab.addEventListener('keydown', (ev) => {
      const visible = visibleCanvasTabs();
      const idx = visible.indexOf(tab);
      if (idx < 0 || visible.length <= 1) return;
      let nextIdx = -1;
      if (ev.key === 'ArrowRight') nextIdx = (idx + 1) % visible.length;
      else if (ev.key === 'ArrowLeft') nextIdx = (idx - 1 + visible.length) % visible.length;
      else if (ev.key === 'Home') nextIdx = 0;
      else if (ev.key === 'End') nextIdx = visible.length - 1;
      if (nextIdx < 0) return;
      ev.preventDefault();
      const next = visible[nextIdx];
      activateCanvasTab(next.id, opts);
      next.focus();
    });
  }
}

export function syncCanvasForMode(mode, opts = {}) {
  const norm = normalizeSessionMode(mode);
  const allowCanvas = isCanvasAllowedForMode(norm);
  const shell = opts.shell || document.getElementById('app-shell');
  const canvasToggle = document.getElementById('canvas-toggle');
  const canvasDrawer = document.getElementById('canvas-drawer');
  const canvasResizer = document.getElementById('canvas-resizer');

  if (canvasToggle) {
    canvasToggle.hidden = !allowCanvas;
    if (!allowCanvas) canvasToggle.setAttribute('aria-hidden', 'true');
    else canvasToggle.removeAttribute('aria-hidden');
  }
  if (canvasDrawer) {
    canvasDrawer.hidden = !allowCanvas;
    if (!allowCanvas) canvasDrawer.inert = true;
    else canvasDrawer.inert = shell?.getAttribute('data-canvas-open') !== 'true';
  }
  if (canvasResizer) canvasResizer.hidden = !allowCanvas;
  if (!allowCanvas) {
    opts.setDrawerOpen?.('canvas', false);
  }

  const hideDag = !allowCanvas;
  const dagTab = document.getElementById('tab-dag');
  const dagPanel = document.getElementById('panel-dag');
  if (dagTab) {
    dagTab.hidden = hideDag;
    if (hideDag) dagTab.setAttribute('aria-hidden', 'true');
    else dagTab.removeAttribute('aria-hidden');
  }
  const dagWasActive = Boolean(
    dagTab?.classList?.contains('is-active')
    || dagTab?.getAttribute('aria-selected') === 'true'
    || dagPanel?.classList?.contains('is-active'),
  );
  if (hideDag && dagWasActive) {
    setActiveCanvasTabState('tab-latex');
  }
}

export function syncModeChrome(mode, opts = {}) {
  const norm = normalizeSessionMode(mode);
  const shell = opts.shell || document.getElementById('app-shell');
  shell?.setAttribute('data-session-mode', norm);
  syncCanvasForMode(norm, { ...opts, shell });

  const hidePipeline = !isPipelineAllowedForMode(norm);
  const pipelineBar = document.getElementById('pipeline-bar');
  if (pipelineBar && hidePipeline) pipelineBar.hidden = true;

  // Solve, Investigate, and Explore own status via RunBar; keep topbar pill/pipeline in Research only.
  const statusPill = document.getElementById('stream-status-pill');
  if (statusPill) statusPill.hidden = hidePipeline;

  return norm;
}

function syncMenuExpanded(menuEl, triggerEl) {
  const trigger = triggerEl || menuEl?.querySelector?.('summary')
    || (typeof document !== 'undefined' ? document.getElementById('topbar-session-menu-btn') : null);
  trigger?.setAttribute?.('aria-expanded', menuEl?.open ? 'true' : 'false');
}

export function closeTopbarSessionMenu(menuEl, triggerEl = null) {
  if (!menuEl) return;
  menuEl.open = false;
  syncMenuExpanded(menuEl, triggerEl);
}

export function renderTopbarSessionTitle(titleEl, rawTitle, opts = {}) {
  if (!titleEl) return '';
  const raw = String(rawTitle ?? '').trim();
  const text = raw || 'New research';
  if (titleEl.dataset) titleEl.dataset.rawTitle = raw;
  return renderRichInline(titleEl, text, opts);
}

const menuSessions = new WeakMap();

export function syncTopbarSessionMenu(els, sess) {
  const { menuEl, triggerEl, titleRenameBtn, archiveBtn, deleteBtn, titleEl, renderOpts, skipTitle } = els || {};
  const headerEl = titleEl || (typeof document !== 'undefined'
    ? (document.getElementById('active-session-title') || document.getElementById('session-title'))
    : null);
  if (headerEl) {
    if (!skipTitle) renderTopbarSessionTitle(headerEl, sess ? (sess.title || sess.id) : 'New research', renderOpts);
    headerEl.title = sess ? 'Double-click to rename chat' : '';
  }
  if (!sess) {
    if (menuEl) {
      menuEl.hidden = true;
      menuSessions.delete(menuEl);
      closeTopbarSessionMenu(menuEl, triggerEl);
    }
    if (titleRenameBtn) titleRenameBtn.hidden = true;
    if (archiveBtn) archiveBtn.hidden = true;
    if (deleteBtn) deleteBtn.hidden = true;
    return;
  }
  if (menuEl) {
    menuEl.hidden = false;
    if (menuSessions.get(menuEl) !== sess.id) {
      menuSessions.set(menuEl, sess.id);
      closeTopbarSessionMenu(menuEl, triggerEl);
    }
  }
  if (titleRenameBtn) {
    titleRenameBtn.hidden = false;
  }
  if (archiveBtn) {
    archiveBtn.hidden = false;
    const title = sess.archived ? 'Restore chat to Active' : 'Archive this chat';
    archiveBtn.textContent = sess.archived ? 'Restore chat' : 'Archive chat';
    archiveBtn.title = title;
    archiveBtn.setAttribute('aria-label', title);
  }
  if (deleteBtn) {
    deleteBtn.hidden = false;
    deleteBtn.textContent = 'Delete chat';
    deleteBtn.title = 'Delete this chat';
    deleteBtn.setAttribute('aria-label', 'Delete this chat');
  }
}

export function initTopbarSessionMenu({ menuEl, triggerEl, archiveBtn, deleteBtn, onArchive, onDelete }) {
  const close = (restoreFocus = false) => {
    if (!menuEl || !menuEl.open) return;
    closeTopbarSessionMenu(menuEl, triggerEl);
    if (restoreFocus) triggerEl?.focus();
  };

  if (archiveBtn) {
    archiveBtn.addEventListener('click', () => {
      close(false);
      onArchive?.();
    });
  }
  if (deleteBtn) {
    deleteBtn.addEventListener('click', () => {
      close(false);
      onDelete?.();
    });
  }
  if (!menuEl) return;

  syncMenuExpanded(menuEl, triggerEl);
  menuEl.addEventListener('toggle', () => syncMenuExpanded(menuEl, triggerEl));

  const menuItems = () => [archiveBtn, deleteBtn].filter((btn) => btn && !btn.hidden);

  menuEl.addEventListener('keydown', (ev) => {
    if (!menuEl.open) return;
    if (ev.key === 'Escape') {
      ev.preventDefault();
      ev.stopPropagation();
      close(true);
      return;
    }
    const items = menuItems();
    if (!items.length) return;
    const idx = items.indexOf(document.activeElement);
    if (ev.key === 'ArrowDown') {
      ev.preventDefault();
      items[(idx + 1) % items.length]?.focus();
    } else if (ev.key === 'ArrowUp') {
      ev.preventDefault();
      items[(idx <= 0 ? items.length - 1 : idx - 1)]?.focus();
    } else if (ev.key === 'Home') {
      ev.preventDefault();
      items[0]?.focus();
    } else if (ev.key === 'End') {
      ev.preventDefault();
      items[items.length - 1]?.focus();
    }
  });

  menuEl.addEventListener('focusout', (ev) => {
    if (menuEl.open && ev.relatedTarget && !menuEl.contains(ev.relatedTarget)) {
      close(false);
    }
  });

  const outside = (ev) => {
    if (menuEl.open && !menuEl.contains(ev.target)) close(false);
  };
  for (const t of ['pointerdown', 'click', 'focusin']) {
    document.addEventListener(t, outside, true);
  }
}

let activeRenameHandler = null;
let activeRenameOpener = null;
const wiredRenameDialogs = new WeakSet();

export function openRenameSessionModal({ currentTitle = '', onSave }) {
  const menu = document.getElementById('topbar-session-menu');
  const active = document.activeElement;
  const opener = (menu && active && menu.contains?.(active))
    ? document.getElementById('topbar-session-menu-btn')
    : (active && active !== document.body ? active : null);
  closeTopbarSessionMenu(menu);
  const dlg = document.getElementById('rename-session-dialog');
  const form = document.getElementById('rename-session-form');
  const input = document.getElementById('rename-session-input');
  const status = document.getElementById('rename-dialog-status');
  const saveBtn = document.getElementById('rename-save-btn');
  const closeBtn = document.getElementById('rename-close-btn');
  const cancelBtn = document.getElementById('rename-cancel-btn');

  if (!dlg || typeof dlg.showModal !== 'function' || !form || !input) {
    const raw = typeof window !== 'undefined' ? window.prompt?.('Rename chat', currentTitle) : null;
    if (raw === null || raw === undefined) return;
    const next = String(raw).replace(/\s+/g, ' ').trim();
    if (!next || [...next].length > 120 || next === String(currentTitle).trim()) return;
    void Promise.resolve(onSave?.(next)).catch((err) => { window.alert?.(err?.message || 'Could not rename chat.'); });
    return;
  }

  activeRenameOpener = opener;
  activeRenameHandler = async (nextTitle) => {
    const clean = String(nextTitle ?? '').replace(/\s+/g, ' ').trim();
    if (!clean) {
      if (status) status.textContent = 'Enter a non-empty title.';
      input.focus();
      return;
    }
    if ([...clean].length > 120) {
      if (status) status.textContent = 'Title must be 120 characters or fewer.';
      input.focus();
      return;
    }
    if (saveBtn) saveBtn.disabled = true;
    if (status) status.textContent = '';
    try {
      await onSave?.(clean);
      dlg.close();
    } catch (err) {
      if (status) status.textContent = err?.message || 'Could not rename chat.';
    } finally {
      if (saveBtn) saveBtn.disabled = false;
    }
  };

  if (!wiredRenameDialogs.has(dlg)) {
    wiredRenameDialogs.add(dlg);
    const closeDlg = () => { if (dlg.open) dlg.close(); };
    closeBtn?.addEventListener('click', closeDlg);
    cancelBtn?.addEventListener('click', closeDlg);
    dlg.addEventListener('click', (ev) => { if (ev.target === dlg) closeDlg(); });
    dlg.addEventListener('close', () => {
      const target = activeRenameOpener;
      activeRenameOpener = null;
      if (target && !target.hidden && target.isConnected !== false) target.focus?.();
    });
    form.addEventListener('submit', (ev) => {
      ev.preventDefault();
      void activeRenameHandler?.(input.value);
    });
  }

  if (status) status.textContent = '';
  input.value = String(currentTitle ?? '');
  if (!dlg.open) dlg.showModal();
  input.focus();
  input.select?.();
}

export function runRenameSessionAction({ api, sess, titleEl, bumpTitleRevision, renderMathTextInto, refreshSessionList, showToast }) {
  if (!sess?.id) return;
  const rawTitle = (titleEl?.dataset?.rawTitle || '').trim() || sess.title || sess.id;
  openRenameSessionModal({
    currentTitle: rawTitle,
    onSave: async (nextTitle) => {
      const res = await api.renameSession(sess.id, nextTitle);
      const savedTitle = res?.title || nextTitle;
      sess.title = savedTitle;
      bumpTitleRevision?.();
      if (titleEl?.dataset) titleEl.dataset.rawTitle = savedTitle;
      renderMathTextInto?.(titleEl, savedTitle);
      if (titleEl) titleEl.title = 'Double-click to rename chat';
      await refreshSessionList?.();
      showToast?.(`Renamed chat to "${savedTitle}"`);
    },
  });
}

export function closeSessionPopovers(el) {
  closeTopbarSessionMenu(el.topbarSessionMenu);
  const conventions = document.getElementById('conventions-popover');
  if (conventions) conventions.hidden = true;
}

export function wireSecondaryShellControls({ el, state, setDrawerOpen, onHome, onSearch, onRename, onArchive, onDelete, onRevokeGrants }) {
  const goHome = () => {
    if (window.innerWidth <= 780) setDrawerOpen('rail', false);
    setDrawerOpen('canvas', false);
    onHome?.();
    el.sessionTitle?.focus();
  };
  document.getElementById('research-home')?.addEventListener('click', goHome);
  document.getElementById('topbar-home')?.addEventListener('click', goHome);
  el.railToggle?.addEventListener('click', () => {
    const open = el.shell.getAttribute('data-rail-open') === 'false';
    setDrawerOpen('rail', open);
    if (open && window.innerWidth <= 780) {
      const target = [document.getElementById('new-investigation-btn'), el.railClose, el.newBtn]
        .find((n) => n && !n.hidden && !n.disabled && !n.closest?.('details:not([open])'));
      target?.focus?.();
    }
  });
  el.railClose?.addEventListener('click', () => { setDrawerOpen('rail', false); el.railToggle?.focus(); });
  el.canvasClose?.addEventListener('click', () => { setDrawerOpen('canvas', false); el.canvasToggle?.focus(); });
  el.themeToggle?.addEventListener('click', () => applyTheme(state.theme === 'dark' ? 'light' : 'dark', el.themeToggle, state));
  el.sessionSearch?.addEventListener('input', () => {
    state.sessionQuery = el.sessionSearch.value.trim().toLowerCase();
    onSearch?.();
  });
  if (el.wsPill) { el.wsPill.style.cursor = 'pointer'; el.wsPill.addEventListener('click', () => el.wsBtn?.click()); }
  el.topbarTitleRenameBtn?.addEventListener('click', () => onRename?.());
  el.sessionTitle?.addEventListener('dblclick', () => { if (state?.activeSessionId) onRename?.(); });
  initTopbarSessionMenu({
    menuEl: el.topbarSessionMenu, triggerEl: el.topbarSessionMenuBtn,
    archiveBtn: el.topbarArchiveBtn, deleteBtn: el.topbarDeleteBtn, onArchive, onDelete,
  });
  el.grantsPill?.addEventListener('click', () => { void onRevokeGrants?.(); });
}

export function wirePostMessageBridge({ onSelectTab, onSetPrompt, onSetTheme }) {
  window.addEventListener('message', (ev) => {
    if (ev.origin && ev.origin !== window.location.origin && ev.origin !== 'null') return;
    const msg = ev.data;
    if (!msg || typeof msg !== 'object') return;
    if (msg.type === 're-search:select-tab' && msg.tab) {
      const shell = document.getElementById('app-shell');
      const mode = shell?.getAttribute('data-session-mode') || 'research';
      if (isCanvasAllowedForMode(mode) && shell?.getAttribute('data-project-overview') !== 'true' && !shell?.getAttribute('data-mode-stage')) {
        onSelectTab?.(msg.tab);
      }
    }
    else if (msg.type === 're-search:set-prompt' && typeof msg.prompt === 'string') onSetPrompt?.(msg.prompt);
    else if (msg.type === 're-search:set-theme' && (msg.theme === 'light' || msg.theme === 'dark')) onSetTheme?.(msg.theme);
  });
}

const EXPLICIT_WORKSPACE_KEY = 're-search-explicit-workspaces';

function readExplicitWorkspaces() {
  try {
    const raw = window?.localStorage?.getItem?.(EXPLICIT_WORKSPACE_KEY);
    const parsed = raw ? JSON.parse(raw) : null;
    return parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? parsed : {};
  } catch { return {}; }
}

export function markExplicitWorkspace(sessionId, wsRoot) {
  const sid = String(sessionId || '').trim(), root = String(wsRoot || '').trim();
  if (!sid || !root) return;
  try {
    const map = readExplicitWorkspaces();
    delete map[sid];
    map[sid] = root;
    const keys = Object.keys(map);
    if (keys.length > 200) for (const oldKey of keys.slice(0, keys.length - 200)) delete map[oldKey];
    window?.localStorage?.setItem?.(EXPLICIT_WORKSPACE_KEY, JSON.stringify(map));
  } catch { /* ignore */ }
}

export function isExplicitWorkspace(sessionId, wsRoot) {
  const sid = String(sessionId || '').trim(), root = String(wsRoot || '').trim();
  if (!sid || !root) return false;
  const saved = readExplicitWorkspaces()[sid];
  return Boolean(typeof saved === 'string' && saved.trim() === root);
}

export function wireModeStageEvents({ onNewExploreMode, onSessionActivated } = {}) {
  document.addEventListener('re-search:new-mode', (ev) => { if (ev?.detail?.mode === 'explore') onNewExploreMode?.(ev.detail); });
  document.addEventListener('re-search:session-activated', (ev) => { if (ev?.detail?.id) onSessionActivated?.(ev.detail); });
}

export function topbarMenuEls(el) {
  return {
    menuEl: el.topbarSessionMenu, triggerEl: el.topbarSessionMenuBtn,
    titleRenameBtn: el.topbarTitleRenameBtn, archiveBtn: el.topbarArchiveBtn, deleteBtn: el.topbarDeleteBtn,
  };
}
