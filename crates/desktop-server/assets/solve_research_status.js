import { getResearchStatus, readSourceFile, saveResearchStatus, searchLiterature } from './api.js';

export function createResearchStatus(opts, { node }) {
  const element = node('details', 'solve-literature');
  const message = node('p', 'solve-muted');
  message.setAttribute('role', 'status');
  const searchForm = node('form', 'solve-follow-up');
  const assessmentForm = node('form', 'solve-follow-up');
  const records = node('div', '');
  const found = node('div', '');
  const preview = node('pre', '');
  preview.hidden = true;
  element.append(node('summary', '', 'Research status'), message, searchForm, found, assessmentForm, preview, records);

  function field(form, label, tag, type, limit) {
    const input = node(tag, 'text-input');
    if (type) input.type = type;
    if (limit) input.maxLength = limit;
    const container = node('label', '', label + ' ');
    container.append(input);
    form.append(container);
    return input;
  }

  function option(value, label) {
    const item = node('option', '', label);
    item.value = value;
    return item;
  }

  function button(form, label, type = 'submit') {
    const item = node('button', 'pill-btn sm', label);
    item.type = type;
    form.append(item);
    return item;
  }

  const provider = field(searchForm, 'Database', 'select');
  for (const [id, label] of [['arxiv', 'arXiv'], ['crossref', 'Crossref'], ['inspire', 'INSPIRE-HEP'], ['semantic_scholar', 'Semantic Scholar']]) {
    provider.append(option(id, label));
  }
  const query = field(searchForm, 'Search literature', 'input', 'search', 512);
  query.required = true;
  const search = button(searchForm, 'Search');

  const claim = field(assessmentForm, 'Claim or question', 'textarea', null, 1000);
  const scope = field(assessmentForm, 'Search scope, assumptions and gaps', 'textarea', null, 1600);
  claim.required = scope.required = true;
  scope.placeholder = 'Record alternate formulations, stronger results, recent papers, corrections, and differences in assumptions.';
  const status = field(assessmentForm, 'Your assessment', 'select');
  const source = field(assessmentForm, 'Cited passage', 'select');
  const first = field(assessmentForm, 'First line', 'input', 'number');
  const last = field(assessmentForm, 'Last line', 'input', 'number');
  first.min = last.min = '1';
  const inspect = button(assessmentForm, 'Read passage', 'button');
  const save = button(assessmentForm, 'Save assessment');
  let active, state, generation = 0, pending = false, running = false;
  const selected = new Set();

  function sync() {
    search.disabled = pending;
    save.disabled = pending || running || !state;
    inspect.disabled = pending || !state;
  }

  function render() {
    found.replaceChildren();
    for (const item of state.searches || []) {
      const row = node('details', '');
      const summary = node('summary', '', item.provider + ' · ' + item.query + ' · ' + (item.count || 0) + ' matches');
      row.append(summary);
      const label = node('label', '', 'Attach search receipt ');
      const check = node('input', '');
      check.type = 'checkbox';
      check.checked = selected.has(item.seq);
      check.addEventListener('change', () => {
        if (check.checked && selected.size === 8) {
          check.checked = false;
          message.textContent = 'Select up to eight search receipts.';
        } else if (check.checked) selected.add(item.seq);
        else selected.delete(item.seq);
      });
      label.append(check);
      row.append(label, node('p', 'solve-muted', new Date(item.fetched_at_ms).toISOString()));
      for (const hit of item.hits || []) {
        const warning = hit.withdrawn || hit.retracted ? ' · withdrawn or retracted' : '';
        row.append(node('p', '', [hit.title, hit.doi || hit.arxiv_id || hit.id].filter(Boolean).join(' · ') + warning));
      }
      found.append(row);
    }
    const previousStatus = status.value;
    status.replaceChildren(...state.statuses.map(item => option(item, item)));
    if (state.statuses.includes(previousStatus)) status.value = previousStatus;
    const previousSource = source.value;
    source.replaceChildren(option('', 'No source attached'), ...state.sources.map(item =>
      option(String(item.seq), item.title || item.path)));
    if (state.sources.some(item => String(item.seq) === previousSource)) source.value = previousSource;
    records.replaceChildren();
    const included = state.included_count ?? 0;
    if (state.records.length > included) {
      records.append(node('p', '', 'The next guided turn includes ' + included + ' of these ' +
        state.records.length + ' assessments. Shorten long passages or record essential assumptions in your notebook.'));
    }
    for (const [index, { assessment, checked_at_ms }] of state.records.entries()) {
      const row = node('details', '');
      const label = index < included ? '' : 'Outside model context · ';
      row.append(node('summary', '', label + assessment.status + ' · ' + assessment.claim),
        node('p', '', assessment.scope), node('p', 'solve-muted', assessment.qualifier),
        node('p', 'solve-muted', 'Recorded ' + new Date(checked_at_ms).toISOString()));
      for (const item of assessment.searches) row.append(node('p', '', item.provider + ' · ' + item.query));
      if (assessment.passage) {
        const passage = assessment.passage;
        row.append(node('p', '', passage.source.path + ' · L' + passage.start + '–' + passage.end),
          node('pre', '', passage.excerpt));
      }
      records.append(row);
    }
  }

  async function load() {
    const start = generation;
    const data = await getResearchStatus(opts.sessionId);
    if (start !== generation) return;
    if (active && (active.setup_seq !== data.setup_seq || active.branch_id !== data.branch_id)) {
      throw new Error('The active branch changed. Refresh Solve before editing the assessment.');
    }
    state = data;
    render();
  }

  async function run(task) {
    if (pending) return;
    const start = generation;
    pending = true;
    message.textContent = '';
    sync();
    try { await task(); }
    catch (error) {
      if (start === generation) message.textContent = error.message || String(error);
    } finally {
      pending = false;
      sync();
      if (start !== generation && element.open) void run(load);
    }
  }

  function anchor() {
    return source.value ? { source_seq: Number(source.value), start: Number(first.value), end: Number(last.value) } : null;
  }

  element.addEventListener('toggle', () => {
    if (element.open) void run(load);
  });
  searchForm.addEventListener('submit', event => {
    event.preventDefault();
    const start = generation;
    void run(async () => {
      let result;
      try {
        result = await searchLiterature(opts.sessionId, { source: provider.value, query: query.value.trim() });
      } catch (error) {
        throw new Error('Literature search unavailable. Novelty remains unverified. ' + error.message);
      }
      if (start !== generation) return;
      await load();
      if (start === generation) message.textContent = result.count
        ? 'Inspect the returned titles and attach the relevant search receipts.'
        : 'No matches returned for this search. Novelty remains unverified.';
    });
  });
  for (const input of [source, first, last]) input.addEventListener('input', () => { preview.hidden = true; });
  inspect.addEventListener('click', () => void run(async () => {
    const cite = anchor();
    const item = state.sources.find(s => s.seq === cite?.source_seq);
    if (!item || cite.start < 1 || cite.end < cite.start || cite.end - cite.start >= 40) {
      throw new Error('Choose a saved source and up to 40 lines.');
    }
    const start = generation;
    const result = await readSourceFile(opts.sessionId, item.path, { start_line: cite.start, end_line: cite.end });
    if (start !== generation) return;
    if (result.file_sha256 !== item.file_sha256) throw new Error('The pinned version could not be verified.');
    const lines = result.content.replace(/\n$/, '').split('\n');
    preview.textContent = lines.map((text, i) => (result.first_line + i) + '  ' + text).join('\n');
    preview.hidden = false;
  }));
  assessmentForm.addEventListener('submit', event => {
    event.preventDefault();
    const start = generation;
    void run(async () => {
      if (!state) return;
      await saveResearchStatus(opts.sessionId, {
        setup_seq: state.setup_seq, branch_id: state.branch_id, assessment_seq: state.records[0]?.seq ?? 0,
        claim: claim.value.trim(),
        scope: scope.value.trim(), status: status.value, searches: [...selected], passage: anchor(),
      });
      if (start !== generation) return;
      await load();
      if (start === generation) message.textContent = 'Assessment saved for this branch.';
    });
  });
  function update(view) {
    const info = view?.guidance || {};
    const next = { setup_seq: info.setup_seq, branch_id: info.notebook?.active ?? 0 };
    running = !!view?.run_state?.running || ['running', 'waiting'].includes(view?.run_state?.state);
    if (!active || active.setup_seq !== next.setup_seq || active.branch_id !== next.branch_id) {
      active = next;
      generation++;
      state = null;
      selected.clear();
      found.replaceChildren();
      records.replaceChildren();
      assessmentForm.reset?.();
      source.replaceChildren();
      preview.hidden = true;
      if (element.open) void run(load);
    }
    sync();
  }
  sync();
  return { element, update };
}
