// Each action is a draft until the researcher explicitly submits it.
import { getSolveHistory } from './api.js';
import { createNotebook } from './solve_notebook.js';

import { createResearchStatus } from './solve_research_status.js';

const modelKey = (name = '') => name.toLowerCase().replace(/-(low|medium|high|xhigh|max)$/, '');
function available(models, role) {
  if (!models?.length || !role?.provider) return true;
  return models.some(m => m.provider === role.provider && (m.model === role.model || m.baseId === role.model
    || Object.values(m.effortModels || {}).includes(role.model)));
}
export function prepareGuidedModels(state) {
  state.guidedIssue = '';
  if (!state.workTogether) return '';
  const usable = state.connectedModels.filter(m => m.provider !== 'claude-cli' && m.route !== 'claude-cli');
  const preferred = usable.find(m => m.default) || usable[0];
  if (!state.solverTouched && (!state.solver?.model || state.solver.provider === 'claude-cli') && preferred) {
    state.solver = { provider: preferred.provider, model: preferred.model };
  }
  if (!state.verifierTouched && (state.verifier?.provider === 'claude-cli' || !available(usable, state.verifier))) {
    state.verifier = { provider: '', model: '' };
  }
  if ([state.solver, state.verifier].some(m => m?.provider === 'claude-cli')) {
    state.guidedIssue = 'Claude Code supports automatic Solve only. Clear Work together or select Antigravity, ChatGPT or an API model. Clear any Claude Code reviewer.';
  } else if (state.connectedModels.length && !usable.length) {
    state.guidedIssue = 'Claude Code supports automatic Solve only. Clear Work together or connect an Antigravity, ChatGPT or API solver.';
  } else if (state.modelConnected && (!state.solver?.model || !available(state.connectedModels, state.solver))) {
    state.guidedIssue = 'Select a connected Antigravity, ChatGPT or API solver to compare approaches.';
  }
  return state.guidedIssue;
}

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
  const size = node('select', 'compact-select');
  size.setAttribute('aria-label', 'Step size');
  for (const [value, name] of [['normal', 'One deduction'], ['small', 'Smaller step'], ['large', 'Larger step']]) {
    const option = node('option', '', name);
    option.value = value;
    size.append(option);
  }
  size.value = 'normal';
  size.addEventListener('change', save);
  form.append(label, routes, actions, size, input, row);
  function continueFrom(item) {
    if (busy || saving || running) return;
    const prefix = 'Continue from accepted note #' + item.id + '. Check its assumptions first.';
    if (!input.value.startsWith(prefix)) input.value = prefix + (input.value ? '\n' + input.value : '');
    action = 'step';
    save();
    input.scrollIntoView?.({ block: 'nearest' });
    input.focus?.();
  }
  const notebook = createNotebook(opts, { node, rich, continueFrom }, value => { saving = value; sync(); });
  const researchStatus = createResearchStatus(opts, { node });
  element.append(top, direction, notebook.element, transcript, failure, form, researchStatus.element);

  const drafts = opts.guidanceDrafts || new Map();
  const id = opts.sessionId;
  let branch = 0, guard = {}, saving = false, reviewer = '', regularHint = '';
  function article(reply, title) {
    return notebook.decorate(response(reply, title), reply);
  }
  let oversize = false;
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
    size.hidden = action !== 'step';
    size.disabled = locked;
    const reviewing = action === 'review';
    hint.textContent = reviewing && oversize ? 'This step exceeds 16,000 characters. Ask for a shorter revision before review.' : reviewing && !blocked ? reviewer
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
    send.disabled = locked || (reviewing && (!reviewer || oversize)) || ((needChoice || action === 'revise') && !input.value.trim());
    send.textContent = busy || running ? 'Working…' : needChoice ? 'Take first step' : ACTIONS[action][1];
  }
  function save() {
    const byBranch = drafts.get(id) || new Map();
    byBranch.set(branch, { problem, action, text: input.value, inserted, size: size.value });
    drafts.set(id, byBranch);
    sync();
  }
  input.addEventListener('input', save);

  function renderTranscript(replies, info) {
    const sig = JSON.stringify([replies, info.direction, info.approaches_seq, info.steps_before_window, info.setup_seq, info.notebook?.version]);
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
    const older = info.notebook?.archived || 0;
    if (turns.length || older) {
      const history = node('details', 'solve-response-history');
      history.append(node('summary', 'solve-step-caret-summary', 'Earlier exchanges (' + (turns.length + older) + ')'));
      const fill = () => {
        if (history.open && history.children.length === 1) {
          if (older) {
            let before;
            const archive = node('div', 'solve-book-stack');
            const load = node('button', 'pill-btn sm', 'Load older exchanges (' + older + ')');
            load.type = 'button';
            const notice = node('span', 'solve-muted', 'Older turns are saved locally. Only excerpts and active notes go to the model.');
            history.append(notice, load, archive);
            load.addEventListener('click', async () => {
              if (load.disabled || signature !== sig) return;
              load.disabled = true;
              try {
                const page = await getSolveHistory(id, { ...guard, before, reply_to: info.last_seq });
                if (signature !== sig) return;
                before = page.replies[0]?.seq;
                const entries = page.replies.map(r => article(r, ['step', 'revise'].includes(r.guided_action)
                  ? (r.guided_action === 'revise' ? 'Revised step' : 'Proposed step') : heading(r)));
                archive.prepend(...entries);
                load.hidden = !page.remaining;
                load.textContent = 'Load older exchanges (' + page.remaining + ')';
              } catch (e) { notice.textContent = e.message; }
              finally { load.disabled = false; }
            });
          }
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
    if (oversize) transcript.append(node('p', 'solve-muted',
      'The full step is saved here. Only its beginning and end fit in the next request. Paste a section to discuss it, or request a shorter revision.'));
    const comparison = replies.find(r => r.seq === info.approaches_seq) || info.old_comparison;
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
    const connected = Boolean(view.model_connected || view.connected_models?.length) && available(view.connected_models, view.setup.roles?.solver);
    const remaining = run.model_calls_max == null ? null : Number(run.model_calls_max) - Number(run.model_calls_used || 0);
    const exhausted = remaining != null && remaining <= 0;
    branch = info.notebook?.active ?? 0;
    guard = info.notebook ? { book_version: info.notebook.version, branch_id: branch, setup_seq: info.setup_seq } : {};
    researchStatus.update(view);
    notebook.update(view, { ...guard, reply_to: info.last_seq || 0 });
    const roles = view.setup.roles || {};
    oversize = Boolean(info.notebook?.oversize);
    const author = info.notebook?.author || replies.find(r => r.seq === info.notebook?.step_seq)?.model;
    const second = roles.verifier?.model?.trim();
    const sameFamily = roles.verifier?.provider === 'antigravity' && [roles.solver?.model, author].some(name => name && modelKey(name) === modelKey(second));
    reviewer = second && roles.verifier?.provider && !sameFamily && available(view.connected_models, roles.verifier) && ![author, roles.solver?.model]
      .some(m => m?.toLowerCase() === second.toLowerCase()) ? roles.verifier.provider + ' / ' + second : '';
    const key = JSON.stringify([branch, view.setup.statement, view.setup.task_kind, view.setup.target, view.setup.math_sha256, view.setup.sources]);
    if (key !== problem) {
      problem = key;
      const draft = drafts.get(id)?.get(branch);
      const restore = draft?.problem === key;
      action = restore ? draft.action : first ? 'approaches' : 'step';
      input.value = restore ? draft.text : '';
      size.value = restore ? draft.size || 'normal' : 'normal';
      inserted = restore ? draft.inserted : '';
    }
    if (lastSeq !== (info.last_seq || 0) && !input.value) action = first ? 'approaches' : 'step';
    lastSeq = info.last_seq || 0;
    blocked = running || exhausted || !connected || typeof opts.onContinue !== 'function';
    connect.hidden = connected;
    status.textContent = running ? 'Working on this turn…' : first ? 'Compare methods'
      : choosing ? 'Choose a direction' : 'Your turn · Step ' + info.step_count;
    regularHint = exhausted ? 'Raise the model call limit in Edit setup to continue.'
      : !connected ? 'Connect the selected solver or change it in Edit setup.'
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
      const result = await opts.onContinue({ ...guard, ...(action === 'step' && size.value !== 'normal' ? { step_size: size.value } : {}), note: input.value.trim(), guided_action: action, reply_to: lastSeq });
      if (result?.ok === false) throw new Error(result.error || 'Could not start this turn.');
      if (running || !result?.view?.guidance?.failure) {
        input.value = inserted = '';
        action = first ? 'approaches' : 'step';
        const byBranch = drafts.get(id);
        byBranch?.delete(branch);
        if (!byBranch?.size) drafts.delete(id);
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
