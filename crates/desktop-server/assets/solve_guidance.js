// Each action is a draft until the researcher explicitly submits it.
import { createNotebook } from './solve_notebook.js';
import { clearDraft, loadDraft, saveDraft } from './solve_state_roles.js';

const ACTIONS = {
  challenge: ['Challenge me', 'Ask a critical question', 'Describe your argument or leave blank to challenge the current proposal…'],
  review: ['Second opinion', 'Request second opinion', 'Which part of the latest step should the second model scrutinize?'],
  step: ['Take a step', 'Take next step', 'Add a constraint, change direction, or leave this blank to continue…'],
  explain: ['Explain', 'Explain this point', 'What needs unpacking? Leave blank to explain the last step.'],
  revise: ['Revise step', 'Revise this step', 'Point out the gap, challenge an assumption, or suggest a correction…'],
  check: ['Check my work', 'Check this step', 'Paste your reasoning or equation. Leave blank to challenge the last step.'],
  approaches: ['Other approaches', 'Compare approaches', 'Suggest a method to include, or leave this blank…'],
  recap: ['Recap', 'Summarize so far', 'Which assumptions, results or open questions should we focus on?'],
};

// Keep the full response regardless of formatting. Only clear numbered method
// titles become shortcuts. A researcher can always supply their own route.
export function approachTitles(text) {
  const methods = [];
  for (const line of String(text || '').split('\n')) {
    const match = line.replace(/[*_]{2}/g, '').match(/^\s*(?:#{1,4}\s*)?(?:Approach\s+)?([123])[.):–-]\s+(.+?)\s*$/i);
    if (!match || Number(match[1]) !== methods.length + 1) continue;
    const title = match[2].split(/:\s| — /)[0].trim();
    methods.push(title.length > 65 ? 'Approach ' + match[1] : title);
  }
  return methods.length > 1 ? methods : [];
}

function heading(reply, step) {
  switch (reply.guided_action) {
    case 'approaches': return 'Possible approaches';
    case 'step': return 'Step ' + step;
    case 'revise': return 'Step ' + step + ' · Revised';
    case 'explain': return 'Explanation';
    case 'check': return 'Review of this step';
    case 'challenge': return 'A question for you';
    case 'review': return 'Second opinion on #' + reply.reviews;
    case 'recap': return 'Progress so far';
    default: return 'Solver response';
  }
}

export function createGuidance(opts, { node, response, rich }) {
  const element = node('div', 'solve-guidance');
  element.setAttribute('data-testid', 'solve-guidance');
  const top = node('div', 'solve-guidance-top');
  const status = node('span', 'solve-guidance-status');
  status.setAttribute('role', 'status');
  top.append(node('strong', '', 'Work together'), status);
  const direction = node('div', 'solve-direction');
  const transcript = node('div', 'solve-responses');
  const failure = node('div', 'solve-guidance-error');
  failure.setAttribute('role', 'alert');
  const form = node('form', 'solve-follow-up');
  const label = node('label', 'solve-section-title', 'Your direction');
  label.setAttribute('for', 'solve-steer');
  const routes = node('div', 'solve-guidance-choices');
  const actions = node('div', 'solve-follow-prompts');
  actions.setAttribute('role', 'group');
  actions.setAttribute('aria-label', 'What to do this turn');
  const input = node('textarea', 'solve-follow-input');
  input.id = 'solve-steer';
  input.rows = 2;
  input.setAttribute('data-testid', 'solve-steer');
  const row = node('div', 'solve-follow-actions');
  const hint = node('span', 'solve-muted');
  const connect = node('button', 'pill-btn sm', 'Connect model');
  connect.type = 'button';
  connect.addEventListener('click', () => input.ownerDocument?.getElementById?.('settings-btn')?.click());
  const send = node('button', 'pill-btn primary', 'Compare approaches');
  send.type = 'submit';
  send.setAttribute('data-testid', 'solve-steer-send');
  row.append(hint, connect, send);
  form.append(label, routes, actions, input, row);
  const notebook = createNotebook(opts, { node, rich }, value => { saving = value; sync(); });
  element.append(top, direction, notebook.element, transcript, failure, form);

  const drafts = opts.guidanceDrafts || new Map();
  const id = opts.sessionId;
  const draftKey = id ? `guidance.${id}` : null;
  if (draftKey && !drafts.has(id)) {
    const saved = loadDraft(draftKey);
    if (Array.isArray(saved) && saved.length) {
      drafts.set(id, new Map(saved.filter((e) => Array.isArray(e) && e.length === 2 && e[1] && typeof e[1] === 'object')));
    }
  }
  let branch = 0, guard = {}, saving = false, reviewer = '', regularHint = '';
  function article(reply, title) {
    return notebook.decorate(response(reply, title), reply);
  }
  let action, inserted = '', busy = false, blocked = false, running = false;
  let first = true, choosing = false, lastSeq = 0, signature, problem, lastFailure;
  const buttons = new Map();
  function setAction(next) {
    if (busy || saving || blocked) return;
    action = next;
    save();
    input.focus?.();
  }
  for (const [key, [title]] of Object.entries(ACTIONS)) {
    const button = node('button', 'pill-btn sm', title);
    button.type = 'button';
    button.setAttribute('data-guided-action', key);
    button.addEventListener('click', () => setAction(key));
    buttons.set(key, button);
    actions.append(button);
  }
  function sync() {
    const locked = busy || saving || blocked;
    notebook.lock(busy || saving || running);
    const reviewing = action === 'review';
    hint.textContent = reviewing && !blocked ? reviewer
      ? 'Send this step, its context, given steps and active notes to ' + reviewer + ' for one opinion.'
      : 'Choose a different second model in Edit setup first.' : regularHint;
    const needChoice = choosing && action === 'step';
    for (const [key, button] of buttons) {
      button.hidden = ['revise', 'review'].includes(key) && (first || choosing);
      button.setAttribute('aria-pressed', String(key === action));
      button.disabled = locked;
    }
    for (const button of routes.children) {
      button.disabled = locked || Boolean(input.value && inserted !== input.value);
      button.setAttribute('aria-pressed', String(input.value === button.dataset.direction && action === 'step'));
    }
    actions.hidden = first;
    routes.hidden = !choosing || !routes.children.length;
    label.textContent = first ? 'Before we start' : needChoice ? 'Pick a method or suggest your own'
      : action === 'revise' ? 'What should change in this step?' : 'Your direction';
    input.placeholder = needChoice ? 'Choose a suggestion above or describe how you want to start…' : ACTIONS[action][2];
    input.readOnly = busy || running || saving;
    send.disabled = locked || (reviewing && !reviewer) || ((needChoice || action === 'revise') && !input.value.trim());
    send.textContent = busy || running ? 'Working…' : needChoice ? 'Take first step' : ACTIONS[action][1];
  }
  function save() {
    const byBranch = drafts.get(id) || new Map();
    const isEmpty = !input.value && !inserted && action === (first ? 'approaches' : 'step');
    if (isEmpty) {
      byBranch.delete(branch);
      if (!byBranch.size) { drafts.delete(id); if (draftKey) clearDraft(draftKey); }
      else if (draftKey) saveDraft(draftKey, [...byBranch.entries()]);
    } else {
      byBranch.set(branch, { problem, action, text: input.value, inserted });
      drafts.set(id, byBranch);
      if (draftKey) saveDraft(draftKey, [...byBranch.entries()]);
    }
    sync();
  }
  input.addEventListener('input', save);

  function renderTranscript(replies, info) {
    const sig = JSON.stringify([replies, info.direction, info.approaches_seq, info.steps_before_window]);
    if (signature === sig) return;
    signature = sig;
    direction.hidden = !info.direction;
    direction.replaceChildren();
    if (info.direction) direction.append(node('strong', '', 'Starting direction'), rich('', info.direction));
    const expanded = transcript.querySelector('details')?.open;
    transcript.replaceChildren();
    routes.replaceChildren();
    let step = info.steps_before_window || 0;
    const turns = replies.map(reply => {
      if (!reply.refusal && reply.guided_action === 'approaches') step = 0;
      if (!reply.refusal && reply.guided_action === 'step') step++;
      return { reply, title: heading(reply, step) };
    });
    const latest = turns.pop();
    if (turns.length) {
      const history = node('details', 'solve-response-history');
      history.append(node('summary', 'solve-step-caret-summary', 'Earlier exchanges (' + turns.length + ')'));
      const fill = () => {
        if (history.open && history.children.length === 1) {
          for (const turn of turns) history.append(article(turn.reply, turn.title));
        }
      };
      history.addEventListener('toggle', fill);
      history.open = Boolean(expanded);
      fill();
      transcript.append(history);
    }
    if (latest) {
      const { reply, title } = latest;
      const alreadyShown = reply.guided_action === 'step' && reply.question === info.direction;
      transcript.append(article(alreadyShown ? { ...reply, question: '' } : reply, title));
    }
    const comparison = replies.find(r => r.seq === info.approaches_seq);
    if (!choosing || !comparison) return;
    approachTitles(comparison.text).forEach((title, i) => {
      const button = node('button', 'pill-btn sm', (i + 1) + '. ' + title);
      button.type = 'button';
      button.dataset.direction = 'Use approach ' + (i + 1) + ' (' + title + ').';
      button.addEventListener('click', () => {
        if (button.disabled || (input.value && input.value !== inserted)) return;
        input.value = inserted = button.dataset.direction;
        setAction('step');
      });
      routes.append(button);
    });
  }

  function update(view) {
    const run = view.run_state || {}, info = view.guidance || {};
    const replies = Array.isArray(view.solver_replies) ? view.solver_replies : [];
    first = info.approaches_seq == null;
    choosing = !first && !info.step_count;
    running = Boolean(run.running || ['running', 'waiting'].includes(run.state));
    const connected = Boolean(view.model_connected || view.connected_models?.length);
    const remaining = run.model_calls_max == null ? null : Number(run.model_calls_max) - Number(run.model_calls_used || 0);
    const exhausted = remaining != null && remaining <= 0;
    branch = info.notebook?.active ?? 0;
    guard = info.notebook ? { book_version: info.notebook.version, branch_id: branch, setup_seq: info.setup_seq } : {};
    notebook.update(view, { ...guard, reply_to: info.last_seq || 0 });
    const roles = view.setup.roles || {};
    const author = replies.find(r => r.seq === info.notebook?.step_seq)?.model;
    const second = roles.verifier?.model?.trim();
    reviewer = second && roles.verifier?.provider && ![author, roles.solver?.model]
      .some(m => m?.toLowerCase() === second.toLowerCase()) ? roles.verifier.provider + ' / ' + second : '';
    const key = JSON.stringify([branch, view.setup.statement, view.setup.task_kind, view.setup.target, view.setup.math_sha256, view.setup.sources]);
    if (key !== problem) {
      problem = key;
      const byBranch = drafts.get(id);
      const draft = byBranch?.get(branch);
      const restore = draft?.problem === key;
      if (draft && !restore) {
        byBranch.delete(branch);
        if (!byBranch.size) { drafts.delete(id); if (draftKey) clearDraft(draftKey); }
        else if (draftKey) saveDraft(draftKey, [...byBranch.entries()]);
      }
      action = restore && ACTIONS[draft.action] ? draft.action : first ? 'approaches' : 'step';
      input.value = restore ? String(draft.text || '') : '';
      inserted = restore ? String(draft.inserted || '') : '';
    }
    if (lastSeq !== (info.last_seq || 0) && !input.value) action = first ? 'approaches' : 'step';
    lastSeq = info.last_seq || 0;
    blocked = running || exhausted || !connected || typeof opts.onContinue !== 'function';
    connect.hidden = connected;
    status.textContent = running ? 'Working on this turn…' : first ? 'Compare methods'
      : choosing ? 'Choose a direction' : 'Your turn · Step ' + info.step_count;
    regularHint = exhausted ? 'Raise the model call limit in Edit setup to continue.'
      : !connected ? 'Connect a ChatGPT or API model to continue.'
      : 'One reply, then a pause.' + (remaining == null ? '' : ' ' + remaining + ' calls left.');
    // On retry the worker can be running before the session.resume event is
    // visible. The preceding failure is stale until this turn settles.
    const error = running ? '' : info.failure || '';
    failure.textContent = error;
    failure.hidden = !error;
    if (error && lastFailure !== error && !input.value) {
      input.value = info.pending_note || '';
      action = ACTIONS[info.pending_action] ? info.pending_action : first ? 'approaches' : 'step';
    }
    lastFailure = error;
    if (first) action = 'approaches';
    if (choosing && ['revise', 'review'].includes(action)) action = 'step';
    renderTranscript(replies, info);
    sync();
  }

  async function submit(event) {
    event.preventDefault();
    if (busy || blocked || send.disabled) return;
    busy = true;
    sync();
    try {
      const result = await opts.onContinue({ ...guard, note: input.value.trim(), guided_action: action, reply_to: lastSeq });
      if (result?.ok === false) throw new Error(result.error || 'Could not start this turn.');
      if (running || !result?.view?.guidance?.failure) {
        input.value = inserted = '';
        action = first ? 'approaches' : 'step';
        const byBranch = drafts.get(id);
        byBranch?.delete(branch);
        if (!byBranch?.size) { drafts.delete(id); if (draftKey) clearDraft(draftKey); }
        else if (draftKey) saveDraft(draftKey, [...byBranch.entries()]);
      }
    } catch (err) {
      failure.hidden = false;
      failure.textContent = err.message || 'Could not start this turn.';
    } finally { busy = false; sync(); }
  }
  form.addEventListener('submit', submit);
  input.addEventListener('keydown', event => {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) submit(event);
  });
  return { element, update };
}
