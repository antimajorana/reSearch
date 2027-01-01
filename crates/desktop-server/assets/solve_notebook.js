import { cases, assessmentPanel } from './solve_benchmarks.js';

const kinds = {
  assumption: 'Assumption', result: 'Accepted result', failed: 'Failed approach',
  open: 'Open question', resolved: 'Resolved question',
};

export function createNotebook(opts, { node, rich }, setBusy) {
  const element = node('div', 'solve-book');
  element.hidden = true;
  const tabs = node('div', 'solve-book-row');
  const body = node('div', 'solve-book-stack');
  const notice = node('div', 'solve-muted');
  notice.setAttribute('role', 'status');
  element.append(tabs, body, notice);
  let book, guard, task, page = '', lastKey, locked = false;
  let editor, selected;
  const buttons = new Set();
  const noteDrafts = new Map(), equations = new Map();
  let currentProblem;

  function button(label, fn, primary = false) {
    const b = node('button', 'pill-btn sm' + (primary ? ' primary' : ''), label);
    b.type = 'button';
    b.addEventListener('click', () => { if (!locked) fn(); });
    b.disabled = locked;
    buttons.add(b);
    return b;
  }
  function lock(value) {
    locked = value;
    for (const b of buttons) {
      if (!b.parentNode || b.isConnected === false && element.isConnected) buttons.delete(b);
      else b.disabled = locked;
    }
  }
  function open(next, entry, focus = false) {
    page = next;
    editor = entry;
    notice.textContent = '';
    draw();
    if (focus) {
      element.scrollIntoView?.({ block: 'nearest' });
      body.querySelector('textarea, input')?.focus?.();
    }
  }
  async function save(change) {
    if (locked) return;
    const branch = book.active;
    setBusy(true);
    notice.textContent = '';
    try {
      const result = await opts.onNotebook({ ...guard, ...change });
      if (result?.ok === false) throw new Error(result.error || 'Could not save your change.');
      if (change.op === 'save' && !change.id) noteDrafts.delete(branch);
      if (change.op === 'algebra') equations.delete(branch);
      const next = { fork: 'branches', switch: 'branches', evaluate: 'evaluation', algebra: 'algebra' };
      open(next[change.op] || 'notes');
      notice.textContent = change.op === 'fork' || change.op === 'switch'
        ? 'Now working on ' + book.branches[0].name + '.' : 'Saved on ' + book.branches[0].name + '.';
    } catch (e) {
      notice.textContent = e.message || 'Could not save your change. Please retry.';
    } finally { setBusy(false); }
  }
  function field(tag, label, max, placeholder) {
    const f = node(tag, tag === 'textarea' ? 'solve-follow-input' : 'text-input');
    f.setAttribute('aria-label', label);
    f.maxLength = max;
    f.placeholder = placeholder;
    return f;
  }
  function row(...children) {
    const r = node('div', 'solve-book-row');
    r.append(...children);
    return r;
  }
  function notes() {
    const draft = noteDrafts.get(book.active);
    const entry = editor?.id ? editor : { ...draft, ...editor };
    const kind = node('select', 'text-input');
    kind.setAttribute('aria-label', 'Note category');
    for (const [value, label] of Object.entries(kinds)) {
      const option = node('option', '', label);
      option.value = value;
      kind.append(option);
    }
    kind.value = entry.kind || 'open';
    const input = field('textarea', 'Notebook entry', 1200, 'Write a claim, assumption, dead end or question…');
    input.value = entry.text || '';
    const at = entry.replacement ?? entry.at ?? book.step_seq ?? guard.reply_to;
    const keep = () => {
      if (!entry.id) noteDrafts.set(book.active, { at, kind: kind.value, text: input.value });
    };
    input.addEventListener('input', keep);
    kind.addEventListener('change', keep);
    const actions = row(kind, node('span', 'solve-muted', at ? 'Linked to #' + at : 'For this problem'));
    const controls = row(button(entry.id ? 'Save changes' : 'Save note', () =>
      save({ op: 'save', id: entry.id || 0, at, kind: kind.value, text: input.value }), true));
    if (editor || draft) controls.append(button('Cancel', () => {
      if (!entry.id) noteDrafts.delete(book.active);
      open('notes');
    }));
    body.append(node('span', 'solve-muted', 'You decide what to accept. Active notes and exact checks go to the model on the next turn.'),
      actions, input, controls);
    if (!book.items.length) return;
    for (const item of [...book.items].reverse()) {
      const card = node('div', 'solve-book-card');
      const type = kinds[item.kind] || 'Exact algebra';
      card.append(node('strong', '', type + (item.at ? ' · #' + item.at : '')));
      if (item.stale) card.append(node('span', 'solve-muted', 'Step revised. Edit and confirm this result before it is used again.'));
      card.append(item.kind === 'calculation' ? node('code', '', item.text) : rich('', item.text));
      if (item.outcome) card.append(node('span', '', item.outcome));
      const tools = row();
      if (item.kind !== 'calculation') {
        tools.append(button(item.stale ? 'Review result' : 'Edit', () => open('notes', item, true)));
        if (['open', 'resolved'].includes(item.kind)) {
          const closing = item.kind === 'open';
          tools.append(button(closing ? 'Resolve' : 'Reopen', () =>
            save({ op: 'save', id: item.id, text: item.text, kind: closing ? 'resolved' : 'open' })));
        }
      }
      tools.append(button('Remove', () => tools.replaceChildren(
        button('Confirm removal', () => save({ op: 'remove', id: item.id })), button('Keep', draw))));
      card.append(tools);
      body.append(card);
    }
  }
  function branches() {
    if (editor) {
      const name = field('input', 'Branch name', 64, 'Name the alternative');
      body.append(node('strong', '', 'Branch from exchange #' + editor.at),
        node('span', 'solve-muted', editor.at === guard.reply_to
          ? 'Copy the current discussion and notes. All branches share the session call limit.'
          : 'Restore the discussion and notes as they were at this exchange. Your current branch stays available.'),
        row(name, button('Create branch', () => save({ op: 'fork', at: editor.at, name: name.value }), true),
          button('Cancel', () => open('branches'))));
    } else {
      body.append(node('span', 'solve-muted', 'Use “Branch here” on a reply to try a different path. Each branch has its own notes and shares the session call limit.'));
    }
    const [active, ...others] = book.branches;
    if (!others.length) return;
    const select = node('select', 'text-input');
    select.setAttribute('aria-label', 'Compare branch');
    for (const b of others) {
      const o = node('option', '', b.name);
      o.value = String(b.id);
      select.append(o);
    }
    if (!others.some(b => b.id === selected)) selected = others[0].id;
    select.value = String(selected);
    const comparison = node('div', 'solve-book-comparison');
    function preview(b) {
      const card = node('div', 'solve-book-card');
      const parent = book.branches.find(p => p.id === b.parent);
      card.append(node('strong', '', b.name + (b === active ? ' · Current' : '')));
      if (parent) card.append(node('span', 'solve-muted', 'From ' + parent.name + ' at #' + b.fork_at));
      if (b.preview) card.append(rich('', b.preview));
      card.append(node('strong', '', b.results.length + ' accepted · ' + b.questions + ' open'));
      for (const result of b.results) card.append(rich('', result));
      return card;
    }
    const compare = () => {
      selected = Number(select.value);
      comparison.replaceChildren(preview(active), preview(others.find(b => b.id === selected) || others[0]));
    };
    select.addEventListener('change', compare);
    compare();
    body.append(row(select, button('Switch branch', () => save({ op: 'switch', id: selected }))), comparison);
  }
  function algebra() {
    const input = field('input', 'Polynomial equality', 512, '(x+y)^2 = x^2 + 2*x*y + y^2 or sin(x)^2 + cos(x)^2 = 1');
    input.value = equations.get(book.active) || '';
    input.addEventListener('input', () => equations.set(book.active, input.value));
    body.append(node('strong', '', 'Check a symbolic or polynomial identity'),
      node('span', 'solve-muted', 'Enter an equality (e.g. (x+y)^2 = x^2 + 2*x*y + y^2 or sin(x)^2 + cos(x)^2 = 1). Verified symbolically via SymPy when configured, falling back to the exact polynomial checker (single letters, integer or fractional coefficients, explicit *, powers 1–16). This checks only the equality you enter.'),
      input, row(button('Check and save', () => save({
        op: 'algebra', at: editor?.at ?? book.step_seq ?? guard.reply_to, text: input.value,
      }), true), node('span', 'solve-muted', 'Saved checks are included on future turns.')));
    for (const item of [...book.items].reverse().filter(i => i.kind === 'calculation')) {
      const card = node('div', 'solve-book-card');
      card.append(node('code', '', item.text), node('strong', '', item.outcome));
      body.append(card);
    }
  }
  function draw() {
    tabs.replaceChildren();
    body.replaceChildren();
    const [active] = book.branches;
    const stale = book.items.filter(item => item.stale).length;
    const labels = {
      notes: 'Notebook (' + book.items.length + ')' + (stale ? ' · ' + stale + ' to review' : ''), branches: 'Branches · ' + active.name,
      algebra: 'Check algebra', evaluation: task ? 'Evaluate · ' + task.name : 'Evaluate',
    };
    for (const [key, label] of Object.entries(labels)) {
      const tab = button(label, () => open(page === key ? '' : key));
      tab.setAttribute('aria-expanded', String(key === page));
      tabs.append(tab);
    }
    if (page === 'notes') notes();
    else if (page === 'branches') branches();
    else if (page === 'algebra') algebra();
    else if (page === 'evaluation') body.append(assessmentPanel({ node, rich, button }, task, book, guard.reply_to, save));
  }

  function update(view, meta) {
    const next = view.guidance?.notebook;
    element.hidden = !next || !opts.onNotebook;
    if (element.hidden) return;
    const problem = JSON.stringify([view.setup.statement, view.setup.task_kind, view.setup.target, view.setup.math_sha256, view.setup.sources]);
    if (problem !== currentProblem) {
      currentProblem = problem;
      noteDrafts.clear();
      equations.clear();
    }
    const key = JSON.stringify([problem, meta.setup_seq, next.active, next.version, meta.reply_to]);
    if (key === lastKey) return;
    lastKey = key;
    if (book?.active !== next.active || guard?.setup_seq !== meta.setup_seq) {
      editor = undefined;
      page = '';
      notice.textContent = '';
    }
    task = cases.find(t => t.statement === view.setup.statement?.trim());
    guard = meta;
    book = next;
    draw();
  }
  function decorate(article, reply) {
    if (book && !reply.refusal && reply.guided_action) {
      article.append(row(node('span', 'solve-muted', '#' + reply.seq + (reply.model ? ' · ' + reply.model : '')),
        button('Add note', () => open('notes', { at: reply.seq }, true)),
        button('Branch here', () => open('branches', { at: reply.seq }, true))));
    }
    return article;
  }
  return { element, lock, update, decorate };
}
