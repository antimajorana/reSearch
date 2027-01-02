// Project 4-tab layout reconciliation, overflow actions menu, notes/sessions rendering, and backup/restore helpers.
import * as api from '/assets/api.js';
import { wireTabKeys } from '/assets/connect.js';
import { renderMathTextInto, renderRichInto } from '/assets/math.js';

export const PROJECT_TABS = [
  {
    key: 'overview',
    id: 'project-tab-overview',
    label: 'Overview',
    controls: 'project-question-panel',
    panels: ['project-question-panel', 'project-open-questions-panel'],
  },
  {
    key: 'findings',
    id: 'project-tab-findings',
    label: 'Findings',
    controls: 'project-findings-panel',
    panels: ['project-findings-panel', 'project-validation-panel'],
  },
  {
    key: 'sources',
    id: 'project-tab-sources',
    label: 'Sources',
    controls: 'project-sources-panel',
    panels: ['project-sources-panel'],
  },
  {
    key: 'experiments',
    id: 'project-tab-experiments',
    label: 'Experiments',
    controls: 'project-experiments-panel',
    panels: ['project-experiments-panel'],
  },
];

const LEGACY_TAB_MAP = {
  overview: 'overview',
  question: 'overview',
  'open-questions': 'overview',
  open_questions: 'overview',
  findings: 'findings',
  validation: 'findings',
  sources: 'sources',
  experiments: 'experiments',
};

const SUBPANELS = [
  { panelId: 'project-open-questions-panel', headingId: 'project-open-questions-heading', title: 'Open questions' },
  { panelId: 'project-validation-panel', headingId: 'project-validation-heading', title: 'Validation' },
];

const ALL_PANEL_IDS = [
  'project-question-panel',
  'project-open-questions-panel',
  'project-findings-panel',
  'project-validation-panel',
  'project-sources-panel',
  'project-experiments-panel',
];

const itemLabels = { finding: 'Finding', failed_approach: 'Failed approach', open_question: 'Open question' };

export function normalizeProjectTab(section) {
  const key = String(section || '').trim().toLowerCase();
  return LEGACY_TAB_MAP[key] || 'overview';
}

export function actionButton(label, onClick, extraClass = '') {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = extraClass ? `pill-btn sm ${extraClass}` : 'pill-btn sm';
  button.textContent = label;
  button.addEventListener('click', onClick);
  return button;
}

export function selectOption(value, text) {
  const node = document.createElement('option');
  node.value = value;
  node.textContent = text;
  return node;
}

export function emptyListItem(text) {
  const li = document.createElement('li');
  li.className = 'project-empty';
  li.textContent = text;
  return li;
}

function insertHeadingFirst(panel, heading) {
  if (typeof panel.prepend === 'function') panel.prepend(heading);
  else if (typeof panel.insertBefore === 'function') panel.insertBefore(heading, panel.firstChild || null);
  else if (Array.isArray(panel.children)) panel.children.unshift(heading);
}

export function decorateMergedSubpanels() {
  for (const { panelId, headingId, title } of SUBPANELS) {
    const panel = document.getElementById(panelId);
    if (!panel) continue;
    panel.classList?.add('project-subpanel');
    panel.setAttribute?.('role', 'region');
    panel.setAttribute?.('aria-labelledby', headingId);
    if (document.getElementById(headingId)) continue;
    const heading = document.createElement('h3');
    heading.id = headingId;
    heading.className = 'project-subpanel-heading';
    heading.textContent = title;
    insertHeadingFirst(panel, heading);
  }
  document.getElementById('project-question-panel')?.setAttribute?.('aria-labelledby', 'project-tab-overview');
}

export function createProjectTabController({ byId, onLoadValidation, onLoadExperiments }) {
  const tablist = byId('tabs');
  let activeSection = 'overview';
  const buttons = [];

  if (tablist) {
    for (const def of PROJECT_TABS) {
      const button = document.createElement('button');
      button.id = def.id;
      button.type = 'button';
      button.dataset.projectTab = def.key;
      button.setAttribute('role', 'tab');
      button.setAttribute('aria-controls', def.controls);
      button.setAttribute('aria-selected', def.key === 'overview' ? 'true' : 'false');
      button.tabIndex = def.key === 'overview' ? 0 : -1;
      button.textContent = def.label;
      button.addEventListener('click', () => selectSection(def.key));
      buttons.push(button);
    }
    tablist.replaceChildren(...buttons);
    wireTabKeys(buttons);
  }

  decorateMergedSubpanels();

  function selectSection(rawSection) {
    const section = normalizeProjectTab(rawSection);
    activeSection = section;
    const def = PROJECT_TABS.find((tab) => tab.key === section) || PROJECT_TABS[0];
    const visiblePanels = new Set(def.panels);

    for (const button of buttons) {
      const selected = button.dataset.projectTab === section;
      button.setAttribute('aria-selected', String(selected));
      button.tabIndex = selected ? 0 : -1;
    }
    for (const panelId of ALL_PANEL_IDS) {
      const panel = document.getElementById(panelId);
      if (panel) panel.hidden = !visiblePanels.has(panelId);
    }
    if (section === 'findings') onLoadValidation?.();
    if (section === 'experiments') onLoadExperiments?.();
    return section;
  }

  return {
    selectSection,
    getTabButton(rawSection) {
      const section = normalizeProjectTab(rawSection);
      return buttons.find((button) => button.dataset.projectTab === section) || null;
    },
    getActiveSection() { return activeSection; },
    getTabs() { return buttons.slice(); },
  };
}

export function setupProjectActionsMenu(byId) {
  const backupBtn = byId('backup-btn');
  const restoreBtn = byId('restore-btn');
  const parent = backupBtn?.parentNode || restoreBtn?.parentNode;
  if (!parent || (typeof parent.insertBefore !== 'function' && typeof parent.append !== 'function')) {
    return { close() {} };
  }
  const existing = document.getElementById('project-more-menu');
  if (existing) return { menu: existing, close() { existing.open = false; } };

  const menu = document.createElement('details');
  menu.id = 'project-more-menu';
  menu.className = 'project-more-menu';

  const summary = document.createElement('summary');
  summary.id = 'project-more-trigger';
  summary.className = 'pill-btn sm project-more-trigger';
  summary.setAttribute?.('role', 'button');
  summary.setAttribute?.('aria-expanded', 'false');
  summary.setAttribute?.('aria-haspopup', 'menu');
  summary.setAttribute?.('aria-label', 'Project actions');
  summary.title = 'Backup and restore';
  const glyph = document.createElement('span');
  glyph.setAttribute?.('aria-hidden', 'true');
  glyph.textContent = '⋯';
  summary.append(glyph);

  const popover = document.createElement('div');
  popover.className = 'project-more-popover';
  popover.setAttribute?.('role', 'group');
  popover.setAttribute?.('aria-label', 'Project backup and restore');

  const anchor = backupBtn || restoreBtn;
  if (typeof parent.insertBefore === 'function' && anchor?.parentNode === parent) {
    parent.insertBefore(menu, anchor);
  } else {
    parent.append(menu);
  }

  const syncExpanded = () => {
    summary.setAttribute?.('aria-expanded', menu.open ? 'true' : 'false');
  };
  const closeMenu = () => {
    menu.open = false;
    syncExpanded();
  };
  menu.addEventListener('toggle', syncExpanded);

  for (const btn of [backupBtn, restoreBtn]) {
    if (!btn) continue;
    btn.classList?.add('project-more-item');
    popover.append(btn);
    btn.addEventListener('click', closeMenu);
  }
  menu.append(summary, popover);

  menu.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && menu.open) {
      event.preventDefault?.();
      closeMenu();
      summary.focus?.();
    }
  });
  if (typeof document.addEventListener === 'function') {
    const outside = (event) => {
      if (menu.open && typeof menu.contains === 'function' && !menu.contains(event.target)) {
        closeMenu();
      }
    };
    for (const type of ['pointerdown', 'click', 'focusin']) {
      document.addEventListener(type, outside, true);
    }
  }

  return { menu, summary, close: closeMenu };
}

export function renderProjectNotesList(list, project, questions, handlers) {
  const notes = (project.items || []).filter((item) => (item.kind === 'open_question') === questions);
  list.replaceChildren();
  if (notes.length === 0) {
    list.append(emptyListItem(questions ? 'No open questions recorded.' : 'No findings or failed approaches recorded.'));
  }
  for (const note of notes) {
    const li = document.createElement('li');
    li.className = 'project-note';
    if (note.kind === 'failed_approach') {
      const badge = document.createElement('span');
      badge.className = 'badge warn';
      badge.textContent = itemLabels.failed_approach;
      li.append(badge);
    }
    const body = document.createElement('div');
    body.className = 'rich-prose';
    renderRichInto(body, note.text);
    li.append(body);
    if (note.quote) {
      const quote = document.createElement('blockquote');
      renderMathTextInto(quote, note.quote);
      li.append(quote);
    }
    const actions = document.createElement('div');
    actions.className = 'project-actions';
    if (note.session_id) {
      const label = note.entry_id ? `Open proof step ${note.entry_id}` : 'Open session';
      actions.append(actionButton(label, () => handlers.onOpenSession(note.session_id, note.entry_id)));
    }
    if (note.source_id) {
      actions.append(actionButton(note.location ? `Open paper · ${note.location}` : 'Open paper', () => {
        handlers.onOpenPaper(note);
      }));
    }
    const remove = actionButton('Remove', () => handlers.onRemove(project.id, note), 'project-remove-note');
    remove.setAttribute('aria-label', `Remove ${itemLabels[note.kind]?.toLowerCase() || 'note'}`);
    actions.append(remove);
    li.append(actions);
    list.append(li);
  }
}

export function renderProjectSessionsList(byId, project, sessions, linking, onOpenSession) {
  const bySession = new Map(sessions.map((session) => [session.id, session]));
  const linked = project?.session_ids || [];
  const list = byId('session-list');
  list.replaceChildren();
  if (linked.length === 0) list.append(emptyListItem('No sessions linked.'));
  for (const id of linked) {
    const li = document.createElement('li');
    const session = bySession.get(id);
    if (session) {
      const title = session.title || id;
      const link = actionButton(title, () => onOpenSession(id), 'project-session-link');
      renderMathTextInto(link, title);
      link.title = title;
      li.append(link);
    } else {
      li.textContent = 'Session unavailable';
      li.className = 'project-empty';
    }
    list.append(li);
  }

  const pick = byId('link-session-select');
  const selectedId = pick.value;
  const available = [...bySession.values()].filter((session) => !session.project_id && !linked.includes(session.id));
  pick.replaceChildren(selectOption('', available.length ? 'Select a session' : 'No unlinked sessions'));
  for (const session of available) pick.append(selectOption(session.id, session.title || session.id));
  if (available.some((session) => session.id === selectedId)) pick.value = selectedId;
  pick.disabled = available.length === 0;
  byId('link-session-btn').disabled = available.length === 0 || linking;
}

export async function downloadProjectBackup(project, button, showStatus) {
  if (!project || !button) return;
  button.disabled = true;
  try {
    showStatus('Preparing project backup…');
    const { ticket } = await api.prepareProjectBackup(project.id);
    const link = document.createElement('a');
    link.href = `/api/projects/${encodeURIComponent(project.id)}/export?format=backup&ticket=${encodeURIComponent(ticket)}`;
    link.download = `${project.id}.research-backup.zip`;
    link.click();
    showStatus('Project backup download started.');
  } catch (err) {
    showStatus(err.message, true);
  } finally {
    button.disabled = false;
  }
}

export async function restoreProjectBackup(event, button, { showStatus, onSessionsChanged, onOpenProject }) {
  const file = event.target.files?.[0];
  event.target.value = '';
  if (!file || !button) return;
  button.disabled = true;
  try {
    if (file.size > 60 * 1024 * 1024) throw new Error('Project backups can be up to 60 MiB.');
    showStatus('Checking the backup and restoring its project…');
    const response = await fetch('/api/projects/restore', {
      method: 'POST', credentials: 'same-origin',
      headers: { 'X-ReSearch-Token': api.getCsrfToken(), 'Content-Type': 'application/zip' },
      body: file,
    });
    const result = await response.json();
    if (!response.ok) throw new Error(result.error || 'Could not restore the project.');
    await onSessionsChanged?.();
    await onOpenProject(result.id);
    showStatus(`Restored ${result.title} (${result.sessions} sessions). Reattach any manuscript folder under Research options.`);
  } catch (err) {
    showStatus(err.message, true);
  } finally {
    button.disabled = false;
  }
}

export async function refreshProjectMemoryPanel(hostEl, project, apiMod, onNotify) {
  if (!hostEl) return;
  hostEl.replaceChildren();
  if (!project?.id || typeof apiMod?.getProjectMemory !== 'function') return;

  const projectId = project.id;
  hostEl.dataset.projectId = projectId;
  const card = document.createElement('section');
  card.className = 'project-memory-card';
  card.setAttribute('aria-label', 'Cross-session memory');

  const head = document.createElement('div');
  head.className = 'project-memory-head';
  const heading = document.createElement('h3');
  heading.textContent = 'Cross-session memory';
  const refreshBtn = actionButton('Consolidate memory', async () => {
    if (typeof apiMod.consolidateProjectMemory !== 'function') return;
    refreshBtn.disabled = true;
    try {
      const updated = await apiMod.consolidateProjectMemory(projectId);
      if (hostEl.dataset.projectId !== projectId) return;
      renderMemoryCardBody(body, updated);
      onNotify?.('Project memory consolidated.');
    } catch (err) {
      if (hostEl.dataset.projectId === projectId) {
        renderMemoryError(body, err?.message || 'Could not consolidate project memory.');
      }
    } finally {
      refreshBtn.disabled = false;
    }
  });
  refreshBtn.id = 'project-memory-consolidate-btn';
  refreshBtn.disabled = typeof apiMod.consolidateProjectMemory !== 'function';
  head.append(heading, refreshBtn);

  const body = document.createElement('div');
  body.className = 'project-memory-body';
  const loadingMsg = document.createElement('p');
  loadingMsg.className = 'project-empty';
  loadingMsg.textContent = 'Loading consolidated memory…';
  body.append(loadingMsg);
  card.append(head, body);
  hostEl.append(card);

  try {
    const data = await apiMod.getProjectMemory(projectId);
    if (hostEl.dataset.projectId !== projectId) return;
    renderMemoryCardBody(body, data);
  } catch (err) {
    if (hostEl.dataset.projectId === projectId) {
      renderMemoryError(body, err?.message || 'Could not load project memory.');
    }
  }
}

function renderMemoryError(body, message) {
  const errEl = document.createElement('p');
  errEl.className = 'project-status';
  errEl.dataset.error = 'true';
  errEl.textContent = message;
  body.replaceChildren(errEl);
}

function renderMemoryCardBody(body, data) {
  const snap = data?.memory_snapshot;
  if (!snap || typeof snap !== 'object') {
    const empty = document.createElement('p');
    empty.className = 'project-empty';
    empty.textContent = 'No consolidated session memory yet.';
    body.replaceChildren(empty);
    return;
  }
  const counts = [
    ['Sessions', (snap.sessions_scanned || []).length],
    ['Accepted claims', (snap.accepted_claims || []).length],
    ['Passed checks', (snap.passed_checks || []).length],
    ['Swarm notes', (snap.swarm_board || []).length],
    ['Results', (snap.notebook_results || []).length],
    ['Failed approaches', (snap.notebook_failed || []).length],
    ['Open questions', (snap.notebook_open || []).length],
  ];
  const stats = document.createElement('div');
  stats.className = 'project-memory-stats';
  for (const [label, value] of counts) {
    const pill = document.createElement('span');
    pill.className = 'badge';
    pill.textContent = `${label}: ${value}`;
    stats.append(pill);
  }
  const nodes = [stats];
  const highlights = [
    ...(snap.accepted_claims || []).slice(0, 3).map((c) => `Claim (${c.status}): ${c.summary}`),
    ...(snap.notebook_results || []).slice(0, 2).map((n) => `Result: ${n.text}`),
    ...(snap.notebook_failed || []).slice(0, 2).map((n) => `Failed: ${n.text}`),
    ...(snap.notebook_open || []).slice(0, 2).map((n) => `Open: ${n.text}`),
  ];
  if (highlights.length > 0) {
    const ul = document.createElement('ul');
    ul.className = 'project-memory-list';
    for (const line of highlights) {
      const li = document.createElement('li');
      renderMathTextInto(li, line);
      ul.append(li);
    }
    nodes.push(ul);
  } else {
    const none = document.createElement('p');
    none.className = 'project-empty';
    none.textContent = 'No active claims or notebook entries across linked sessions yet.';
    nodes.push(none);
  }
  body.replaceChildren(...nodes);
}

