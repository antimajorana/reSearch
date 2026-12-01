// Tabs 3 & 4: Unified Literature & Sources Canvas (arXiv/INSPIRE/Crossref/S2) and isolated Explain Canvas.
import * as api from '/assets/api.js';
import { renderLatexPreview, renderRichBlock, renderRichInline } from '/assets/rich_render.js';
import { getModelChoice } from '/assets/model_picker.js';
import { linksForIngestedSource, resolveSourceTitle, sessionPaperReferences, sessionSourcesUsed } from '/assets/source_links.js';
import { buildSourceLinkChips, createLiteratureController, createPassageSearchController, createPillButton, el, mergeUnifiedSources, renderUnifiedSources, sourceFiles } from '/assets/canvas_sources_search.js';

function sideModelPayload() {
  const c = getModelChoice();
  return c ? { provider: c.provider, model: c.model } : {};
}

let usedSourcesListEl = null;
let sourcesListEl = null;
let sidetalkStreamEl = null;
let sidetalkFormEl = null;
let sidetalkInputEl = null;
let passageController = null;
let literatureController = null;
let formalObserver = null;
let currentSessionId = null;
let projectLibraryTarget = null;
let sessionRevision = 0;
let sourcesRequest = 0;
let sidetalkRequest = 0;
let sidetalkHistory = Promise.resolve();
let notifyFn = () => {};
let onSelectStepRef = () => {};
let onCountsChange = () => {};
let callbacks = {};
let lastSourcesCount = 0;
let lastSidetalkCount = 0;
let readerState = { sessionId: null };
let readerOpenRequest = 0;
let readerRequest = 0;

function unifiedSourcesContainer() {
  return usedSourcesListEl || sourcesListEl;
}

function findFormalLibrarySection() {
  return document.querySelector?.('.formal-library')
    || document.getElementById('formal-library-form')?.closest?.('details')
    || null;
}

function isFormalLibraryAvailable(sess) {
  if (sess && typeof sess === 'object') {
    if (typeof sess.formal_library_available === 'boolean') return sess.formal_library_available;
    if (typeof sess.physlib_available === 'boolean') return sess.physlib_available;
    if (sess.formal_library && typeof sess.formal_library.configured === 'boolean') {
      return sess.formal_library.configured;
    }
    if (typeof sess.workspace_root === 'string') return Boolean(sess.workspace_root.trim());
  }
  const queryEl = document.getElementById('formal-library-query');
  const submitEl = document.getElementById('formal-library-form')?.querySelector?.('button[type="submit"]');
  if (queryEl && 'disabled' in queryEl) return !queryEl.disabled && !(submitEl && submitEl.disabled);
  return false;
}

export function syncFormalLibraryVisibility(sess = null) {
  const section = findFormalLibrarySection();
  if (!section) return false;
  const available = isFormalLibraryAvailable(sess);
  section.hidden = !available;
  if (!available && 'open' in section) section.open = false;
  return available;
}

function observeFormalLibrary() {
  formalObserver?.disconnect?.();
  formalObserver = null;
  const queryEl = document.getElementById('formal-library-query');
  if (typeof MutationObserver !== 'function' || !queryEl || typeof queryEl.nodeType !== 'number') return;
  try {
    formalObserver = new MutationObserver(() => syncFormalLibraryVisibility());
    formalObserver.observe(queryEl, { attributes: true, attributeFilter: ['disabled'] });
  } catch {
    formalObserver = null;
  }
}

function reconcileSourcesLayout() {
  if (!usedSourcesListEl) return;
  const usedHeading = usedSourcesListEl.previousElementSibling;
  if (usedHeading && /^sources\s+used$/i.test((usedHeading.textContent || '').trim())) {
    usedHeading.textContent = 'Sources';
  }
  if (sourcesListEl) {
    sourcesListEl.hidden = true;
    sourcesListEl.replaceChildren();
    const savedHeading = sourcesListEl.previousElementSibling;
    if (savedHeading && /^saved\s+files$/i.test((savedHeading.textContent || '').trim())) {
      savedHeading.hidden = true;
    }
  }
}

export function initSourcesAndSidetalk(opts = {}) {
  callbacks = opts;
  notifyFn = opts.onNotify || (() => {});
  onSelectStepRef = opts.onSelectStepRef || (() => {});
  onCountsChange = opts.onCountsChange || (() => {});
  usedSourcesListEl = document.getElementById('used-sources-list');
  sourcesListEl = document.getElementById('sources-list');
  sidetalkStreamEl = document.getElementById('sidetalk-stream');
  sidetalkFormEl = document.getElementById('sidetalk-form');
  sidetalkInputEl = document.getElementById('sidetalk-input');

  reconcileSourcesLayout();
  syncFormalLibraryVisibility(null);
  observeFormalLibrary();

  passageController = createPassageSearchController({
    getSessionId: () => currentSessionId,
    getSessionRevision: () => sessionRevision,
    onOpenSource: openSessionSource,
    onNotify: notifyFn,
  });
  literatureController = createLiteratureController({
    getSessionId: () => currentSessionId,
    getSessionRevision: () => sessionRevision,
    onAfterSearch: loadSessionSources,
    onOpenSource: openSessionSource,
    onWireProjectLibrary: wireProjectLibraryButton,
    onNotify: notifyFn,
  });

  sidetalkFormEl?.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    await handleSidetalkSubmit();
  });
  for (const [id, fmt] of [['explain-export-md-btn', 'explain_md'], ['explain-export-html-btn', 'explain_html']]) {
    document.getElementById(id)?.addEventListener('click', () => (
      currentSessionId
        ? import('/assets/canvas_latex.js').then((m) => m.downloadSessionExport(
          api.exportUrl(currentSessionId, fmt),
          `${currentSessionId}-explain.${fmt === 'explain_html' ? 'html' : 'md'}`,
          notifyFn,
        )).catch((err) => notifyFn(`Export failed: ${err?.message || String(err)}`))
        : notifyFn('Select or create a session before exporting Explain.')
    ));
  }
  wireSourceReaderModal();
}

export async function refreshSourcesAndSidetalk(sessionId) {
  if (sessionId !== currentSessionId) {
    currentSessionId = sessionId;
    sessionRevision += 1;
    [sourcesListEl, usedSourcesListEl, sidetalkStreamEl].forEach((c) => c?.replaceChildren());
    passageController?.reset();
    literatureController?.reset();
    if (sidetalkInputEl) sidetalkInputEl.value = '';
    lastSourcesCount = 0;
    lastSidetalkCount = 0;
    onCountsChange({ sources: 0, sidetalk: 0 });
    readerOpenRequest += 1;
    document.getElementById('source-reader-dialog')?.close();
    readerState.sessionId = null;
    if (!sessionId) syncFormalLibraryVisibility(null);
  }
  if (!sessionId) return;
  sidetalkHistory = loadSidetalk(sessionId);
  await Promise.all([loadSessionSources(sessionId), sidetalkHistory]);
}

export function setProjectLibraryTarget(projectId) {
  projectLibraryTarget = projectId;
  for (const list of [...(literatureController?.getContainers() || []), usedSourcesListEl, sourcesListEl]) {
    for (const btn of list?.querySelectorAll?.('.save-project-source') || []) btn.hidden = !projectLibraryTarget;
  }
}

function wireProjectLibraryButton(button, sessionId, sourceId, paper) {
  if (!button) return;
  button.hidden = !projectLibraryTarget;
  button.addEventListener('click', async () => {
    const projectId = projectLibraryTarget;
    if (!projectId || sessionId !== currentSessionId || !callbacks.onAddToProjectLibrary) return;
    button.disabled = true;
    try {
      const payload = { ...paper, title: Array.from(paper.title).slice(0, 256).join('') };
      if (sourceId) {
        payload.session_id = sessionId;
        payload.source_id = sourceId;
      }
      await callbacks.onAddToProjectLibrary(projectId, payload);
    } catch (err) {
      notifyFn(`Could not save the paper. ${err.message}`);
    } finally {
      button.disabled = false;
    }
  });
}

export async function loadSessionSources(sessionId) {
  const targetList = unifiedSourcesContainer();
  if (!targetList || !sessionId || sessionId !== currentSessionId) return;
  const revision = sessionRevision;
  const request = ++sourcesRequest;
  try {
    const sess = await api.getSession(sessionId);
    if (revision !== sessionRevision || request !== sourcesRequest) return;
    syncFormalLibraryVisibility(sess);
    const sources = Array.isArray(sess?.sources) ? sess.sources : [];
    const papers = sessionPaperReferences(sess?.events, sources);
    const used = sessionSourcesUsed(sess);
    const unified = mergeUnifiedSources(used, sources);
    renderUnifiedSources(targetList, unified, {
      sessionId,
      onOpenSessionSource: openSessionSource,
      onOpenSavedSource: (sid, src, readableFiles, extLinks) => {
        readerOpenRequest += 1;
        openSourceReader(sid, src, readableFiles, extLinks);
      },
      onSelectStepRef,
      onWireProjectLibrary: wireProjectLibraryButton,
    });
    if (usedSourcesListEl && sourcesListEl) {
      sourcesListEl.hidden = true;
      sourcesListEl.replaceChildren();
    }
    literatureController?.renderSearchHistory(papers, sessionId);
    lastSourcesCount = unified.length;
    onCountsChange({ sources: lastSourcesCount, sidetalk: lastSidetalkCount });
  } catch (error) {
    if (revision === sessionRevision && request === sourcesRequest) {
      targetList.textContent = `Could not load session sources. ${error.message}`;
      lastSourcesCount = 0;
      onCountsChange({ sources: 0, sidetalk: lastSidetalkCount });
    }
  }
}

export async function openSessionSource(sessionId, sourceId, preferredPath, anchor) {
  if (!sourceId || sessionId !== currentSessionId) return false;
  const revision = sessionRevision;
  const request = ++readerOpenRequest;
  const opener = document.activeElement;
  try {
    const data = await api.getSession(sessionId);
    if (revision !== sessionRevision || request !== readerOpenRequest) return false;
    const source = data?.sources?.findLast((item) => item.source_id === sourceId
      && (!preferredPath || sourceFiles(item).includes(preferredPath)));
    const files = source ? sourceFiles(source) : [];
    if (files.length === 0) {
      notifyFn('This source file is unavailable.');
      return false;
    }
    if (preferredPath) {
      files.splice(files.indexOf(preferredPath), 1);
      files.unshift(preferredPath);
    }
    return await openSourceReader(sessionId, source, files, linksForIngestedSource(source), anchor, opener);
  } catch (err) {
    if (revision === sessionRevision && request === readerOpenRequest) {
      notifyFn(`Could not open the source. ${err.message}`);
    }
    return false;
  }
}

async function loadSidetalk(sessionId) {
  if (!sidetalkStreamEl || !sessionId) return;
  const revision = sessionRevision;
  const request = ++sidetalkRequest;
  try {
    const data = await api.getSidetalk(sessionId);
    if (revision !== sessionRevision || request !== sidetalkRequest) return;
    const turns = Array.isArray(data) ? data : data.turns || data.messages || [];
    lastSidetalkCount = turns.length;
    onCountsChange({ sources: lastSourcesCount, sidetalk: lastSidetalkCount });
    sidetalkStreamEl.replaceChildren();
    if (turns.length === 0) {
      sidetalkStreamEl.append(el('div', 'source-empty',
        'Ask Explain clarifying questions here without altering the verified proof chain.'));
      return;
    }
    for (const t of turns) appendSidetalkPair(t.question || t.q || '', t.answer || t.a || '');
  } catch {
    // Empty Explain stream
  }
}

export async function askInExplain(question) {
  if (!currentSessionId || !question || !sidetalkInputEl) return;
  sidetalkInputEl.value = question;
  await handleSidetalkSubmit();
}

async function handleSidetalkSubmit() {
  const sessionId = currentSessionId;
  const revision = sessionRevision;
  if (!sessionId || !sidetalkInputEl) return;
  const question = sidetalkInputEl.value.trim();
  if (!question) return;
  sidetalkInputEl.value = '';
  await sidetalkHistory;
  if (revision !== sessionRevision) return;
  appendSidetalkPair(question, 'Thinking...');
  const pendingNode = sidetalkStreamEl ? sidetalkStreamEl.lastElementChild : null;

  try {
    const resp = await api.postSidetalk(sessionId, { question, ...sideModelPayload() });
    if (revision !== sessionRevision) return;
    const answer = (resp && (resp.answer || resp.text || resp.a)) || '';
    if (pendingNode) pendingNode.remove();
    appendSidetalkPair(question, answer);
    lastSidetalkCount += 1;
    onCountsChange({ sources: lastSourcesCount, sidetalk: lastSidetalkCount });
  } catch (err) {
    if (revision !== sessionRevision) return;
    if (pendingNode) pendingNode.remove();
    appendSidetalkPair(question, `Error: ${err.message}`);
  }
}

function appendSidetalkPair(question, answer) {
  if (!sidetalkStreamEl) return;
  const sessionId = currentSessionId;
  const revision = sessionRevision;
  if (sidetalkStreamEl.children.length === 1 && !sidetalkStreamEl.firstElementChild?.classList?.contains('source-card')) {
    sidetalkStreamEl.replaceChildren();
  }
  const card = el('div', 'source-card');
  const qEl = el('div', 'sidetalk-q rich-prose');
  const ansEl = el('div', 'sidetalk-ans rich-prose');
  const refsBox = el('div', 'sidetalk-refs');
  card.append(qEl, ansEl, refsBox);
  renderRichBlock(qEl, question);
  renderRichBlock(ansEl, answer);

  const stepMatches = Array.from(new Set((String(answer).match(/\be-\d+\b/g) || [])));
  for (const stepId of stepMatches) {
    refsBox.append(createPillButton(`Inspect ${stepId}`, () => {
      if (revision === sessionRevision) onSelectStepRef(stepId);
    }));
  }
  const ansText = String(answer ?? '').trim();
  if (ansText && ansText !== 'Thinking...' && !ansText.startsWith('Error:')) {
    const pinBtn = createPillButton('Pin to Conventions', async () => {
      if (revision !== sessionRevision || !sessionId) return;
      pinBtn.disabled = true;
      try {
        const clean = ansText.length > 1500 ? `${ansText.slice(0, 1500).trimEnd()}…` : ansText;
        const resp = await api.promoteExplain(sessionId, { target: 'conventions', text: clean });
        if (revision !== sessionRevision) return;
        if (typeof callbacks.onConventionsPromoted === 'function') callbacks.onConventionsPromoted(resp);
        notifyFn(ansText.length > 1500 ? 'Pinned trimmed Explain excerpt to session conventions.' : 'Pinned Explain note to conventions.');
      } catch (err) {
        if (revision !== sessionRevision) return;
        if (err && err.status === 400 && /2000|exceeds/i.test(err.message || '')) {
          notifyFn('Conventions limit (2000 chars) reached — trim existing conventions in the Conventions popover.');
          const pop = document.getElementById('conventions-popover');
          if (pop && pop.hidden) document.getElementById('conventions-btn')?.click();
        } else {
          notifyFn(`Could not pin to conventions: ${err.message}`);
        }
      } finally {
        pinBtn.disabled = false;
      }
    });
    const sendBtn = createPillButton('Send to Orchestrator', async () => {
      if (revision !== sessionRevision || !sessionId) return;
      sendBtn.disabled = true;
      try {
        const sendText = ansText.length > 3900 ? `${ansText.slice(0, 3900).trimEnd()}…` : ansText;
        const resp = await api.promoteExplain(sessionId, { target: 'steer', text: sendText });
        if (revision !== sessionRevision) return;
        if (resp && resp.mode === 'steer') {
          notifyFn('Sent to active Orchestrator as live steer.');
        } else {
          callbacks.onPromoteToComposer?.((resp && resp.text) || answer);
          notifyFn('Loaded Explain note into composer.');
        }
      } catch (err) {
        if (revision === sessionRevision) notifyFn(`Could not send to Orchestrator: ${err.message}`);
      } finally {
        sendBtn.disabled = false;
      }
    });
    refsBox.append(pinBtn, sendBtn);
  }
  sidetalkStreamEl.appendChild(card);
  sidetalkStreamEl.scrollTop = sidetalkStreamEl.scrollHeight;
}

function wireSourceReaderModal() {
  const dialog = document.getElementById('source-reader-dialog');
  const fileSel = document.getElementById('source-reader-file');
  document.getElementById('source-reader-close')?.addEventListener('click', () => dialog?.close());
  dialog?.addEventListener('click', (event) => { if (event.target === dialog) dialog.close(); });
  dialog?.addEventListener('close', () => {
    if (dialog.open) return;
    const sameSession = readerState.sessionId === currentSessionId;
    const opener = readerState.opener;
    readerState = { sessionId: null };
    readerOpenRequest += 1;
    readerRequest += 1;
    if (!sameSession) return;
    if (opener?.isConnected) opener.focus({ preventScroll: true });
    else document.querySelector?.('.canvas-tab[aria-selected="true"]')?.focus({ preventScroll: true });
  });
  fileSel?.addEventListener('change', () => loadSourceReaderFile(fileSel.value));
  for (const mode of ['rendered', 'raw']) {
    document.getElementById('source-reader-mode-' + mode)?.addEventListener('click', () => {
      readerState.mode = mode;
      applyReaderMode();
      renderReaderContent();
    });
  }
}

function applyReaderMode() {
  for (const mode of ['rendered', 'raw']) {
    const button = document.getElementById('source-reader-mode-' + mode);
    const selected = readerState.mode === mode;
    button?.classList?.toggle('is-active', selected);
    button?.setAttribute?.('aria-pressed', String(selected));
  }
}

async function openSourceReader(sessionId, source, files, links, anchor, opener = document.activeElement) {
  const dialog = document.getElementById('source-reader-dialog');
  if (!dialog || !files.length || sessionId !== currentSessionId) return false;
  const path = files[0];
  readerState = {
    sessionId,
    anchor: anchor ? { ...anchor, path } : null,
    mode: anchor?.start_line ? 'raw' : 'rendered',
    opener,
  };
  const title = document.getElementById('source-reader-title');
  const fileSelect = document.getElementById('source-reader-file');
  const linkContainer = document.getElementById('source-reader-ext-links');
  if (title) renderRichInline(title, resolveSourceTitle(source));
  linkContainer?.replaceChildren(...buildSourceLinkChips(links));
  if (fileSelect) {
    fileSelect.replaceChildren(...files.map((file) => {
      const opt = el('option', '', file);
      opt.value = file;
      return opt;
    }));
    fileSelect.value = path;
  }
  applyReaderMode(); const menu = document?.getElementById?.('topbar-session-menu'); if (menu) { menu.open = false; document?.getElementById?.('topbar-session-menu-btn')?.setAttribute?.('aria-expanded', 'false'); }
  if (!dialog.open) dialog.showModal();
  document.getElementById('source-reader-close')?.focus?.({ preventScroll: true });
  return await loadSourceReaderFile(path);
}

async function loadSourceReaderFile(path) {
  const body = document.getElementById('source-reader-body');
  const status = document.getElementById('source-reader-status');
  const sessionId = readerState.sessionId;
  if (!path || !sessionId || !body || !status) return false;
  const revision = sessionRevision;
  const request = ++readerRequest;
  const anchor = readerState.anchor?.path === path ? readerState.anchor : null;
  readerState.currentPath = path;
  readerState.fullText = null;
  readerState.citedRange = null;
  body.replaceChildren();
  body.scrollTop = 0;
  status.textContent = 'Loading source…';
  try {
    const data = await api.readSourceFile(sessionId, path, anchor);
    if (revision !== sessionRevision || request !== readerRequest) return false;
    if (anchor?.file_sha256 && data?.file_sha256 !== anchor.file_sha256) {
      status.textContent = 'This file does not match the SHA-256 in the evidence record.';
      return false;
    }
    const text = data?.content ?? data?.text ?? '';
    const offset = (data?.first_line || 1) - 1;
    const range = anchor && citedLineRange(text, anchor.start_line - offset, (anchor.end_line ?? anchor.start_line) - offset, data?.truncated);
    readerState.fullText = text;
    readerState.citedRange = range;
    if (anchor?.start_line && !range) {
      status.textContent = 'The cited lines are outside this preview. The recorded excerpt is in the evidence.';
    } else {
      const line = range && (anchor.start_line === anchor.end_line ? `Line ${anchor.start_line}`
        : `Lines ${anchor.start_line}–${anchor.end_line}`);
      status.textContent = [line, (data?.partial || data?.truncated) && 'Partial file preview'].filter(Boolean).join(' · ');
    }
    renderReaderContent();
    return true;
  } catch (error) {
    if (revision === sessionRevision && request === readerRequest) {
      status.textContent = `Could not read file. ${error.message}`;
    }
    return false;
  }
}

function citedLineRange(text, first, last, truncated) {
  if (!Number.isSafeInteger(first) || !Number.isSafeInteger(last) || first < 1 || last < first) return null;
  let line = 1;
  let start = 0;
  while (line < first) {
    const newline = text.indexOf('\n', start);
    if (newline < 0) return null;
    start = newline + 1;
    line += 1;
  }
  let end = start;
  while (line <= last) {
    const newline = text.indexOf('\n', end);
    if (newline < 0) return line === last && end < text.length && !truncated ? [start, text.length] : null;
    end = newline + 1;
    line += 1;
  }
  return [start, end];
}

function renderReaderContent() {
  const body = document.getElementById('source-reader-body');
  const text = readerState.fullText;
  if (!body || typeof text !== 'string') return;
  body.replaceChildren();
  body.scrollTop = 0;
  if (readerState.mode === 'raw' || /\.(bib|csv|tsv|json|py|log|yml|yaml|sty|cls)$/i.test(readerState.currentPath)) {
    const pre = el('pre', 'source-raw-pre');
    body.append(pre);
    const range = readerState.citedRange;
    if (range) {
      const [start, end] = range;
      const mark = el('mark', '', text.slice(start, end));
      pre.append(text.slice(0, start), mark, text.slice(end));
      body.scrollTop = mark.getBoundingClientRect().top - body.getBoundingClientRect().top - body.clientHeight / 4;
    } else {
      pre.textContent = text;
    }
    return;
  }
  const target = el('div', 'rich-prose');
  body.append(target);
  if (/\.(tex|ltx)$/i.test(readerState.currentPath)) renderLatexPreview(target, text, { path: readerState.currentPath });
  else renderRichBlock(target, text);
}
