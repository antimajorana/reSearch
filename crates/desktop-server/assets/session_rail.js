// Left rail session list: Active vs Archived filter, search query filter,
// mode rail tags (F5; overview 5.2, 5.3), verification/step/running badges,
// and inline Archive/Unarchive + Delete actions.
import { escapeHtml } from '/assets/math.js';
import { renderRichInline, richInlineToHtml } from '/assets/rich_render.js';

// Named constants for on-screen mode rail tags (overview 5.2, 5.3, 8.2 decision 7).
export const MODE_TAG_LABELS = Object.freeze({
  investigate: 'Investigate',
  explore: 'Explore',
  solve: 'Solve',
  research: 'Research (earlier)',
});

/**
 * Normalize a session `mode` field into its display rail tag descriptor.
 * Unknown or absent modes fall back to `Research (earlier)`.
 */
export function formatModeTag(rawMode) {
  const norm = String(rawMode || '').trim().toLowerCase();
  if (norm === 'investigation' || norm === 'investigate') {
    return { mode: 'investigate', label: MODE_TAG_LABELS.investigate, tone: 'mode-investigate' };
  }
  if (norm === 'explore') {
    return { mode: 'explore', label: MODE_TAG_LABELS.explore, tone: 'mode-explore' };
  }
  if (norm === 'solve') {
    return { mode: 'solve', label: MODE_TAG_LABELS.solve, tone: 'mode-solve' };
  }
  return { mode: 'research', label: MODE_TAG_LABELS.research, tone: 'mode-research' };
}

function basenameOf(p) {
  if (!p) return '';
  const parts = String(p).replace(/[\\/]+$/, '').split(/[\\/]/);
  return parts[parts.length - 1] || String(p);
}

const ARCHIVE_ICON = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="2" y="4" width="20" height="5" rx="1"/><path d="M4 9v9a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9"/><line x1="10" y1="13" x2="14" y2="13"/></svg>`;
const RESTORE_ICON = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><polyline points="9 14 4 9 9 4"/><path d="M20 20v-7a4 4 0 0 0-4-4H4"/></svg>`;
const TRASH_ICON = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/><path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/></svg>`;

export function initSessionRail(opts = {}) {
  const activeTabBtn = document.getElementById('rail-tab-active');
  const archivedTabBtn = document.getElementById('rail-tab-archived');
  if (activeTabBtn) {
    activeTabBtn.addEventListener('click', () => {
      if (typeof opts.onFilterMode === 'function') opts.onFilterMode('active');
    });
  }
  if (archivedTabBtn) {
    archivedTabBtn.addEventListener('click', () => {
      if (typeof opts.onFilterMode === 'function') opts.onFilterMode('archived');
    });
  }
}

let lastRailCtx = null;

if (typeof globalThis !== 'undefined') {
  globalThis.__reSearchSessionRail = {
    async upsertSession(session, { select = false } = {}) {
      if (!lastRailCtx || !session?.id) return false;
      const opts = lastRailCtx.opts || {};
      if (Array.isArray(opts.sessions)) {
        const idx = opts.sessions.findIndex((s) => s?.id === session.id);
        if (idx >= 0) opts.sessions[idx] = { ...opts.sessions[idx], ...session };
        else opts.sessions.unshift(session);
      }
      if (select && typeof opts.onSelect === 'function') {
        await opts.onSelect(session.id);
        return true;
      }
      renderSessionRailList(lastRailCtx.containerEl, { ...opts, activeSessionId: session.id });
      return false;
    },
    getSessionTitle(sessionId) {
      if (!lastRailCtx || !sessionId) return '';
      const sessions = Array.isArray(lastRailCtx.opts?.sessions) ? lastRailCtx.opts.sessions : [];
      const found = sessions.find((s) => s?.id === sessionId);
      return found && typeof found.title === 'string' ? found.title.trim() : '';
    },
    async selectById(sessionId, { focus = false } = {}) {
      if (!lastRailCtx || !sessionId) return false;
      const opts = lastRailCtx.opts || {};
      if (typeof opts.onSelect === 'function') {
        await opts.onSelect(sessionId, { focus });
        return true;
      }
      const escaped = String(sessionId).replace(/"/g, '\\"');
      const btn = lastRailCtx.containerEl?.querySelector?.(`[data-session-id="${escaped}"]`);
      if (btn && typeof btn.click === 'function') {
        btn.click();
        if (focus) btn.focus?.();
        return true;
      }
      return false;
    },
  };
}

export function syncFolderFilterVisibility(
  selectEl = typeof document !== 'undefined' ? document.getElementById('session-folder-filter') : null,
) {
  if (!selectEl) return false;
  const options = Array.from(selectEl.options || selectEl.children || []);
  const hasFolders = options.some((opt) => {
    const val = String(opt?.value ?? opt?.getAttribute?.('value') ?? '');
    return val !== '' && val !== '*';
  });
  selectEl.hidden = !hasFolders;
  selectEl.parentElement?.classList?.toggle('has-folders', hasFolders);
  return hasFolders;
}

/** Reconcile a cached rail row's `running` flag against an authoritative session fetch (M7). */
export function reconcileRunning(sessions, id, running) {
  if (!Array.isArray(sessions) || !id) return false;
  const row = sessions.find((s) => s?.id === id);
  const next = Boolean(running);
  if (!row || Boolean(row.running) === next) return false;
  row.running = next;
  return true;
}

/** Whether any session currently shown in the rail is marked running (M7). */
export function railHasRunning(sessions) {
  return Array.isArray(sessions) && sessions.some((s) => Boolean(s?.running));
}

export function renderSessionRailList(containerEl, opts = {}) {
  if (!containerEl) return;
  lastRailCtx = { containerEl, opts };
  syncFolderFilterVisibility();
  const sessions = Array.isArray(opts.sessions) ? opts.sessions : [];
  const activeSessionId = opts.activeSessionId || null;
  globalThis.__reSearchModeStages?.syncFromRail?.(activeSessionId, sessions);
  globalThis.__reSearchUsageTracker?.syncSession?.(activeSessionId, sessions);
  const query = String(opts.query || '').trim().toLowerCase();
  const showArchived = opts.filterMode === 'archived';

  const archivedTotal = sessions.filter((s) => Boolean(s.archived)).length;
  const activeTabBtn = document.getElementById('rail-tab-active');
  const archivedTabBtn = document.getElementById('rail-tab-archived');
  const archivedCountEl = document.getElementById('rail-archived-count');

  if (activeTabBtn) {
    activeTabBtn.classList.toggle('is-active', !showArchived);
    activeTabBtn.setAttribute('aria-pressed', !showArchived ? 'true' : 'false');
  }
  if (archivedTabBtn) {
    archivedTabBtn.classList.toggle('is-active', showArchived);
    archivedTabBtn.setAttribute('aria-pressed', showArchived ? 'true' : 'false');
  }
  if (archivedCountEl) {
    archivedCountEl.textContent = String(archivedTotal);
    archivedCountEl.hidden = archivedTotal === 0;
  }

  const byArchive = sessions.filter((s) => Boolean(s.archived) === showArchived);
  const filtered = query
    ? byArchive.filter((s) => {
        const tag = formatModeTag(s.mode);
        const hay = `${s.title || ''} ${s.id || ''} ${tag.label} ${s.workspace_root || ''} ${(s.stats && s.stats.model) || ''}`.toLowerCase();
        return hay.includes(query);
      })
    : byArchive;

  containerEl.innerHTML = '';
  if (filtered.length === 0) {
    const empty = document.createElement('div');
    empty.style.cssText = 'padding:10px 12px;font-size:12px;color:var(--ink-muted);';
    if (sessions.length === 0 && opts.loading) {
      empty.setAttribute('aria-busy', 'true');
      empty.textContent = 'Loading chats…';
    } else {
      empty.textContent = query
        ? 'No chats match filter.'
        : (showArchived ? 'No archived chats.' : (opts.folderFiltered ? 'No chats in this folder.' : 'No active chats yet.'));
    }
    containerEl.appendChild(empty);
    return;
  }

  for (const s of filtered) {
    const row = document.createElement('div');
    row.className = `session-row${s.id === activeSessionId ? ' is-active' : ''}`;

    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `session-item${s.id === activeSessionId ? ' is-active' : ''}`;
    btn.setAttribute('data-session-id', s.id);
    if (s.id === activeSessionId) btn.setAttribute('aria-current', 'true');

    const stats = s.stats || {};
    const modeTag = formatModeTag(s.mode);
    const badges = [
      `<span class="mini-pill mode-tag ${modeTag.tone}" data-mode-tag="${modeTag.mode}" title="Mode: ${escapeHtml(modeTag.label)}">${escapeHtml(modeTag.label)}</span>`,
    ];
    if (s.running) {
      badges.push('<span class="mini-pill accent" title="Turn currently running">● Run</span>');
    }
    if (stats.verified_status === 'verified') {
      badges.push('<span class="mini-pill ok" title="Answer accepted by a reviewing model (Model agreed)">✓</span>');
    } else if (stats.verified_status === 'unverified') {
      badges.push('<span class="mini-pill warn" title="Unverified draft">!</span>');
    } else if (stats.verified_status === 'proof_reviewed') {
      badges.push('<span class="mini-pill" title="Proof graph reviewed">Review</span>');
    }
    if ((Number(stats.proof_entries) || 0) > 0) {
      badges.push(`<span class="mini-pill" title="Proof-DAG steps">${Number(stats.proof_entries)}</span>`);
    }
    if (s.parent_session) {
      badges.push('<span class="mini-pill">Fork</span>');
    }

    const metaParts = [];
    const folder = opts.folderName?.(s.id);
    if (folder) metaParts.push(folder);
    if (stats.model) metaParts.push(stats.model);
    if (s.workspace_root) metaParts.push(basenameOf(s.workspace_root));
    if (metaParts.length === 0) metaParts.push(s.id);

    // F9: KaTeX HTML flattens to e.g. `∫01x2dx` as DOM text; the tooltip keeps the raw title readable.
    const titleText = s.title || s.id;
    btn.innerHTML = `
      <div class="session-title-row">
        <span class="session-item-title" title="${escapeHtml(titleText)}">${richInlineToHtml(titleText, { katex: opts.katex })}</span>
      </div>
      <div class="session-item-meta"><span class="session-badges">${badges.join('')}</span><span class="session-meta-text">${escapeHtml(metaParts.join(' · '))}</span></div>
    `;
    const titleSpan = typeof btn.querySelector === 'function' ? btn.querySelector('.session-item-title') : null;
    if (titleSpan) renderRichInline(titleSpan, titleText, { katex: opts.katex });
    btn.addEventListener('click', () => {
      if (typeof opts.onSelect === 'function') opts.onSelect(s.id);
    });

    const actions = document.createElement('div');
    actions.className = 'session-row-actions';
    const file = document.createElement('button');
    file.type = 'button';
    file.className = 'row-action-btn session-file-btn';
    file.title = 'Move to folder';
    file.setAttribute('aria-label', `Move ${s.title || s.id} to folder`);
    file.innerHTML = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M3 5h6l2 3h10v11H3z"/></svg>';
    file.addEventListener('click', () => opts.onFile?.(s));

    const archBtn = document.createElement('button');
    archBtn.type = 'button';
    archBtn.className = 'row-action-btn session-archive-btn';
    archBtn.title = s.archived ? 'Restore chat to Active' : 'Archive chat';
    archBtn.setAttribute('aria-label', archBtn.title);
    archBtn.innerHTML = s.archived ? RESTORE_ICON : ARCHIVE_ICON;
    archBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      if (typeof opts.onArchive === 'function') opts.onArchive(s, !s.archived);
    });

    const delBtn = document.createElement('button');
    delBtn.type = 'button';
    delBtn.className = 'row-action-btn danger session-delete-btn';
    delBtn.title = 'Delete chat';
    delBtn.setAttribute('aria-label', `Delete ${s.title || s.id}`);
    delBtn.innerHTML = TRASH_ICON;
    delBtn.addEventListener('click', (ev) => {
      ev.stopPropagation();
      if (typeof opts.onDelete === 'function') opts.onDelete(s);
    });

    actions.append(file, archBtn, delBtn);
    row.append(btn, actions);
    containerEl.appendChild(row);
  }
}

export function renderSessionGrantsPill(pillEl, grants) {
  if (!pillEl) return;
  const arr = Array.isArray(grants) ? grants.filter((g) => Boolean(String(g || '').trim())) : [];
  if (arr.length === 0) {
    pillEl.hidden = true;
    pillEl.textContent = '';
    pillEl.setAttribute('aria-label', 'Session tool approvals');
    return;
  }
  const names = arr.map((g) => (
    g === 'execute-code' ? 'SymPy' : g === 'network-read' ? 'Literature' : g === 'write-workspace' ? 'Edits' : g
  ));
  pillEl.hidden = false;
  pillEl.textContent = `Session allowed: ${names.join(', ')} ×`;
  pillEl.setAttribute('aria-label', `Revoke session-wide tool approvals: ${names.join(', ')}`);
}

export function normalizeWorkspacePath(p) {
  if (!p) return '';
  let s = String(p).trim();
  if (!s) return '';
  if (/^\\\\\?\\UNC\\/i.test(s)) s = `\\\\${s.slice(8)}`;
  else if (s.startsWith('\\\\?\\')) s = s.slice(4);
  if (/^[A-Za-z]:[\\/]+$/.test(s)) return `${s.slice(0, 2)}${s[2]}`;
  if (/^[\\/]+$/.test(s)) return s[0];
  return s.replace(/[\\/]+$/, '');
}

export function updateWorkspaceBadges(wsPill, wsBtn, wsRoot, opts = {}) {
  const normalized = normalizeWorkspacePath(wsRoot);
  const base = basenameOf(normalized);
  const mode = String(opts?.mode || 'research').trim().toLowerCase();
  const isResearch = !mode || mode === 'research';
  const explicit = Boolean(opts?.explicit);

  if (wsPill) {
    if (normalized && (isResearch || explicit)) {
      wsPill.hidden = false;
      wsPill.textContent = base;
      wsPill.title = `${normalized} (click to switch workspace folder)`;
      wsPill.setAttribute('aria-label', `Active workspace: ${base} (click to switch)`);
    } else {
      wsPill.hidden = true;
      wsPill.textContent = '';
      wsPill.title = '';
      wsPill.setAttribute('aria-label', 'Active workspace folder');
    }
  }
  if (wsBtn) {
    if (normalized) {
      wsBtn.textContent = `Workspace: ${base}`;
      wsBtn.setAttribute('aria-pressed', 'true');
      wsBtn.title = `Attached workspace: ${normalized} (click to switch)`;
    } else {
      wsBtn.textContent = 'Workspace';
      wsBtn.setAttribute('aria-pressed', 'false');
      wsBtn.title = 'Attach local workspace directory';
    }
  }
}

export function formatBuiltinToolWarning(data = {}) {
  const name = String(data.tool_name || '?').slice(0, 80);
  const outcome = data.denied_or_failed
    ? 'reported denied or failed'
    : data.state === 'DONE' ? 'reported finished' : 'reported running';
  return `Antigravity built-in tool \`${name}\` ${outcome}.`;
}

export function showToast(msg) {
  const stack = document.getElementById('toast-stack');
  if (!stack) return;
  const item = document.createElement('div');
  item.className = 'toast-item';
  item.title = 'Click to dismiss';
  item.textContent = String(msg);
  item.addEventListener('click', () => item.remove());
  stack.appendChild(item);
  setTimeout(() => item.remove(), 3800);
}
