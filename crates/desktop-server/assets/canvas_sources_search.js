// Sources canvas search, passage lookup, literature cards, and unified sources rendering.
import * as api from '/assets/api.js';
import { renderMathTextInto } from '/assets/math.js';
import {
  extractDoi, linksForIngestedSource, linksForPaper, resolveOriginInfo, resolveSourceTitle,
} from '/assets/source_links.js';

const passageOmissionLabels = {
  byte_limit: 'over scan budget',
  empty_text: 'without readable text',
  file_limit: 'over file count limit',
  file_size_limit: 'over file size limit',
  generated_view: 'generated views',
  hash_mismatch: 'with changed content',
  invalid_text: 'invalid text',
  path_size_limit: 'paths over size limit',
  source_not_ingested: 'unavailable sources',
  time_limit: 'outside search time',
  unavailable_file: 'unavailable files',
  unsupported_file: 'unsupported file types',
  unverified_file: 'without a recorded file hash',
  unverified_receipt: 'without a verified file list',
};

export function el(tag, className = '', text = '') {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text) node.textContent = text;
  return node;
}

export function sourceFiles(source) {
  const files = Array.isArray(source?.files) ? source.files : [];
  return Array.from(new Set([source?.assembled_path, source?.primary_path, ...files].filter(Boolean)));
}

export function createPillButton(label, onClick, extraClass = '') {
  const button = el('button', extraClass ? `pill-btn sm ${extraClass}` : 'pill-btn sm', label);
  button.type = 'button';
  button.addEventListener('click', onClick);
  return button;
}

export function buildSourceLinkChips(links) {
  if (!Array.isArray(links) || links.length === 0) return [];
  return links.map((lk) => {
    const anchor = el('a', 'pill-btn sm source-link-btn', `${lk.label} ↗`);
    anchor.href = lk.url;
    anchor.target = '_blank';
    anchor.rel = 'noopener noreferrer';
    return anchor;
  });
}

function createTitleNode(titleText, url) {
  if (url) {
    const link = el('a', 'paper-title-link');
    link.href = url;
    link.target = '_blank';
    link.rel = 'noopener noreferrer';
    renderMathTextInto(link, titleText);
    link.append(' ↗');
    return link;
  }
  const span = el('span');
  renderMathTextInto(span, titleText);
  return span;
}

export function mergeUnifiedSources(usedRecords = [], savedSources = []) {
  const entries = [];
  const seenSourceIds = new Set();

  for (const record of Array.isArray(usedRecords) ? usedRecords : []) {
    const source = record?.source || null;
    if (source?.source_id) seenSourceIds.add(source.source_id);
    entries.push({
      kind: source ? 'used_and_saved' : 'used',
      paper: record.paper,
      source,
      readers: record.readers || new Map(),
      steps: record.steps || new Set(),
      cited: Boolean(record.cited),
      paperClaims: record.paperClaims || new Set(),
      inSummary: Boolean(record.inSummary),
      inConventions: Boolean(record.inConventions),
    });
  }

  for (const src of Array.isArray(savedSources) ? savedSources : []) {
    if (!src || (src.source_id && seenSourceIds.has(src.source_id))) continue;
    if (src.source_id) seenSourceIds.add(src.source_id);
    entries.push({
      kind: 'saved',
      paper: null,
      source: src,
      readers: new Map(),
      steps: new Set(),
      cited: false,
      paperClaims: new Set(),
      inSummary: false,
      inConventions: false,
    });
  }

  return entries;
}

export function renderUnifiedSources(container, entries, opts) {
  if (!container) return;
  container.replaceChildren();
  if (!entries.length) {
    container.append(el('div', 'source-empty',
      'Citations, proof-linked sources, and attached or saved files will appear here.'));
    return;
  }
  for (const entry of entries) container.append(buildUnifiedSourceCard(entry, opts));
}

function buildUnifiedSourceCard(entry, opts) {
  const { sessionId, onOpenSessionSource, onOpenSavedSource, onSelectStepRef, onWireProjectLibrary } = opts;
  const { paper, source, readers, steps, cited, paperClaims, inSummary, inConventions } = entry;
  const card = el('article', source ? 'paper-card source-card' : 'paper-card');
  if (card.dataset) card.dataset.sourceOrigin = entry.kind;

  if (paper?.withdrawn || paper?.retracted) {
    card.append(el('div', 'retraction-banner', 'Withdrawn or retracted publication'));
  }

  const titleText = paper?.title || resolveSourceTitle(source);
  const paperLinks = paper ? linksForPaper(paper) : [];
  const ingestedLinks = source ? linksForIngestedSource(source) : [];
  const seenUrls = new Set();
  const allLinks = [...paperLinks, ...ingestedLinks].filter((lk) => {
    if (!lk?.url || seenUrls.has(lk.url)) return false;
    seenUrls.add(lk.url);
    return true;
  });
  const originInfo = source ? resolveOriginInfo(source) : { text: '', url: null };
  const primaryUrl = paperLinks[0]?.url || originInfo.url || allLinks[0]?.url || null;

  const header = el('div', 'source-card-header');
  const strong = el('strong', 'source-card-title');
  strong.append(createTitleNode(titleText, primaryUrl));
  header.append(strong);
  if (source) {
    const formatLabel = source.format || source.status;
    header.append(el('span', 'badge source-origin-badge', formatLabel ? `Saved · ${formatLabel}` : 'Saved file'));
  }
  card.append(header);

  if (paper && !paperLinks.length && paper.url && paper.url !== paper.title) {
    card.append(el('div', 'mono source-card-meta', paper.url));
  }

  if (source && originInfo.text) {
    const originRow = el('div', 'source-origin-row');
    originRow.append(el('span', '', 'Origin:'));
    if (originInfo.url) {
      const link = el('a', 'source-origin-link', `${originInfo.text} ↗`);
      link.href = originInfo.url;
      link.target = '_blank';
      link.rel = 'noopener noreferrer';
      originRow.append(link);
    } else {
      originRow.append(el('code', '', originInfo.text));
    }
    card.append(originRow);
  }

  const rawFiles = Array.isArray(source?.files) ? source.files : [];
  if (rawFiles.length) card.append(el('div', 'source-card-meta', `Files: ${rawFiles.join(', ')}`));

  const actions = el('div', 'used-source-actions source-card-actions');
  if (cited) actions.append(el('span', 'badge', 'Cited in answer'));
  if (inSummary) actions.append(el('span', 'badge', 'Used in paper summary'));
  if (inConventions) actions.append(el('span', 'badge', 'Used in paper conventions'));
  if (paperClaims?.size) {
    actions.append(el('span', 'badge', `Paper map · ${paperClaims.size} ${paperClaims.size === 1 ? 'claim' : 'claims'}`));
  }

  const extraLinks = originInfo.url ? allLinks.filter((lk) => lk.url !== originInfo.url) : allLinks;
  actions.append(...buildSourceLinkChips(extraLinks));

  for (const reader of readers.values()) {
    let label = reader.start_line ? 'Read cited lines' : 'Read source';
    if (readers.size > 1) {
      const file = reader.path?.split('/').pop() || reader.source_id;
      label = reader.start_line
        ? `${file} · L${reader.start_line}–${reader.end_line ?? reader.start_line}`
        : file;
    }
    actions.append(createPillButton(label, () => onOpenSessionSource(sessionId, reader.source_id, reader.path, reader)));
  }

  const readableFiles = source ? sourceFiles(source) : [];
  if (!readers.size && source?.source_id && readableFiles.length) {
    actions.append(createPillButton(
      entry.kind === 'saved' ? 'Read Source' : 'Read source',
      () => onOpenSavedSource(sessionId, source, readableFiles, ingestedLinks),
      entry.kind === 'saved' ? 'primary read-source-btn' : 'read-source-btn'
    ));
  }

  for (const step of steps) {
    if (step) actions.append(createPillButton(`Proof ${step}`, () => onSelectStepRef(step)));
  }

  if (source?.source_id) {
    const saveBtn = el('button', 'pill-btn sm save-project-source', 'Add to Project Library');
    saveBtn.type = 'button';
    saveBtn.hidden = true;
    actions.append(saveBtn);
    onWireProjectLibrary(saveBtn, sessionId, source.source_id, {
      title: titleText,
      url: originInfo.url || allLinks[0]?.url,
      doi: extractDoi(source.origin || paper?.doi) || undefined,
      bibtex: source.bibtex || paper?.bibtex || undefined,
    });
  }

  card.append(actions);
  return card;
}

export function createPassageSearchController(opts) {
  const { getSessionId, getSessionRevision, onOpenSource, onNotify } = opts;
  const formEl = document.getElementById('paper-passage-form');
  const queryEl = document.getElementById('paper-passage-query');
  const statusEl = document.getElementById('paper-passage-status');
  const resultsEl = document.getElementById('paper-passage-results');
  let passageRequest = 0;

  formEl?.addEventListener('submit', async (event) => {
    event.preventDefault();
    await searchPassages();
  });

  async function searchPassages() {
    if (!statusEl || !resultsEl) return;
    const sessionId = getSessionId();
    const query = queryEl?.value.trim();
    if (!sessionId) {
      statusEl.textContent = 'Select a session to search its ingested papers.';
      return;
    }
    if (!query) return;
    const revision = getSessionRevision();
    const request = ++passageRequest;
    resultsEl.replaceChildren();
    statusEl.textContent = 'Searching ingested files…';
    try {
      const result = await api.searchPaperPassages(sessionId, query);
      if (revision !== getSessionRevision() || request !== passageRequest) return;
      const passages = Array.isArray(result.passages) ? result.passages : [];
      const coverage = result.coverage || {};
      const files = Number(coverage.files_searched) || 0;
      const found = Number(coverage.matching_passages) || 0;
      const searched = `${files} searched ${files === 1 ? 'file' : 'files'}`;
      const outcome = passages.length
        ? `Showing ${passages.length} of ${found} matching passages across ${searched}.`
        : files ? `No matching passages in ${searched}.` : 'No eligible files were searched.';
      const omitted = Object.entries(coverage.omissions || {}).map(([reason, count]) =>
        `${count} ${passageOmissionLabels[reason] || 'other omitted items'}`
      );
      statusEl.textContent = omitted.length ? `${outcome} Omitted ${omitted.join(', ')}.` : outcome;
      resultsEl.replaceChildren(...passages.map((passage) => renderPassage(passage, sessionId)));
    } catch (err) {
      if (revision !== getSessionRevision() || request !== passageRequest) return;
      statusEl.textContent = `Passage search failed. ${err.message}`;
    }
  }

  function renderPassage(passage, sessionId) {
    const result = el('article', 'paper-passage-result');
    const title = el('strong');
    const fallbackName = String(passage.path || '').split(/[\\/]/).filter(Boolean).pop();
    const cleanTitle = String(passage.title || '').trim();
    renderMathTextInto(title, cleanTitle || fallbackName || passage.source_id);
    const lines = passage.start_line === passage.end_line
      ? `L${passage.start_line}`
      : `L${passage.start_line}–L${passage.end_line}`;
    const locator = `${passage.path}:${lines}`;
    const location = el('div', 'paper-passage-meta', locator);
    const excerpt = el('pre', 'source-raw-pre');
    renderMathTextInto(excerpt, passage.excerpt);

    const digestRow = (label, value) => {
      const full = typeof value === 'string' ? value.trim() : '';
      const isSha = /^[0-9a-f]{64}$/i.test(full);
      const row = el('div', '', `${label} ${isSha ? `${full.slice(0, 14)}…` : (value ?? '')}`);
      if (isSha) {
        row.title = full;
        row.setAttribute?.('title', full);
      }
      return row;
    };
    const provenance = el('details', 'paper-passage-meta');
    provenance.append(
      el('summary', '', 'Provenance'),
      digestRow('File SHA-256', passage.file_sha256),
      digestRow('Original SHA-256', passage.source_sha256),
      el('div', '', `Source ${passage.source_id} · ingestion event #${passage.source_seq} · bytes ${passage.start_byte}–${passage.end_byte} (end exclusive)`),
    );

    const actions = el('div', 'paper-passage-controls');
    const open = createPillButton('Open cited lines', () => onOpenSource(sessionId, passage.source_id, passage.path, passage));
    const copy = createPillButton('Copy citation', async () => {
      try {
        await navigator.clipboard.writeText(
          `${title.textContent}\n${locator} · bytes ${passage.start_byte}–${passage.end_byte} (end exclusive)\n`
          + `File SHA-256 ${passage.file_sha256}\n\n${passage.excerpt}`
        );
        onNotify('Copied the passage and its citation.');
      } catch {
        onNotify('Clipboard unavailable.');
      }
    });
    actions.append(open, copy);
    result.append(title, location, excerpt, provenance, actions);
    return result;
  }

  return {
    reset() {
      statusEl?.replaceChildren();
      resultsEl?.replaceChildren();
      if (queryEl) queryEl.value = '';
    },
  };
}

export function createLiteratureController(opts) {
  const { getSessionId, getSessionRevision, onAfterSearch, onOpenSource, onWireProjectLibrary, onNotify } = opts;
  const formEl = document.getElementById('literature-search-form');
  const sourceEl = document.getElementById('lit-source-select');
  const queryEl = document.getElementById('lit-query-input');
  const fieldEl = document.getElementById('lit-field-select');
  const includeEl = document.getElementById('lit-include-source');
  const filterEl = document.getElementById('lit-section-filter');
  const resultsEl = document.getElementById('literature-results');
  const historyEl = document.getElementById('session-literature');
  const historyListEl = document.getElementById('session-literature-list');
  let literatureRequest = 0;

  function syncFields() {
    const isArxiv = !sourceEl || sourceEl.value === 'arxiv';
    for (const field of [fieldEl, includeEl, filterEl]) {
      if (field) field.disabled = !isArxiv;
    }
  }

  formEl?.addEventListener('submit', async (ev) => {
    ev.preventDefault();
    await handleSearch();
  });
  sourceEl?.addEventListener('change', syncFields);
  syncFields();

  async function handleSearch() {
    const sessionId = getSessionId();
    const revision = getSessionRevision();
    if (!sessionId) {
      onNotify('Select or create a session first.');
      return;
    }
    const query = queryEl ? queryEl.value.trim() : '';
    if (!query) return;
    const request = ++literatureRequest;
    const source = sourceEl?.value || 'arxiv';
    const isArxiv = source === 'arxiv';
    const payload = {
      source,
      query,
      field: isArxiv ? (fieldEl?.value || 'all') : undefined,
      include_source: isArxiv && Boolean(includeEl?.checked),
      section_filter: isArxiv ? (filterEl?.value.trim() || undefined) : undefined,
    };
    try {
      if (resultsEl) resultsEl.textContent = 'Searching literature…';
      const resp = await api.searchLiterature(sessionId, payload);
      if (revision !== getSessionRevision() || request !== literatureRequest) return;
      const items = Array.isArray(resp) ? resp : resp.results || resp.papers || resp.hits || [];
      renderHits(items, sessionId, payload, resultsEl);
    } catch (err) {
      if (revision === getSessionRevision() && request === literatureRequest && resultsEl) {
        resultsEl.textContent = `Literature search failed. ${err.message}`;
      }
    } finally {
      if (revision === getSessionRevision()) await onAfterSearch(sessionId);
    }
  }

  function renderHits(items, sessionId, payload, container = resultsEl) {
    if (!container) return;
    container.replaceChildren();
    if (!items || items.length === 0) {
      container.append(el('div', 'paper-card source-empty', 'No matching papers returned.'));
      return;
    }
    for (const item of items) {
      const card = el('article', 'paper-card');
      const withdrawn = Boolean(item.withdrawn || item.retracted);
      const authors = Array.isArray(item.authors) ? item.authors.join(', ') : '';
      const meta = [item.id || item.arxiv_id, item.doi ? `DOI ${item.doi}` : '', item.year].filter(Boolean).join(' · ');
      const bibtex = item.bibtex || '';
      const saved = item.savedSource || item.source;
      const sections = Array.isArray(saved?.sections) ? saved.sections : [];
      const ingestedId = !withdrawn && saved?.source_id;
      const readable = ingestedId && saved.source_available !== false && sourceFiles(saved).length > 0;
      const activeSrc = typeof item.source === 'string' ? item.source : payload.source;
      const links = linksForPaper({ ...item, source: activeSrc });

      if (withdrawn) {
        card.append(el('div', 'retraction-banner',
          'Warning: Withdrawn or Retracted Publication — blocked from unflagged citation'));
      }
      const titleRow = el('div', 'source-card-title');
      titleRow.append(createTitleNode(item.title || 'Untitled', links[0]?.url));
      card.append(titleRow);
      if (authors) card.append(el('div', 'source-card-authors', authors));
      if (meta) card.append(el('div', 'source-card-meta', meta));
      if (item.abstract_text) {
        const abs = el('div', 'source-card-abstract');
        renderMathTextInto(abs, item.abstract_text);
        card.append(abs);
      }
      if (sections.length) {
        const secRow = el('div', 'source-card-meta');
        secRow.append(el('strong', '', 'TeX sections: '));
        for (const s of sections) secRow.append(el('code', '', s), ' ');
        card.append(secRow);
      }
      if (payload.include_source && !withdrawn && !readable) {
        card.append(el('p', 'paper-passage-meta', 'No readable TeX source was ingested for this result.'));
      }

      const actions = el('div', 'source-card-actions');
      actions.append(...buildSourceLinkChips(links));
      if (readable) {
        actions.append(createPillButton('Read source', () => onOpenSource(sessionId, ingestedId), 'read-paper-btn'));
      }
      if (bibtex) {
        actions.append(createPillButton('Copy BibTeX', async () => {
          try {
            await navigator.clipboard.writeText(bibtex);
            onNotify('BibTeX copied to clipboard.');
          } catch {
            onNotify('Could not copy BibTeX.');
          }
        }, 'copy-bib-btn'));
      }
      if (!withdrawn && Boolean(ingestedId || links[0]?.url || extractDoi(item.doi) || bibtex)) {
        const saveBtn = el('button', 'pill-btn sm save-project-source', 'Add to Project Library');
        saveBtn.type = 'button';
        saveBtn.hidden = true;
        actions.append(saveBtn);
        onWireProjectLibrary(saveBtn, sessionId, ingestedId || null, {
          title: String(item.title || '').trim() || 'Untitled paper',
          url: links[0]?.url,
          doi: extractDoi(item.doi) || undefined,
          bibtex: bibtex || undefined,
        });
      }
      card.append(actions);
      container.appendChild(card);
    }
  }

  return {
    renderSearchHistory(papers, sessionId) {
      if (!historyEl) return;
      const hasPapers = Array.isArray(papers) && papers.length > 0;
      historyEl.hidden = !hasPapers;
      if (!hasPapers) historyEl.open = false;
      const summary = historyEl.querySelector?.('summary');
      if (summary) summary.textContent = `Search History (${hasPapers ? papers.length : 0})`;
      if (hasPapers) renderHits(papers, sessionId, {}, historyListEl);
      else historyListEl?.replaceChildren();
    },
    getContainers() { return [resultsEl, historyListEl]; },
    reset() {
      resultsEl?.replaceChildren();
      historyListEl?.replaceChildren();
      if (historyEl) {
        historyEl.hidden = true;
        historyEl.open = false;
      }
    },
  };
}
