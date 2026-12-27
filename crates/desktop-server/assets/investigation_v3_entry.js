// Extracted V3 source detection predicates and V4 entry card host controller
// from investigation_v3_shell.js (zero-behaviour split to keep modules <= 600 lines).

import { renderInvestigationEntry } from './investigation_entry.js';
import { filterResultNodes } from './investigation_results.js';

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = String(text);
  return node;
}

export function isTexFileName(name) {
  const s = String(name || '').trim().toLowerCase();
  return /\.(tex|ltx|tgz|zip)$/.test(s) || s.endsWith('.tar.gz');
}

export function isTexSource(source) {
  if (!source || typeof source !== 'object') return false;
  if (String(source.format || '').toLowerCase() === 'tex') return true;
  if (/\.(tex|ltx)$/i.test(String(source.primary_path || ''))) return true;
  const files = Array.isArray(source.files) ? source.files : [];
  const assembled = source.assembled_path ? String(source.assembled_path) : null;
  return files.some((rel) => {
    const path = String(rel || '');
    if (assembled && path === assembled && path !== source.primary_path) return false;
    return /\.(tex|ltx)$/i.test(path);
  });
}

export function isSkeletonFileName(name) {
  return isTexFileName(name) || /\.pdf$/i.test(String(name || '').trim());
}

export function isSkeletonSource(source) {
  if (isTexSource(source)) return true;
  if (!source || typeof source !== 'object') return false;
  if (String(source.status || '') === 'empty_text_layer') return false;
  return String(source.format || '').toLowerCase() === 'pdf';
}

export function pickInitialNodeTag(mapview) {
  const results = filterResultNodes(mapview?.nodes, 'results');
  if (results.length > 0) return results[0].id;
  const defs = filterResultNodes(mapview?.nodes, 'definitions');
  if (defs.length > 0) return defs[0].id;
  const eqs = filterResultNodes(mapview?.nodes, 'equations');
  if (eqs.length > 0) return eqs[0].id;
  const first = Array.isArray(mapview?.nodes) ? mapview.nodes[0] : null;
  return first?.id || null;
}

function hasConnectedModels(detail) {
  const providers = Array.isArray(detail?.providers) ? detail.providers : [];
  return providers.some((p) => Array.isArray(p?.models) && p.models.length > 0);
}

export function createEntryCardHost({ apiMod, getActiveSessionId }) {
  let entryHost = null;
  let entryCtrl = null;
  let entrySessionId = null;
  let latestHooks = null;
  let stopModelsWatch = null;

  const ensureModelsWatch = () => {
    if (stopModelsWatch) return;
    const onModelsUpdated = (ev) => {
      if (!entryCtrl || entryHost?.hidden) return;
      const connected = ev?.detail ? hasConnectedModels(ev.detail) : Boolean(latestHooks?.isModelConnected?.());
      entryCtrl.setModelConnected?.(connected || Boolean(latestHooks?.isModelConnected?.()));
    };
    const docTarget = typeof document !== 'undefined' && typeof document.addEventListener === 'function' ? document : null;
    const winTarget = typeof window !== 'undefined' && typeof window.addEventListener === 'function' ? window : null;
    docTarget?.addEventListener('research:models-updated', onModelsUpdated);
    winTarget?.addEventListener('research:models-updated', onModelsUpdated);
    stopModelsWatch = () => {
      docTarget?.removeEventListener?.('research:models-updated', onModelsUpdated);
      winTarget?.removeEventListener?.('research:models-updated', onModelsUpdated);
    };
  };

  return function ensureEntryCard(sessionId, show, hooks) {
    latestHooks = hooks || latestHooks;
    if (typeof document === 'undefined') return;
    const setupEl = document.getElementById('investigation-setup');
    if (!setupEl || !setupEl.parentNode) return;
    if (!entryHost) {
      entryHost = el('div', 'inv-v4-entry-host');
      entryHost.id = 'investigation-v4-entry';
      setupEl.parentNode.insertBefore(entryHost, setupEl);
    }
    if (!show) {
      entryHost.hidden = true;
      return;
    }
    entryHost.hidden = false;
    ensureModelsWatch();
    if (entrySessionId === sessionId && entryCtrl) {
      entryCtrl.setModelConnected?.(Boolean(hooks?.isModelConnected?.()));
      return;
    }
    entrySessionId = sessionId;
    const pollJob = async (jobId) => {
      for (let i = 0; i < 120; i += 1) {
        if (entryCtrl !== ctrl || getActiveSessionId() !== sessionId) break;
        const res = await apiMod.getInvestigationOpenStatus(sessionId, jobId);
        if (entryCtrl !== ctrl || getActiveSessionId() !== sessionId) break;
        const snap = res?.job || res;
        entryCtrl?.setSnapshot(snap);
        if (snap?.metadata) entryCtrl?.setMetadata(snap.metadata);
        if (snap?.status && snap.status !== 'running') {
          entryCtrl?.setBusy(false);
          if (snap.status === 'done') await hooks?.refresh?.(sessionId);
          return;
        }
        await new Promise((r) => setTimeout(r, 250));
      }
      ctrl?.setBusy(false);
    };
    const startOpen = async (payload) => {
      entryCtrl?.setBusy(true);
      try {
        const res = await apiMod.openInvestigationPaper(sessionId, payload);
        if (entryCtrl !== ctrl || getActiveSessionId() !== sessionId) return ctrl?.setBusy(false);
        const snap = res?.job || res;
        entryCtrl?.setSnapshot(snap);
        if (snap?.metadata) entryCtrl?.setMetadata(snap.metadata);
        if (snap?.status === 'running' && (res?.job_id || snap?.job_id)) {
          await pollJob(res.job_id || snap.job_id);
        } else {
          entryCtrl?.setBusy(false);
          if (snap?.status === 'done') await hooks?.refresh?.(sessionId);
        }
      } catch (err) {
        ctrl?.setBusy(false);
        ctrl?.setSnapshot({ status: 'failed', error: err?.message || 'Could not open paper' });
      }
    };
    entryCtrl?.destroy?.();
    const ctrl = renderInvestigationEntry(entryHost, {
      identifierDraft: hooks?.identifierDraft,
      modelConnected: Boolean(hooks?.isModelConnected?.()),
      onOpenInput: (payload) => { void startOpen(payload); },
      onOpenLibraryKey: (key) => { void startOpen({ library_key: key }); },
      separateFileInput: true,
      onRequestFile: () => document.getElementById('investigation-file')?.click?.(),
      onUploadFile: (file) => hooks?.stagePaperFile?.(file),
    });
    entryCtrl = ctrl;
    void apiMod.listLibraryPapers?.({ limit: '5' })?.then((res) => {
      if (entrySessionId === sessionId) {
        const raw = res?.papers || res?.items || [];
        entryCtrl?.setRecentPapers(raw.map((p) => p?.paper || p));
      }
    }).catch(() => {});
  };
}
