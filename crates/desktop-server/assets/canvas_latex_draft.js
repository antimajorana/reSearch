// LaTeX Canvas draft persistence, crash-recovery queue, and detached-draft rebinding helpers.
// Uses pure DOM construction with zero innerHTML assignments.
import * as api from '/assets/api.js';

export function createLatexDraftStore(deps) {
  const drafts = new Map();
  const recovered = new Map();
  const revisions = new Map();
  const recoveryTargets = new Map();
  const writes = new Map();

  function recoveryStatus(key, message) {
    const status = document.getElementById('latex-recovery-status');
    if (key === deps.getDisplayedFile() && status && status.textContent !== message) {
      status.textContent = message;
    }
  }

  // At most one write per document is in flight. Keystrokes during that write
  // replace the pending snapshot. A late completion cannot erase a newer edit.
  function queueRecovery(key, draft) {
    if (!key || !api.putManuscriptDraft) return Promise.resolve(true);
    const snapshot = draft
      ? { text: draft.text, originalContent: draft.originalContent, fileHash: draft.fileHash ?? null }
      : null;
    let queue = writes.get(key);
    if (queue) { queue.next = snapshot; return queue.promise; }
    if (!snapshot && !revisions.has(recoveryTargets.get(key) || key)) return Promise.resolve(true);
    queue = { next: snapshot };
    writes.set(key, queue);
    const [session, workspace, path] = JSON.parse(key);
    queue.promise = (async () => {
      let failures = 0;
      try {
        while (queue.next !== undefined) {
          const next = queue.next;
          queue.next = undefined;
          recoveryStatus(key, 'Saving recovery copy…');
          const address = recoveryTargets.get(key) || key;
          const copy = JSON.parse(address)[3] || null;
          let result;
          try {
            result = await api.putManuscriptDraft(session, {
              workspace,
              path,
              copy,
              revision: revisions.get(address) ?? null,
              draft: next,
              keep_both: Boolean(next),
            });
          } catch (err) {
            if ((err.status && err.status < 500) || failures >= 3) throw err;
            if (queue.next === undefined) queue.next = next;
            recoveryStatus(key, 'Retrying recovery copy…');
            await new Promise((resolve) => setTimeout(resolve, 250 * 2 ** failures++));
            continue;
          }
          failures = 0;
          const stored = result.copy ? JSON.stringify([session, workspace, path, result.copy]) : key;
          if (result.revision) {
            recoveryTargets.set(key, stored);
            revisions.set(stored, result.revision);
            if (result.copy !== copy && result.copy) {
              deps.notify('Another window edited this manuscript. Both recovery copies were kept.');
            }
          } else {
            revisions.delete(stored);
            recoveryTargets.delete(key);
          }
        }
        recoveryStatus(key, revisions.has(recoveryTargets.get(key) || key) ? 'Recovery copy saved' : '');
        return true;
      } catch (err) {
        recoveryStatus(key, 'Recovery copy unavailable');
        deps.notify(`Could not save the recovery copy. ${err.message}`);
        return false;
      } finally {
        writes.delete(key);
      }
    })();
    return queue.promise;
  }

  function rememberDraft(persist = false) {
    const displayedFile = deps.getDisplayedFile();
    const editorEl = deps.getEditorEl();
    if (!displayedFile || !editorEl || editorEl.disabled || editorEl.readOnly) return;
    const { originalContent, editorBaseline, fileHash } = deps.getFileMeta();
    if (editorEl.value === editorBaseline) drafts.delete(displayedFile);
    else drafts.set(displayedFile, { text: editorEl.value, originalContent, editorBaseline, fileHash });
    if (persist) queueRecovery(displayedFile, drafts.get(displayedFile) ?? null);
  }

  function renderRecoveryOptions() {
    const select = document.getElementById('latex-recovery-list');
    const panel = document.getElementById('latex-recovery');
    if (!select || !panel) return;
    const currentSessionId = deps.getSessionId();
    const currentWorkspace = deps.getWorkspace();
    const displayedFile = deps.getDisplayedFile();
    const previous = select.value;
    select.replaceChildren();
    for (const key of recovered.keys()) {
      const [session, workspace, path, copy] = JSON.parse(key);
      if (session !== currentSessionId) continue;
      const option = document.createElement('option');
      option.value = key;
      option.textContent = `${path || 'Scratch manuscript'}${workspace && workspace !== currentWorkspace ? ' — ' + workspace : ''}`;
      if (copy) option.textContent += ` (alternate copy, ${new Date(recovered.get(key).updated).toLocaleTimeString()})`;
      select.appendChild(option);
    }
    panel.hidden = select.options.length === 0;
    if ([...select.options].some((o) => o.value === displayedFile)) select.value = displayedFile;
    else if ([...select.options].some((o) => o.value === previous)) select.value = previous;
  }

  function receiveRecovery(sessionId, data) {
    for (const [key] of recovered) {
      if (JSON.parse(key)[0] === sessionId) recovered.delete(key);
    }
    for (const rec of data.drafts || []) {
      const documentKey = JSON.stringify([sessionId, rec.workspace, rec.path]);
      const key = rec.copy ? JSON.stringify([sessionId, rec.workspace, rec.path, rec.copy]) : documentKey;
      if ((writes.has(documentKey) || drafts.has(documentKey)) && (recoveryTargets.get(documentKey) || documentKey) === key) continue;
      revisions.set(key, rec.revision);
      recovered.set(key, {
        ...rec.draft,
        updated: rec.updated_ms,
        editorBaseline: rec.draft.originalContent.replace(/\r\n?/g, '\n'),
      });
    }
    renderRecoveryOptions();
  }

  function showBindingOptions(path) {
    const form = document.getElementById('latex-bind-draft');
    const input = document.getElementById('latex-bind-path');
    const fileNoteEl = deps.getFileNoteEl();
    const currentWorkspace = deps.getWorkspace();
    form.hidden = !currentWorkspace;
    input.value = path || 'draft.tex';
    fileNoteEl.hidden = false;
    fileNoteEl.textContent = currentWorkspace
      ? 'Choose a destination for this recovered manuscript. Save applies it to disk.'
      : 'Attach a folder under Research options → Workspace to choose a destination for this recovered manuscript.';
  }

  async function restoreSelectedDraft() {
    const key = document.getElementById('latex-recovery-list')?.value;
    const draft = recovered.get(key);
    if (!draft) return;
    rememberDraft();
    const [session, workspace, path] = JSON.parse(key);
    const documentKey = JSON.stringify([session, workspace, path]);
    if (writes.has(documentKey)) await writes.get(documentKey).promise;
    if (deps.getSessionId() !== session || !recovered.has(key)) return;
    if (drafts.has(documentKey)) {
      const previous = recoveryTargets.get(documentKey) || documentKey;
      recovered.set(previous, { ...drafts.get(documentKey), updated: Date.now() });
    }
    const currentWorkspace = deps.getWorkspace();
    const detached = workspace !== currentWorkspace;
    recovered.delete(key);
    drafts.set(documentKey, draft);
    recoveryTargets.set(documentKey, key);
    deps.bumpFileRequest();
    const fileSelectEl = deps.getFileSelectEl();
    if (!detached) {
      if (![...fileSelectEl.options].some((o) => o.value === path)) {
        const opt = document.createElement('option');
        opt.value = path;
        opt.textContent = path || 'Scratch manuscript';
        fileSelectEl.appendChild(opt);
      }
      fileSelectEl.value = path;
    }
    deps.showFile(draft.text, true);
    deps.setRestoredState(documentKey, draft, detached);
    const saveBtn = deps.getSaveBtn();
    if (detached) {
      fileSelectEl.selectedIndex = -1;
      if (saveBtn) saveBtn.disabled = true;
      showBindingOptions(path);
    } else if (saveBtn) {
      saveBtn.disabled = !currentWorkspace;
    }
    recoveryStatus(documentKey, 'Recovery copy restored');
    renderRecoveryOptions();
    deps.getEditorEl()?.focus();
  }

  async function bindDetachedDraft(event) {
    event.preventDefault();
    const displayedFile = deps.getDisplayedFile();
    const currentWorkspace = deps.getWorkspace();
    if (!deps.isDetachedDraft() || !currentWorkspace || !displayedFile) return;
    const input = document.getElementById('latex-bind-path');
    const fileNoteEl = deps.getFileNoteEl();
    const path = input.value.trim().replaceAll('\\', '/');
    if (!/\.(tex|bib|md|txt)$/i.test(path) || /^[A-Za-z]:/.test(path)
        || path.split('/').some((part) => !part || part === '.' || part === '..')) {
      fileNoteEl.textContent = 'Enter a relative .tex, .bib, .md or .txt path inside the attached folder.';
      return;
    }
    const former = displayedFile;
    const session = deps.getSessionId();
    const workspace = currentWorkspace;
    const request = deps.getFileRequest();
    const target = JSON.stringify([session, workspace, path]);
    const active = () => request === deps.getFileRequest() && workspace === deps.getWorkspace() && former === deps.getDisplayedFile();
    const busyButton = event.currentTarget.querySelector('button');
    if (busyButton.disabled) return;
    const editorEl = deps.getEditorEl();
    const fileSelectEl = deps.getFileSelectEl();
    const { fileHash } = deps.getFileMeta();
    busyButton.disabled = true;
    editorEl.readOnly = true;
    try {
      if (writes.has(former) && !await writes.get(former).promise) return;
      if (target !== former && (drafts.has(target)
          || [...recovered.keys()].some((k) => JSON.stringify(JSON.parse(k).slice(0, 3)) === target))) {
        throw new Error('Another recovery copy uses that name. Choose a different destination.');
      }
      const listing = await api.getWorkspace(session);
      if (!active()) return;
      if (listing.workspace_root !== workspace) throw new Error('The attached workspace changed. Choose the destination again.');
      const listed = (listing.files || []).some((item) => (typeof item === 'string' ? item : item.path) === path);
      let base = '';
      let hash = null;
      if (listed) {
        const file = await api.getWorkspace(session, path);
        if (!active()) return;
        if (file.truncated || !fileHash || file.file_sha256 !== fileHash) {
          throw new Error('That file differs from the saved baseline. Choose a new filename to keep both versions.');
        }
        base = file.content;
        hash = file.file_sha256;
      }
      const draft = { text: editorEl.value, originalContent: base, editorBaseline: base.replace(/\r\n?/g, '\n'), fileHash: hash };
      if (!await queueRecovery(target, draft)) return;
      drafts.set(target, draft);
      if (!active()) return;
      if (target !== former) drafts.delete(former);
      deps.bumpFileRequest();
      if (![...fileSelectEl.options].some((o) => o.value === path)) fileSelectEl.add(new Option(path, path));
      fileSelectEl.value = path;
      deps.openDraft(path, base, false, hash);
      recoveryStatus(target, 'Recovery copy saved');
      editorEl.focus();
      if (target !== former) await queueRecovery(former, null);
    } catch (err) {
      if (active()) fileNoteEl.textContent = err.message;
    } finally {
      busyButton.disabled = false;
      if (active()) editorEl.readOnly = false;
    }
  }

  async function discardSelectedDraft() {
    const key = document.getElementById('latex-recovery-list')?.value;
    if (!recovered.has(key) || !window.confirm('Discard this recovery copy?')) return;
    const [session, workspace, path, copy] = JSON.parse(key);
    try {
      await api.putManuscriptDraft(session, { workspace, path, copy, revision: revisions.get(key), draft: null });
    } catch (err) {
      deps.notify(`Could not discard the recovery copy. ${err.message}`);
      return;
    }
    revisions.delete(key);
    recovered.delete(key);
    renderRecoveryOptions();
    if (deps.getDisplayedFile() === JSON.stringify([session, workspace, path])) {
      await deps.refreshWorkspaceFiles(deps.getSessionId());
    }
  }

  function migrateScratchDraft(sessionId, workspace, sameWorkspace, texFiles) {
    const scratchKey = JSON.stringify([sessionId, null, '']);
    const attachedKey = JSON.stringify([sessionId, workspace, '']);
    const pendingScratch = workspace && !sameWorkspace && !texFiles.includes('draft.tex')
      && !recovered.has(attachedKey) && !drafts.has(attachedKey) && drafts.get(scratchKey);
    if (!pendingScratch) return false;
    drafts.set(attachedKey, pendingScratch);
    drafts.delete(scratchKey);
    queueRecovery(attachedKey, pendingScratch).then((saved) => {
      if (saved) queueRecovery(scratchKey, null);
    });
    return true;
  }

  function hasRecoveredFor(key) {
    return [...recovered.keys()].some((address) => JSON.stringify(JSON.parse(address).slice(0, 3)) === key);
  }

  function syncAfterSave(key, nextText, replacement, savedHash) {
    const pending = drafts.get(key);
    if (pending?.text === nextText) drafts.delete(key);
    else if (pending) Object.assign(pending, { originalContent: replacement, editorBaseline: nextText, fileHash: savedHash });
  }

  return {
    getDraft: (key) => drafts.get(key),
    hasDraft: (key) => drafts.has(key),
    deleteDraft: (key) => drafts.delete(key),
    hasRecoveredFor,
    rememberDraft,
    recoveryStatus,
    queueRecovery,
    renderRecoveryOptions,
    receiveRecovery,
    restoreSelectedDraft,
    showBindingOptions,
    bindDetachedDraft,
    discardSelectedDraft,
    migrateScratchDraft,
    syncAfterSave,
  };
}
