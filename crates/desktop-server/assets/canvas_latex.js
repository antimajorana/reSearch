// Tab 1: LaTeX Manuscript Canvas — file selector, live KaTeX/Markdown preview via rich_render.js,
// patch save, tex_audit, and 1-click export. Draft recovery lives in canvas_latex_draft.js.
import * as api from '/assets/api.js';
import { renderLatexPreview } from '/assets/rich_render.js';
import { createLatexDraftStore } from '/assets/canvas_latex_draft.js';

let fileSelectEl = null;
let editorEl = null;
let previewEl = null;
let lineCountEl = null;
let saveBtn = null;
let reloadBtn = null;
let auditBtn = null;
let auditResultsEl = null;
let fileNoteEl = null;
let currentSessionId = null;
let currentWorkspace = null;
let displayedFile = null;
let fileHash;
let detachedDraft = false;
let recoveryLoad = null;
let workspaceRequest = 0;
let fileRequest = 0;
let originalContent = '';
let editorBaseline = '';
let previewTimer = null;
let notifyFn = () => {};
let onPendingSave;

const draftStore = createLatexDraftStore({
  getSessionId: () => currentSessionId,
  getWorkspace: () => currentWorkspace,
  getDisplayedFile: () => displayedFile,
  isDetachedDraft: () => detachedDraft,
  getFileRequest: () => fileRequest,
  bumpFileRequest: () => { fileRequest += 1; },
  getFileMeta: () => ({ originalContent, editorBaseline, fileHash }),
  getEditorEl: () => editorEl,
  getFileSelectEl: () => fileSelectEl,
  getSaveBtn: () => saveBtn,
  getFileNoteEl: () => fileNoteEl,
  notify: (msg) => notifyFn(msg),
  showFile,
  openDraft,
  refreshWorkspaceFiles,
  setRestoredState(documentKey, draft, detached) {
    displayedFile = documentKey;
    ({ originalContent, editorBaseline, fileHash } = draft);
    detachedDraft = detached;
  },
});

function renderPreviewNow(text) {
  renderLatexPreview(previewEl, text, { path: fileSelectEl?.value || '' });
}

export function initLatexCanvas(opts = {}) {
  notifyFn = opts.onNotify || (() => {});
  onPendingSave = opts.onPendingSave;
  fileSelectEl = document.getElementById('latex-file-select');
  editorEl = document.getElementById('latex-editor');
  previewEl = document.getElementById('latex-preview');
  lineCountEl = document.getElementById('latex-line-count');
  saveBtn = document.getElementById('latex-save-btn');
  reloadBtn = document.getElementById('latex-reload-btn');
  auditBtn = document.getElementById('tex-audit-btn');
  auditResultsEl = document.getElementById('tex-audit-results');
  fileNoteEl = document.getElementById('latex-file-note');

  const start = document.getElementById('latex-start-manuscript');
  start?.addEventListener('click', async () => {
    start.disabled = true;
    try {
      if (await opts.ensureSession()) editorEl?.focus();
    } finally {
      start.disabled = false;
    }
  });
  document.getElementById('latex-restore-draft')?.addEventListener('click', draftStore.restoreSelectedDraft);
  document.getElementById('latex-bind-draft')?.addEventListener('submit', draftStore.bindDetachedDraft);
  document.getElementById('latex-discard-draft')?.addEventListener('click', draftStore.discardSelectedDraft);

  if (editorEl) {
    editorEl.addEventListener('input', () => {
      draftStore.rememberDraft(true);
      updateLineCount();
      clearTimeout(previewTimer);
      previewTimer = setTimeout(() => renderPreviewNow(editorEl.value), 120);
    });
  }

  if (fileSelectEl) {
    fileSelectEl.addEventListener('change', () => {
      if (!currentSessionId) return;
      draftStore.rememberDraft();
      if (fileSelectEl.value) {
        loadLatexFile(currentSessionId, fileSelectEl.value);
      } else {
        fileRequest += 1;
        openDraft('', '', false, null);
      }
    });
  }

  if (saveBtn) saveBtn.addEventListener('click', handleSavePatch);
  reloadBtn?.addEventListener('click', async () => {
    if (!window.confirm('Discard your edits and reload this file from disk?')) return;
    const request = fileRequest;
    const path = fileSelectEl.value || 'draft.tex';
    try {
      const data = await api.getWorkspace(currentSessionId, path);
      if (request !== fileRequest) return;
      draftStore.deleteDraft(displayedFile);
      draftStore.queueRecovery(displayedFile, null);
      if (!fileSelectEl.value) {
        const option = document.createElement('option');
        option.value = option.textContent = path;
        fileSelectEl.appendChild(option);
        fileSelectEl.value = path;
      }
      openDraft(path, data.content, data.truncated === true, data.file_sha256);
    } catch (err) {
      if (request === fileRequest) notifyFn(`Could not reload the file. ${err.message}`);
    }
  });
  if (auditBtn) auditBtn.addEventListener('click', handleTexAudit);

  const exportButtons = [
    ['export-tex-btn', 'tex'],
    ['export-html-btn', 'html'],
    ['export-zip-btn', 'zip'],
  ];
  for (const [btnId, fmt] of exportButtons) {
    document.getElementById(btnId)?.addEventListener('click', () => triggerExport(fmt));
  }

  showFile('', false);
}

function updateLineCount() {
  if (!editorEl || !lineCountEl) return;
  const text = editorEl.value;
  const lines = text ? text.split('\n').length : 0;
  lineCountEl.textContent = `${lines} line${lines === 1 ? '' : 's'}`;
}

function openDraft(path, text, truncated, hash) {
  const key = JSON.stringify([currentSessionId, currentWorkspace, path]);
  const draft = draftStore.getDraft(key);
  showFile(draft ? draft.text : text, true, truncated && !draft);
  displayedFile = key;
  fileHash = hash;
  if (draft) {
    ({ originalContent, editorBaseline, fileHash } = draft);
  }
  if (!draft && draftStore.hasRecoveredFor(key)) {
    editorEl.readOnly = true;
    if (saveBtn) saveBtn.disabled = true;
    draftStore.recoveryStatus(key, 'Choose Restore or Discard');
  }
  draftStore.renderRecoveryOptions();
}

function showFile(text, ready, truncated = false) {
  const binding = document.getElementById('latex-bind-draft');
  if (binding) binding.hidden = true;
  draftStore.recoveryStatus(displayedFile, '');
  detachedDraft = false;
  displayedFile = null;
  if (reloadBtn) reloadBtn.hidden = true;
  originalContent = text;
  clearTimeout(previewTimer);
  if (editorEl) {
    editorEl.value = text;
    editorEl.disabled = !ready;
    editorEl.readOnly = truncated;
    if (truncated || (ready && !currentWorkspace)) editorEl.setAttribute('aria-describedby', 'latex-file-note');
    else editorEl.removeAttribute('aria-describedby');
    editorBaseline = editorEl.value;
  }
  if (saveBtn) saveBtn.disabled = !ready || truncated || !currentWorkspace;
  if (auditBtn) auditBtn.disabled = !ready || truncated;
  if (fileNoteEl) {
    fileNoteEl.hidden = !ready || (!truncated && Boolean(currentWorkspace));
    fileNoteEl.textContent = truncated
      ? 'This preview is truncated. Open the full file in your workspace to edit or audit it.'
      : 'Edits are kept locally for recovery. Attach a folder under Research options → Workspace to save a manuscript.';
  }
  if (auditResultsEl) auditResultsEl.hidden = true;
  updateLineCount();
  renderPreviewNow(text);
}

export async function refreshWorkspaceFiles(sessionId) {
  const request = ++workspaceRequest;
  const start = document.getElementById('latex-start-manuscript');
  if (start) start.hidden = Boolean(sessionId);
  if (sessionId !== currentSessionId) {
    draftStore.rememberDraft();
    currentSessionId = sessionId;
    recoveryLoad = sessionId && api.getManuscriptDrafts ? api.getManuscriptDrafts(sessionId) : null;
    currentWorkspace = null;
    fileRequest += 1;
    if (fileSelectEl) fileSelectEl.replaceChildren();
    showFile('', false);
    draftStore.renderRecoveryOptions();
  }
  if (!sessionId || !fileSelectEl) return;
  try {
    if (recoveryLoad) {
      try {
        const data = await recoveryLoad;
        if (request !== workspaceRequest) return;
        draftStore.receiveRecovery(sessionId, data);
      } catch (err) {
        if (request !== workspaceRequest) return;
        notifyFn(`Could not load recovery copies. ${err.message}`);
      }
      recoveryLoad = null;
    }
    const data = await api.getWorkspace(sessionId);
    if (request !== workspaceRequest) return;
    const workspace = data?.workspace_root ?? null;
    const sameWorkspace = workspace === currentWorkspace;
    if (detachedDraft && sameWorkspace) return;
    if (!sameWorkspace) draftStore.rememberDraft();
    currentWorkspace = workspace;
    const entries = Array.isArray(data && data.files)
      ? data.files
      : Array.isArray(data && data.entries)
        ? data.entries
        : [];
    const texFiles = entries
      .map((item) => (typeof item === 'string' ? item : item.path || ''))
      .filter((p) => /\.(tex|bib|md|txt)$/i.test(p));

    const prev = sameWorkspace ? fileSelectEl.value : '';
    const preserveDraft = sameWorkspace && editorEl && !editorEl.disabled && editorEl.value !== editorBaseline;
    if (detachedDraft) {
      fileSelectEl.replaceChildren(...texFiles.map((p) => new Option(p, p)));
      fileSelectEl.selectedIndex = -1;
      draftStore.showBindingOptions(JSON.parse(displayedFile)[2]);
      draftStore.renderRecoveryOptions();
      return;
    }
    const migratedScratch = draftStore.migrateScratchDraft(sessionId, workspace, sameWorkspace, texFiles);
    const chosen = migratedScratch ? '' : preserveDraft || texFiles.includes(prev) ? prev : texFiles[0] || '';
    const options = [...texFiles];
    if (!options.includes(chosen)) options.unshift(chosen);
    fileSelectEl.replaceChildren();
    for (const p of options) {
      const opt = document.createElement('option');
      opt.value = p;
      opt.textContent = p || (workspace ? 'draft.tex (new)' : 'Scratch draft');
      fileSelectEl.appendChild(opt);
    }
    fileSelectEl.value = chosen;
    if (preserveDraft) return;
    if (chosen) {
      await loadLatexFile(sessionId, chosen);
    } else {
      fileRequest += 1;
      openDraft('', '', false, null);
    }
  } catch (err) {
    if (request === workspaceRequest) notifyFn(`Could not load manuscript files. ${err.message}`);
  }
}

async function loadLatexFile(sessionId, relPath) {
  const request = ++fileRequest;
  showFile('', false);
  try {
    const data = await api.getWorkspace(sessionId, relPath);
    if (request !== fileRequest) return;
    const content = (data && (data.content || data.text)) || '';
    openDraft(relPath, content, data?.truncated === true, data?.file_sha256);
  } catch (err) {
    const key = JSON.stringify([sessionId, currentWorkspace, relPath]);
    if (request === fileRequest && draftStore.hasDraft(key)) {
      openDraft(relPath, '', false, null);
      return;
    }
    if (request === fileRequest) notifyFn(`Could not load ${relPath}: ${err.message}`);
  }
}

async function handleSavePatch() {
  if (!currentSessionId) {
    notifyFn('Select or create a session first.');
    return;
  }
  if (saveBtn?.disabled || detachedDraft) return;
  const sessionId = currentSessionId;
  const request = fileRequest;
  const path = fileSelectEl && fileSelectEl.value ? fileSelectEl.value : 'draft.tex';
  const nextText = editorEl ? editorEl.value : '';
  const replacement = originalContent.includes('\r\n') && !originalContent.replaceAll('\r\n', '').includes('\n')
    ? nextText.replaceAll('\n', '\r\n')
    : nextText;
  const payload = originalContent
    ? { path, search: originalContent, replace: replacement, content: replacement }
    : { path, content: replacement };
  if (fileHash !== undefined) {
    payload.expected_sha256 = fileHash;
    if (currentWorkspace) payload.expected_workspace_root = currentWorkspace;
  }
  const key = displayedFile;
  let checking = Boolean(onPendingSave);
  let approvalTimer;
  const refreshApproval = async () => {
    if (!checking || currentSessionId !== sessionId) return;
    try {
      const { pending } = await api.getPendingApprovals(sessionId);
      if (checking && currentSessionId === sessionId) onPendingSave(sessionId, pending);
    } catch { /* A pending save may outlive a reconnect. */ }
    if (checking) approvalTimer = setTimeout(refreshApproval, 1500);
  };
  try {
    if (saveBtn) saveBtn.disabled = true;
    if (checking) approvalTimer = setTimeout(refreshApproval, 500);
    const result = await api.patchLatex(sessionId, payload);
    const savedHash = result?.output?.sha256_after;
    draftStore.syncAfterSave(key, nextText, replacement, savedHash);
    if (request === fileRequest) {
      originalContent = replacement;
      editorBaseline = nextText;
      fileHash = savedHash;
      draftStore.rememberDraft();
      notifyFn(`Saved patch to ${path}`);
    }
    draftStore.queueRecovery(key, draftStore.getDraft(key) ?? null);
  } catch (err) {
    if (request === fileRequest) {
      if (reloadBtn && /changed on disk/.test(err.message)) reloadBtn.hidden = false;
      notifyFn(`Save failed: ${err.message}`);
    }
  } finally {
    checking = false;
    clearTimeout(approvalTimer);
    if (request === fileRequest && saveBtn) saveBtn.disabled = false;
  }
}

async function handleTexAudit() {
  if (!currentSessionId) {
    notifyFn('Select or create a session first.');
    return;
  }
  if (auditBtn?.disabled) return;
  const sessionId = currentSessionId;
  const request = fileRequest;
  const path = fileSelectEl && fileSelectEl.value ? fileSelectEl.value : undefined;
  const candidate_tex = editorEl && editorEl.value.trim() ? editorEl.value : undefined;
  try {
    if (auditBtn) auditBtn.disabled = true;
    const report = await api.runTexAudit(sessionId, { path, candidate_tex });
    if (request === fileRequest) renderAuditReport(report);
  } catch (err) {
    if (request === fileRequest) notifyFn(`TeX Audit failed: ${err.message}`);
  } finally {
    if (request === fileRequest && auditBtn) auditBtn.disabled = false;
  }
}

function renderAuditReport(report) {
  if (!auditResultsEl || !report) return;
  auditResultsEl.hidden = false;
  const issues = Array.isArray(report.issues) ? report.issues : [];
  const ok = Boolean(report.ok);

  const nodes = [];
  const summary = document.createElement('div');
  summary.style.cssText = 'display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:6px;';
  const badge = document.createElement('span');
  badge.className = ok ? 'badge ok' : 'badge err';
  badge.textContent = ok
    ? 'TeX Audit Clean'
    : `${Number(report.blocker_count) || 0} blockers, ${Number(report.error_count) || 0} errors`;
  const counts = document.createElement('span');
  counts.style.cssText = 'color:var(--ink-muted);font-size:11.5px;';
  counts.textContent = `${Number(report.files_scanned) || 0} files · ${Number(report.labels_indexed) || 0} labels · ${Number(report.bib_keys_indexed) || 0} bib keys`;
  summary.appendChild(badge);
  summary.appendChild(counts);
  nodes.push(summary);

  if (issues.length === 0) {
    const clean = document.createElement('div');
    clean.style.color = 'var(--ink-secondary)';
    clean.textContent = 'No missing labels, missing citations, unverified quotes, or retracted references detected.';
    nodes.push(clean);
  } else {
    for (const iss of issues) {
      const sev = String(iss.severity || 'warning').toLowerCase();
      const tone = sev === 'blocker' || sev === 'error' ? 'err' : 'warn';
      const loc = iss.line ? `${iss.file}:${iss.line}` : iss.file || '';
      const row = document.createElement('div');
      row.style.cssText = 'padding:5px 0;border-top:1px solid var(--border-subtle);';
      const sevEl = document.createElement('span');
      sevEl.className = `badge ${tone}`;
      sevEl.textContent = sev;
      const kindEl = document.createElement('strong');
      kindEl.textContent = ` ${iss.kind || ''} `;
      const targetEl = document.createElement('code');
      targetEl.style.fontSize = '11px';
      targetEl.textContent = iss.target || '';
      const locEl = document.createElement('span');
      locEl.style.cssText = 'color:var(--ink-muted);font-size:11px;';
      locEl.textContent = loc ? ` ${loc}` : '';
      const msgEl = document.createElement('div');
      msgEl.textContent = iss.message || '';
      row.appendChild(sevEl);
      row.appendChild(kindEl);
      row.appendChild(targetEl);
      row.appendChild(locEl);
      row.appendChild(msgEl);
      nodes.push(row);
    }
  }
  auditResultsEl.replaceChildren(...nodes);
}

export async function downloadSessionExport(url, fallbackFilename, notify = notifyFn) {
  const token = api.getCsrfToken?.() || '';
  const headers = token ? { 'X-ReSearch-Token': token } : {};
  let resp;
  try {
    resp = await fetch(url, { method: 'GET', credentials: 'same-origin', headers });
  } catch (err) {
    notify?.(`Export failed: ${err?.message || String(err)}`);
    return false;
  }
  if (!resp.ok) {
    let msg = '';
    try {
      if (typeof resp.text === 'function') {
        const raw = await resp.text();
        if (raw) {
          try {
            const data = JSON.parse(raw);
            msg = data?.error || data?.message || '';
          } catch {
            const trimmed = raw.trim();
            if (trimmed && !trimmed.startsWith('<')) msg = trimmed.slice(0, 300);
          }
        }
      } else if (typeof resp.json === 'function') {
        const data = await resp.json();
        msg = data?.error || data?.message || '';
      }
    } catch { /* fallback to status */ }
    notify?.(msg || `Export failed (HTTP ${resp.status})`);
    return false;
  }
  try {
    const disp = resp.headers?.get?.('Content-Disposition') || '';
    const match = disp.match(/filename="([^"]+)"/i);
    const filename = match?.[1] || fallbackFilename || 'export';
    const blob = await resp.blob();
    if (typeof URL?.createObjectURL === 'function' && typeof document?.createElement === 'function') {
      const objUrl = URL.createObjectURL(blob);
      try {
        const a = document.createElement('a');
        a.href = objUrl;
        a.download = filename;
        a.rel = 'noopener noreferrer';
        document.body?.appendChild?.(a);
        a.click?.();
        a.remove?.();
        await Promise.resolve();
      } finally {
        URL.revokeObjectURL?.(objUrl);
      }
    }
    return true;
  } catch (err) {
    notify?.(`Export failed: ${err?.message || String(err)}`);
    return false;
  }
}

function triggerExport(format) {
  if (!currentSessionId) {
    notifyFn('Select or create a session before exporting.');
    return;
  }
  const suffix = format === 'zip' ? 'bundle.zip' : `report.${format}`;
  return downloadSessionExport(api.exportUrl(currentSessionId, format), `${currentSessionId}-${suffix}`, notifyFn);
}
