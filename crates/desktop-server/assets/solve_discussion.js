// The regular chat stream is hidden in Solve. Keep public replies available alongside
// the checked result sheet, without assigning verification badges to model prose.
import { renderRichBlock } from './rich_render.js';
import { createGuidance } from './solve_guidance.js';

export function createSolveDiscussion(doc, opts) {
  function node(tag, name, text = '') {
    const n = doc.createElement(tag);
    n.className = name;
    if (text) n.textContent = text;
    return n;
  }
  function rich(name, text) {
    const body = node('div', name + ' rich-prose');
    if (typeof opts.katex?.renderToString === 'function') renderRichBlock(body, text, { katex: opts.katex });
    else body.textContent = text;
    return body;
  }
  function response(reply, title) {
    const article = node('article', 'solve-response');
    if (reply.question) {
      const q = node('div', 'solve-response-question');
      q.append(node('strong', '', 'You'), rich('', reply.question));
      article.append(q);
    }
    const head = node('div', 'solve-result-head');
    head.append(node('h3', 'solve-section-title', reply.refusal ? 'Solver declined' : title || (reply.guided_action === 'review' ? 'Second opinion' : 'Solver response')));
    if (!reply.refusal) head.append(node('span', 'solve-flag-chip', reply.guided_action === 'review' ? 'Model opinion' : 'Not independently checked'));
    article.append(head, rich('solve-response-body', reply.text));
    return article;
  }

  const element = node('section', 'solve-discussion');
  element.setAttribute('data-testid', 'solve-discussion');
  const output = node('div', 'solve-responses');
  const form = node('form', 'solve-follow-up');
  const label = node('label', 'solve-section-title', 'Ask a follow-up');
  label.setAttribute('for', 'solve-follow-up');
  const prompts = node('div', 'solve-follow-prompts');
  prompts.setAttribute('role', 'group');
  prompts.setAttribute('aria-label', 'Fill in a follow-up question');
  const input = node('textarea', 'solve-follow-input');
  input.id = 'solve-follow-up';
  input.setAttribute('data-testid', 'solve-follow-up');
  input.rows = 2;
  input.placeholder = 'Ask about a step, suggest another method, or challenge an assumption…';
  input.value = opts.followUpDrafts?.get(opts.sessionId) || '';
  let inserted = null;
  for (const [title, question] of [
    ['Check the answer', 'Recheck the answer against the original problem. Test assumptions, edge cases and any missing solutions. If there is a mistake, show the first incorrect step and correct it.'],
    ['Show the steps', 'Show the intermediate steps that led to this answer. Explain the rule or assumption used at each step.'],
    ['Try another method', 'Solve the original problem using a different method. Compare the results and explain any disagreement.'],
  ]) {
    const button = node('button', 'pill-btn sm', title);
    button.type = 'button';
    button.title = 'Insert an editable question';
    button.addEventListener('click', () => {
      if (busy || (input.value && input.value !== inserted)) return;
      input.value = inserted = question;
      save();
      input.focus?.();
    });
    prompts.append(button);
  }
  const row = node('div', 'solve-follow-actions');
  const hint = node('span', 'solve-muted');
  hint.setAttribute('role', 'status');
  const send = node('button', 'pill-btn primary', 'Ask solver');
  send.type = 'submit';
  send.setAttribute('data-testid', 'solve-ask');
  const connect = node('button', 'pill-btn sm', 'Connect model');
  connect.type = 'button';
  connect.addEventListener('click', () => doc.getElementById?.('settings-btn')?.click());
  row.append(hint, connect, send);
  form.append(label, prompts, input, row);
  element.append(output, form);

  let busy = false, blocked = false, lastOutput = null;
  function syncButton() {
    input.readOnly = busy;
    input.rows = input.value.length > 90 ? 4 : 2;
    for (const button of prompts.children) {
      button.disabled = busy || Boolean(input.value && input.value !== inserted);
    }
    send.disabled = busy || blocked || !input.value.trim();
    send.textContent = busy ? 'Sending…' : 'Ask solver';
  }
  function save() {
    if (input.value) opts.followUpDrafts?.set(opts.sessionId, input.value);
    else opts.followUpDrafts?.delete(opts.sessionId);
    syncButton();
  }
  async function submit(event) {
    event.preventDefault();
    if (busy || blocked || !input.value.trim()) return;
    busy = true;
    syncButton();
    try {
      const result = await opts.onContinue({ note: input.value.trim(), follow_up: true });
      if (result?.ok === false) {
        hint.textContent = result.error || 'Could not send this question.';
        return;
      }
      input.value = '';
      save();
    } catch (e) {
      hint.textContent = e?.message || 'Could not send this question.';
    } finally {
      busy = false;
      syncButton();
    }
  }
  form.addEventListener('submit', submit);
  input.addEventListener('input', save);
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) submit(event);
  });

  let guided;
  function update(view) {
    if (view.setup?.work_together) {
      if (!guided) {
        guided = createGuidance(opts, { node, response, rich });
        element.replaceChildren(guided.element);
      }
      element.hidden = false;
      guided.update(view);
      return;
    }
    if (guided) { guided = null; element.replaceChildren(output, form); }
    const run = view.run_state || {};
    const replies = Array.isArray(view.solver_replies) ? view.solver_replies : [];
    const used = Number(run.model_calls_used || 0);
    const running = run.running || ['running', 'waiting'].includes(run.state);
    const noAnswer = !running && !view.done && !replies.length && used > 0 && run.state === 'paused';
    element.hidden = !view.setup || !(replies.length || view.done || noAnswer || input.value);
    if (element.hidden) return;
    // Keep focus, selection and expanded history across the running-state poll.
    const signature = JSON.stringify([replies, Boolean(view.done), noAnswer]);
    if (signature !== lastOutput) {
      lastOutput = signature;
      const latest = replies[replies.length - 1];
      const showLatest = latest && (!view.done || latest.question || latest.refusal);
      const older = showLatest ? replies.slice(0, -1) : replies;
      output.replaceChildren();
      if (older.length) {
        const history = node('details', 'solve-response-history');
        history.append(node('summary', 'solve-step-caret-summary',
          (showLatest ? 'Earlier responses' : 'Solver notes') + ' (' + older.length + ')'));
        history.addEventListener('toggle', () => {
          if (!history.open || history.childElementCount > 1) return;
          for (const r of older) history.append(response(r));
        });
        output.append(history);
      }
      if (showLatest) output.append(response(latest));
      if (noAnswer) output.append(node('p', 'solve-muted',
        'This run paused without a written answer. Ask for the next step or review the recorded work below.'));
    }

    const remaining = run.model_calls_max == null ? null : Number(run.model_calls_max) - used;
    const exhausted = remaining != null && remaining <= 0;
    const connected = Boolean(view.model_connected || view.connected_models?.length);
    form.hidden = typeof opts.onContinue !== 'function';
    connect.hidden = connected;
    blocked = running || exhausted || !connected || form.hidden;
    hint.textContent = running ? 'Wait for this turn to finish before sending.'
      : exhausted ? 'Raise the total model call limit in Edit setup to continue.'
      : !connected ? 'Connect a model to send your question.'
      : remaining != null ? remaining + ' model call' + (remaining === 1 ? '' : 's') + ' remaining'
      : 'Uses the current solver and call budget.';
    syncButton();
  }
  return { element, update };
}
