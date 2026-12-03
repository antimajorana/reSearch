// Global Paper Library & Synced Sources modal controller (QA-52).
// Plain ES module; zero innerHTML writes.
import { mountLibraryPane } from './library.js';

let docRef = null;
let dialogEl = null;
let hostEl = null;
let openBtnEl = null;
let closeBtnEl = null;
let moreMenuEl = null;
let mountedPane = null;
let lastFocus = null;
let skipFocusRestore = false;
let restorePending = false;
let mountPaneFn = mountLibraryPane;
let getRailFn = () => globalThis.__reSearchSessionRail;

function resolveOpener() {
  const active = docRef?.activeElement;
  if (
    active &&
    moreMenuEl &&
    (active === moreMenuEl || active.closest?.('#rail-more-menu') === moreMenuEl || moreMenuEl.contains?.(active))
  ) {
    return moreMenuEl.querySelector?.('summary') || docRef.querySelector?.('#rail-more-menu > summary') || openBtnEl;
  }
  return active || openBtnEl;
}

// Runs once per open. closeLibraryDialog calls it in the same task as close(): the async 'close'
// event can land after the next task (Playwright's activeElement check), and native <dialog> focus
// return cannot help because the opener sits inside the now-collapsed More menu.
function restoreFocus() {
  if (!dialogEl || dialogEl.open || !restorePending) return;
  restorePending = false;
  if (skipFocusRestore) {
    skipFocusRestore = false;
    lastFocus = null;
    return;
  }
  const summary = moreMenuEl?.querySelector?.('summary') || docRef?.querySelector?.('#rail-more-menu > summary');
  for (const node of [lastFocus, summary, openBtnEl, docRef?.getElementById?.('composer-input')]) {
    if (!node || typeof node.focus !== 'function' || node.isConnected === false) continue;
    node.focus();
    if (!docRef || docRef.activeElement === node) break;
  }
  lastFocus = null;
}

export function closeLibraryDialog({ restore = true } = {}) {
  if (!dialogEl) return;
  skipFocusRestore = !restore;
  if (typeof dialogEl.close === 'function') {
    if (dialogEl.open) dialogEl.close();
    restoreFocus();
    return;
  }
  dialogEl.open = false;
  dialogEl.removeAttribute?.('open');
  restoreFocus();
}

export function openLibraryDialog() {
  if (!dialogEl) return;
  skipFocusRestore = false;
  const opener = resolveOpener();
  if (moreMenuEl) {
    moreMenuEl.open = false;
    moreMenuEl.removeAttribute?.('open');
  }
  if (!dialogEl.open) {
    lastFocus = opener;
    restorePending = true;
    if (typeof dialogEl.showModal === 'function') {
      dialogEl.showModal();
    } else {
      dialogEl.open = true;
      dialogEl.setAttribute?.('open', '');
    }
  }
  if (closeBtnEl && typeof closeBtnEl.focus === 'function') closeBtnEl.focus();

  if (!mountedPane && hostEl) {
    mountedPane = mountPaneFn(hostEl, {
      getSessionTitle: (sid) => getRailFn()?.getSessionTitle?.(sid) || '',
      getActiveSessionId: () => getRailFn()?.getActiveSessionId?.() || '',
      getActiveSessionMode: () => getRailFn()?.getActiveSessionMode?.() || '',
      onOpenSession: (sid) => {
        closeLibraryDialog({ restore: false });
        getRailFn()?.selectById?.(sid, { focus: true });
      },
    });
  } else if (mountedPane && typeof mountedPane.loadPapers === 'function') {
    void mountedPane.loadPapers().catch(() => {});
  }
}

export function initLibraryDialog(deps = {}) {
  docRef = deps.document || (typeof document !== 'undefined' ? document : null);
  mountPaneFn = typeof deps.mountLibraryPane === 'function' ? deps.mountLibraryPane : mountLibraryPane;
  getRailFn = typeof deps.getRail === 'function' ? deps.getRail : () => globalThis.__reSearchSessionRail;
  mountedPane = null;
  lastFocus = null;
  restorePending = false;
  if (!docRef || typeof docRef.getElementById !== 'function') return null;

  dialogEl = docRef.getElementById('library-dialog');
  hostEl = docRef.getElementById('library-dialog-host');
  openBtnEl = docRef.getElementById('open-library-btn');
  closeBtnEl = docRef.getElementById('library-close-btn');
  moreMenuEl = docRef.getElementById('rail-more-menu');

  if (openBtnEl && !openBtnEl.__libraryDialogBound) {
    openBtnEl.__libraryDialogBound = true;
    openBtnEl.addEventListener('click', () => openLibraryDialog());
  }
  if (closeBtnEl && !closeBtnEl.__libraryDialogBound) {
    closeBtnEl.__libraryDialogBound = true;
    closeBtnEl.addEventListener('click', () => closeLibraryDialog());
  }
  if (dialogEl && !dialogEl.__libraryDialogBound) {
    dialogEl.__libraryDialogBound = true;
    dialogEl.addEventListener('click', (ev) => {
      if (ev.target === dialogEl) closeLibraryDialog();
    });
    // Escape: close through closeLibraryDialog so focus returns synchronously (see restoreFocus).
    dialogEl.addEventListener('cancel', (ev) => { ev.preventDefault?.(); closeLibraryDialog(); });
    dialogEl.addEventListener('close', () => restoreFocus());
  }
  return { open: openLibraryDialog, close: closeLibraryDialog };
}

if (typeof document !== 'undefined' && typeof document.getElementById === 'function') {
  if (document.readyState === 'loading' && typeof document.addEventListener === 'function') {
    document.addEventListener('DOMContentLoaded', () => initLibraryDialog(), { once: true });
  } else {
    initLibraryDialog();
  }
}
