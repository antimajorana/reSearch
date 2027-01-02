// Project notebook, session links, and research notes.
import * as api from '/assets/api.js';
import { renderMathTextInto, renderRichInto } from '/assets/math.js';
import { reconcileEdits, showSavedValues } from '/assets/project_edits.js';
import { focusProjectSource, initProjectLibrary, renderProjectLibrary } from '/assets/project_library.js';
import { initProjectValidation, loadProjectValidation, setValidationProject } from '/assets/project_validation.js';
import {
  initProjectExperiments, loadProjectExperiments, refreshExperimentSessions, setExperimentProject,
} from '/assets/experiments.js';
import {
  createProjectTabController, downloadProjectBackup, normalizeProjectTab,
  refreshProjectMemoryPanel, renderProjectNotesList, renderProjectSessionsList,
  restoreProjectBackup, selectOption, setupProjectActionsMenu,
} from '/assets/projects_tabs.js';

export { normalizeProjectTab };

const byId = (id) => document.getElementById(`project-${id}`);
const sessionIds = (project) => project?.session_ids || [];
const settingLabels = { title: 'Project name', question: 'Research question', conventions: 'Pinned conventions' };
const drafts = new Map();
let callbacks = {};
let tabController = null;
let actionsMenu = null;
let projects = [];
let currentProject = null;
let loadRequest = 0;
let loading = false;
let linking = false;
let edit = null;
let promotion = null;
let savingPromotion = false;

export function initProjects(opts) {
  callbacks = opts;
  initProjectLibrary({
    onNotify: callbacks.onNotify,
    onChanged: acceptProjectUpdate,
    onOpenSession: callbacks.onOpenSourceSession,
  });
  initProjectValidation({
    getSessions: callbacks.getSessions,
    onNotify: callbacks.onNotify,
    onOpenSession: callbacks.onOpenSession,
  });
  initProjectExperiments({
    getSessions: callbacks.getSessions,
    onOpenSession: callbacks.onOpenSession,
    onForkCreated: async (projectId) => {
      try {
        await callbacks.onSessionsChanged?.();
        if (currentProject?.id === projectId) acceptProjectUpdate(await api.getProject(projectId));
      } catch (error) {
        callbacks.onNotify?.('Could not refresh project sessions. ' + error.message);
      }
    },
  });

  document.getElementById('projects-open-btn').addEventListener('click', () => {
    if (byId('overview').hidden) openProjects(callbacks.getActiveProjectId());
    else closeProjects(true);
  });
  byId('select').addEventListener('change', () => selectProject(byId('select').value));
  byId('create-btn').addEventListener('click', () => editProject(null));
  byId('edit-btn').addEventListener('click', () => editProject(currentProject));
  byId('edit-cancel').addEventListener('click', () => closeEditor(true));
  byId('edit-form').addEventListener('submit', saveProject);
  byId('new-session').addEventListener('click', createProjectSession);
  byId('link-session-form').addEventListener('submit', linkSession);
  byId('restore-btn')?.addEventListener('click', () => byId('restore-file').click());
  byId('backup-btn')?.addEventListener('click', () => downloadProjectBackup(currentProject, byId('backup-btn'), showStatus));
  byId('restore-file')?.addEventListener('change', (ev) => restoreProjectBackup(ev, byId('restore-btn'), {
    showStatus,
    onSessionsChanged: callbacks.onSessionsChanged,
    onOpenProject: openProjects,
  }));
  byId('promote-cancel').addEventListener('click', () => { promotion = null; renderPromotion(); });
  byId('promote-form').addEventListener('submit', savePromotion);
  byId('promote-source').addEventListener('change', updatePromotionEvidenceInputs);

  for (const id of ['finding', 'open-question']) {
    byId(`${id}-form`).addEventListener('submit', (ev) => saveNote(ev, id));
    byId(`${id}-text`).addEventListener('input', rememberDraft);
  }
  byId('finding-kind').addEventListener('change', rememberDraft);

  actionsMenu = setupProjectActionsMenu(byId);
  tabController = createProjectTabController({
    byId,
    onLoadValidation: loadProjectValidation,
    onLoadExperiments: loadProjectExperiments,
  });
  if (typeof globalThis !== 'undefined') {
    globalThis.__reSearchPromoteStep = (sessionId, entry, projectId = null) =>
      promoteProjectStep(sessionId, projectId, entry);
  }
}

export async function openProjects(preferredId = null, section = 'overview') {
  const opening = byId('overview').hidden;
  byId('overview').hidden = false;
  document.getElementById('app-shell').setAttribute('data-project-overview', 'true');
  const toggle = document.getElementById('projects-open-btn');
  toggle.textContent = 'Back to research';
  toggle.setAttribute('aria-expanded', 'true');
  if (opening) callbacks.onVisibilityChange?.(true);
  byId('page-title').focus();
  selectSection(section);

  const request = ++loadRequest;
  setLoading(true);
  showStatus('Loading projects…');
  try {
    const data = await api.listProjects();
    if (request !== loadRequest) return;
    // Keep a mutation response newer than a request that was already in flight.
    const loaded = data.projects || [];
    const prior = new Map(projects.map((project) => [project.id, project]));
    for (const project of loaded) prior.set(project.id, newerProject(prior.get(project.id), project));
    projects = [...prior.values()];
    const id = preferredId || currentProject?.id || rememberedProject();
    const selected = projects.find((project) => project.id === id) || projects[0] || null;
    setLoading(false);
    displayProject(selected);
    showStatus(selected ? '' : 'Create a project to collect its question, findings, and sources.');
  } catch (err) {
    if (request !== loadRequest) return;
    setLoading(false);
    displayProject(currentProject);
    showStatus(`Could not load projects: ${err.message}`, true);
  }
}

export function closeProjects(restoreFocus = false) {
  if (byId('overview')?.hidden !== false) return;
  actionsMenu?.close();
  promotion = null;
  renderPromotion();
  byId('overview').hidden = true;
  document.getElementById('app-shell').removeAttribute('data-project-overview');
  const toggle = document.getElementById('projects-open-btn');
  toggle.textContent = 'Projects';
  toggle.setAttribute('aria-expanded', 'false');
  callbacks.onVisibilityChange?.(false);
  if (restoreFocus) toggle.focus();
}

async function selectProject(id) {
  if (!id) return;
  callbacks.onProjectSelected?.();
  const request = ++loadRequest;
  setLoading(true);
  closeEditor();
  showStatus('Loading project…');
  try {
    const project = await api.getProject(id);
    if (request !== loadRequest) return;
    setLoading(false);
    displayProject(acceptProjectUpdate(project));
    showStatus('');
  } catch (err) {
    if (request !== loadRequest) return;
    setLoading(false);
    displayProject(currentProject);
    showStatus(`Could not open project: ${err.message}`, true);
  }
}

function setLoading(value) {
  loading = value;
  byId('create-btn').disabled = loading;
  if (loading) byId('notebook').hidden = true;
}

function newerProject(previous, response) {
  return previous && previous.revision > response.revision ? previous : response;
}

function acceptProjectUpdate(response) {
  if (!response?.id) return null;
  const index = projects.findIndex((project) => project.id === response.id);
  const project = newerProject(projects[index], response);
  if (index < 0) projects.push(project);
  else projects[index] = project;
  if (currentProject?.id === project.id) displayProject(project);
  else renderPicker();
  return project;
}

function displayProject(project) {
  if (currentProject?.id !== project?.id) {
    rememberDraft();
    closeEditor();
    const draft = drafts.get(project?.id);
    byId('finding-text').value = draft?.finding || '';
    byId('finding-kind').value = draft?.kind || 'finding';
    byId('open-question-text').value = draft?.question || '';
  }
  currentProject = project;
  const backupBtn = byId('backup-btn');
  if (backupBtn) backupBtn.hidden = !project;
  if (project) rememberProject(project.id);
  renderPicker();
  byId('notebook').hidden = !project || Boolean(edit) || loading;
  renderProjectLibrary(project);
  setValidationProject(project);
  setExperimentProject(project);
  if (!project) return;
  renderMathTextInto(byId('title'), project.title);
  renderRichInto(byId('question'), project.question || 'No research question recorded.');
  renderRichInto(byId('conventions'), project.conventions || 'No conventions pinned.');
  renderNotes(project, false);
  renderNotes(project, true);
  refreshProjectSessions();
  renderPromotion();
  void refreshProjectMemoryPanel(byId('memory-host'), project, api, callbacks.onNotify);
}

function selectSection(section) {
  return tabController?.selectSection(section) || normalizeProjectTab(section);
}

function renderPicker() {
  const select = byId('select');
  select.replaceChildren();
  if (projects.length === 0) {
    select.append(selectOption('', 'No projects'));
    select.disabled = true;
    return;
  }
  select.disabled = false;
  for (const project of projects) select.append(selectOption(project.id, project.title));
  if (currentProject) select.value = currentProject.id;
}

function editProject(project) {
  edit = { original: project, id: project?.id };
  actionsMenu?.close();
  byId('edit-form').hidden = false;
  byId('edit-conflicts').hidden = true;
  byId('edit-save').textContent = 'Save project';
  setEditorBusy(false);
  byId('notebook').hidden = true;
  byId('title-input').value = project?.title || '';
  byId('question-input').value = project?.question || '';
  byId('conventions-input').value = project?.conventions || '';
  byId('title-input').focus();
  showStatus('');
}

function setEditorBusy(busy) {
  byId('edit-save').disabled = busy;
  for (const name of Object.keys(settingLabels)) byId(`${name}-input`).readOnly = busy;
}

function closeEditor(restoreFocus = false) {
  const prior = edit;
  edit = null;
  byId('edit-form').hidden = true;
  byId('notebook').hidden = !currentProject || loading;
  if (restoreFocus && prior) byId(prior.id ? 'edit-btn' : 'create-btn').focus();
}

async function saveProject(ev) {
  ev.preventDefault();
  const request = edit;
  const save = byId('edit-save');
  if (!request || save.disabled) return;
  let payload = {
    title: byId('title-input').value.trim(),
    question: byId('question-input').value.trim(),
    conventions: byId('conventions-input').value.trim(),
  };
  if (!payload.title) {
    showStatus('Enter a project name.', true);
    return;
  }
  setEditorBusy(true);
  try {
    let response;
    if (request.id) {
      try {
        response = await api.updateProject(request.id, { ...payload, revision: request.original.revision });
      } catch (err) {
        if (err.status !== 409 || request !== edit) throw err;
        const latest = acceptProjectUpdate(await api.getProject(request.id));
        if (request !== edit) return;
        const { values, conflicts } = reconcileEdits(request.original, payload, latest);
        request.original = latest;
        for (const [name, value] of Object.entries(values)) byId(`${name}-input`).value = value;
        showSavedValues(byId('edit-conflicts'), conflicts, latest, settingLabels);
        if (conflicts.length) {
          showStatus('The saved values changed while you were editing. Compare them with your draft before saving.', true);
          save.textContent = 'Save my edits';
          return;
        }
        payload = values;
        response = await api.updateProject(request.id, { ...payload, revision: latest.revision });
      }
    } else {
      response = await api.createProject(payload);
    }
    const project = acceptProjectUpdate(response);
    if (request === edit) {
      closeEditor();
      displayProject(project);
      const section = selectSection(promotion ? 'findings' : 'overview');
      if (!byId('overview').hidden) tabController?.getTabButton(section)?.focus();
      showStatus('');
    }
    callbacks.onNotify('Project saved.');
  } catch (err) {
    if (request === edit) {
      showStatus(err.status === 409 ? 'Another change arrived during the save. Your draft is still here. Save again to review it.' : err.message, true);
    }
  } finally {
    if (!edit || request === edit) setEditorBusy(false);
  }
}

export function refreshProjectSessions() {
  if (!currentProject) return;
  renderProjectSessionsList(byId, currentProject, callbacks.getSessions(), linking, callbacks.onOpenSession);
  refreshExperimentSessions();
}

async function createProjectSession() {
  const projectId = currentProject?.id;
  const button = byId('new-session');
  if (!projectId || button.disabled) return;
  button.disabled = true;
  try {
    await callbacks.onCreateSession(projectId);
  } finally {
    button.disabled = false;
  }
}

async function linkSession(ev) {
  ev.preventDefault();
  const projectId = currentProject?.id;
  const id = byId('link-session-select').value;
  const button = byId('link-session-btn');
  if (!projectId || !id || button.disabled) return;
  linking = true;
  button.disabled = true;
  showStatus('');
  try {
    acceptProjectUpdate(await api.linkProjectSession(projectId, id));
    await callbacks.onSessionsChanged();
    callbacks.onNotify('Session linked.');
  } catch (err) {
    if (currentProject?.id === projectId) showStatus(err.message, true);
  } finally {
    linking = false;
    refreshProjectSessions();
  }
}

function renderNotes(project, questions) {
  renderProjectNotesList(byId(questions ? 'open-question-list' : 'finding-list'), project, questions, {
    onOpenSession: (sid, eid) => callbacks.onOpenSession(sid, eid),
    onOpenPaper: (note) => {
      selectSection('sources');
      if (!focusProjectSource(note.source_id) && note.session_id) {
        callbacks.onOpenSourceSession?.(note.session_id, note.source_id);
      }
    },
    onRemove: removeNote,
  });
}

function rememberDraft() {
  if (!currentProject) return;
  drafts.set(currentProject.id, {
    finding: byId('finding-text').value,
    kind: byId('finding-kind').value,
    question: byId('open-question-text').value,
  });
}

async function saveNote(ev, id) {
  ev.preventDefault();
  const projectId = currentProject?.id;
  const textInput = byId(`${id}-text`);
  const draftText = textInput.value;
  const text = draftText.trim();
  const button = ev.currentTarget.querySelector('[type="submit"]');
  if (!projectId || !text || button.disabled) return;
  const field = id === 'finding' ? 'finding' : 'question';
  const kind = id === 'finding' ? byId('finding-kind').value : 'open_question';
  rememberDraft();
  button.disabled = true;
  showStatus('');
  try {
    acceptProjectUpdate(await api.addProjectItem(projectId, { kind, text }));
    if (currentProject?.id === projectId && textInput.value === draftText) {
      textInput.value = '';
      rememberDraft();
    } else {
      const savedDraft = drafts.get(projectId);
      if (savedDraft?.[field] === draftText) savedDraft[field] = '';
    }
    callbacks.onNotify('Note added.');
  } catch (err) {
    if (currentProject?.id === projectId) showStatus(err.message, true);
  } finally {
    button.disabled = false;
  }
}

async function removeNote(projectId, note) {
  if (!window.confirm('Remove this project note?')) return;
  showStatus('');
  try {
    acceptProjectUpdate(await api.deleteProjectItem(projectId, note.id));
  } catch (err) {
    if (currentProject?.id === projectId) showStatus(err.message, true);
  }
}

export async function promoteProjectStep(sessionId, projectId, entry) {
  if (!sessionId || !entry?.entry_id) return;
  const resolvedProjectId = projectId || callbacks.getActiveProjectId?.() || null;
  const failed = entry.status === 'rejected'
    || entry.status === 'superseded'
    || Boolean(entry.superseded_by)
    || entry.badge?.effective === 'failed'
    || entry.badge?.own === 'failed';
  const draft = {
    sessionId,
    projectId: resolvedProjectId,
    entryId: entry.entry_id,
    kind: failed ? 'failed_approach' : 'finding',
  };
  promotion = draft;
  byId('promote-text').value = (entry.summary || entry.details || entry.entry_id).slice(0, 4000);
  byId('promote-source').value = '';
  byId('promote-location').value = '';
  byId('promote-quote').value = '';
  byId('promote-evidence').open = false;
  await openProjects(resolvedProjectId, 'findings');
  if (promotion === draft && !byId('overview').hidden) {
    if (currentProject && !byId('findings-panel').hidden) {
      byId('promote-text').focus();
    } else if (!currentProject && byId('page-status')?.dataset?.error !== 'true') {
      editProject(null);
      showStatus('Create a project to save this proof finding.');
    }
  }
}

export function promoteFindingStep(sessionId, entry, projectId = null) {
  return promoteProjectStep(sessionId, projectId, entry);
}

function renderPromotion() {
  const form = byId('promote-form');
  if (!form) return;
  form.hidden = !promotion;
  if (!promotion || !currentProject) return;
  const linked = sessionIds(currentProject).includes(promotion.sessionId);
  const otherProject = promotion.projectId && promotion.projectId !== currentProject.id;
  byId('promote-label').textContent = `Proof step ${promotion.entryId}${promotion.kind === 'failed_approach' ? ' · failed approach' : ''}`;
  const sources = currentProject.sources || [];
  const select = byId('promote-source');
  const previousSource = select.value;
  select.replaceChildren(selectOption('', sources.length ? 'No paper selected' : 'No project papers'));
  for (const source of sources) select.append(selectOption(source.id, source.title));
  const sameSource = sources.some((source) => source.id === previousSource);
  select.value = sameSource ? previousSource : '';
  select.disabled = sources.length === 0;
  updatePromotionEvidenceInputs();
  const button = byId('promote-save');
  button.textContent = otherProject ? 'Choose the step’s project' : linked ? 'Add linked note' : 'Link session and add note';
  button.disabled = Boolean(otherProject) || savingPromotion;
}

function updatePromotionEvidenceInputs() {
  const hasPaper = Boolean(byId('promote-source').value);
  byId('promote-location').disabled = !hasPaper;
  byId('promote-quote').disabled = !hasPaper;
}

async function savePromotion(ev) {
  ev.preventDefault();
  const projectId = currentProject?.id;
  const saved = promotion;
  const text = byId('promote-text').value.trim();
  const button = byId('promote-save');
  if (!projectId || !saved || !text || button.disabled) return;
  const sourceId = byId('promote-source').value;
  const evidence = sourceId ? {
    source_id: sourceId,
    location: byId('promote-location').value.trim() || undefined,
    quote: byId('promote-quote').value.trim() || undefined,
  } : {};
  savingPromotion = true;
  button.disabled = true;
  showStatus('');
  try {
    if (!sessionIds(currentProject).includes(saved.sessionId)) {
      const record = await api.linkProjectSession(projectId, saved.sessionId);
      saved.projectId = projectId;
      acceptProjectUpdate(record);
      await callbacks.onSessionsChanged();
    }
    acceptProjectUpdate(await api.addProjectItem(projectId, {
      kind: saved.kind,
      text,
      session_id: saved.sessionId,
      entry_id: saved.entryId,
      ...evidence,
    }));
    if (promotion === saved) promotion = null;
    callbacks.onEvidenceChanged?.(saved.sessionId);
    callbacks.onNotify('Proof step added to project.');
  } catch (err) {
    if (currentProject?.id === projectId) showStatus(err.message, true);
  } finally {
    savingPromotion = false;
    renderPromotion();
  }
}

function showStatus(text, error = false) {
  const status = byId('page-status');
  status.hidden = !text;
  status.textContent = text;
  status.dataset.error = String(error);
}

function rememberedProject() {
  try { return window.localStorage.getItem('re-search-project'); } catch { return null; }
}

function rememberProject(id) {
  try { window.localStorage.setItem('re-search-project', id); } catch { /* optional */ }
}
