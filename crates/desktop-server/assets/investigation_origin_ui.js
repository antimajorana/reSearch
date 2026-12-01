import { renderMathTextInto } from './math.js';

export function renderInvestigationOrigin(el, origin, {
  getSessionId,
  callbacks,
  selectView,
  showStatus,
  paperMap,
}) {
  const currentId = getSessionId();
  const signature = origin?.parent_session
    ? JSON.stringify([currentId, origin.parent_session, origin.map_seq, origin.node_id, origin.evidence_through_seq])
    : '';
  if (el.dataset.parent === signature) return;
  el.dataset.parent = signature;
  el.replaceChildren();
  el.hidden = !origin?.parent_session;
  if (el.hidden) return;
  const openPassage = anchor => async () => {
    await callbacks.open(origin.parent_session);
    if (getSessionId() === origin.parent_session) await callbacks.openSource(getSessionId(), anchor);
  };
  const details = document.createElement('details');
  const title = document.createElement('summary');
  title.textContent = 'From a paper investigation';
  details.append(title);
  const claim = document.createElement('p');
  renderMathTextInto(claim, origin.claim || '');
  details.append(claim);
  if (origin.question) {
    const question = document.createElement('p');
    renderMathTextInto(question, origin.question);
    const use = document.createElement('button');
    use.type = 'button'; use.className = 'pill-btn sm'; use.textContent = 'Use research question';
    use.addEventListener('click', () => callbacks.useQuestion(origin.question));
    details.append(question, use);
  }
  if (origin.assumptions?.length) {
    const heading = document.createElement('strong');
    heading.textContent = 'Carried assumptions';
    const list = document.createElement('ul');
    for (const assumption of origin.assumptions) {
      const li = document.createElement('li');
      renderMathTextInto(li, assumption);
      list.append(li);
    }
    details.append(heading, list);
  }
  if (origin.paper_conventions?.length) {
    const limit = 8;
    const conventions = document.createElement('details');
    const heading = document.createElement('summary');
    heading.textContent = 'Paper conventions (' + origin.paper_conventions.length + ')';
    conventions.append(heading);
    const list = document.createElement('ul');
    for (const item of origin.paper_conventions.slice(0, limit)) {
      const li = document.createElement('li');
      const term = String(item?.label || '');
      const bareTex = item?.category === 'notation' && /^\\[A-Za-z]+/.test(term) && !term.includes('$') &&
        !term.startsWith('\\(') && !term.startsWith('\\[');
      const label = document.createElement('strong');
      renderMathTextInto(label, bareTex ? '$' + term + '$' : term);
      const meaning = document.createElement('span');
      renderMathTextInto(meaning, item?.meaning || '');
      li.append(label, document.createTextNode(' — '), meaning);
      if (item?.scope) {
        const scope = document.createElement('small');
        renderMathTextInto(scope, 'Scope · ' + item.scope);
        li.append(document.createTextNode(' '), scope);
      }
      for (const anchor of item?.anchors || []) {
        if (!anchor?.source_id || !(anchor.label || anchor.path)) continue;
        const location = anchor.start_line == null ? ''
          : anchor.end_line == null || anchor.start_line === anchor.end_line
            ? ' · line ' + anchor.start_line
            : ' · lines ' + anchor.start_line + '–' + anchor.end_line;
        const link = document.createElement('button');
        link.type = 'button'; link.className = 'pill-btn sm';
        link.textContent = (anchor.label || anchor.path) + location;
        link.addEventListener('click', openPassage(anchor));
        li.append(document.createTextNode(' '), link);
      }
      list.append(li);
    }
    conventions.append(list);
    if (origin.paper_conventions.length > limit) {
      const more = document.createElement('p');
      more.className = 'investigation-meta';
      more.textContent = 'Showing ' + limit + ' of ' + origin.paper_conventions.length + ' conventions.';
      const full = document.createElement('button');
      full.type = 'button'; full.className = 'pill-btn sm';
      full.textContent = 'Open full catalog in Investigation';
      full.addEventListener('click', async () => {
        await callbacks.open(origin.parent_session);
        if (getSessionId() !== origin.parent_session) return;
        selectView('map');
        const catalog = document.getElementById('investigation-conventions');
        if (catalog.hidden) {
          showStatus('The current paper reading has no conventions catalog.');
          return;
        }
        catalog.open = true;
        catalog.querySelector('summary')?.focus();
      });
      conventions.append(more, full);
    }
    details.append(conventions);
  }
  if (origin.sources?.length) {
    const evidence = document.createElement('details');
    const heading = document.createElement('summary');
    heading.textContent = 'Source passages (' + origin.sources.length + ')';
    evidence.append(heading);
    for (const anchor of origin.sources) {
      const passage = document.createElement('blockquote');
      renderMathTextInto(passage, anchor.excerpt || '');
      const link = document.createElement('button');
      link.type = 'button'; link.className = 'pill-btn sm';
      link.textContent = (anchor.label || anchor.path) + ' · lines ' + anchor.start_line + '–' + anchor.end_line;
      link.addEventListener('click', openPassage(anchor));
      evidence.append(passage, link);
    }
    details.append(evidence);
  }
  const open = document.createElement('button');
  open.type = 'button';
  open.className = 'pill-btn sm';
  open.textContent = origin.node_id ? 'Open original claim' : 'Open original investigation';
  open.addEventListener('click', async () => {
    await callbacks.open(origin.parent_session);
    if (getSessionId() !== origin.parent_session || !origin.node_id) return;
    selectView('map');
    if (!paperMap.openNode(origin.map_seq, origin.node_id)) {
      showStatus('The linked claim belongs to an earlier map revision. The original claim and sources are preserved in the linked Research session.');
    }
  });
  details.append(open);
  el.append(details);
}
