// Center stream turn builders: empty hero, worked example modal, user/assistant/warning rows,
// and thinking + tool trace accordions. Builds DOM nodes without assigning untrusted HTML.
import { renderMathInContainer } from '/assets/math.js';
import { renderRichBlock, renderRichInline } from '/assets/rich_render.js';
import { linkStepCitations } from '/assets/step_cites.js';
import { linkLineCitations } from '/assets/paper_cites.js';
import { buildHonestyNoticeCard, buildStructuredTraceCard, buildVerificationVerdictCard } from '/assets/trace_cards.js';

export const STARTER_PROMPTS = [
  {
    title: 'Check a derivation',
    description: 'Follow a scalar field from its action to its equation of motion.',
    prompt: 'Starting from the free real scalar field action in flat spacetime, derive the Klein–Gordon equation. State the metric signature, track the boundary term, and record the assumptions and steps in the proof graph.',
  },
  {
    title: 'Investigate a conjecture',
    description: 'Test a matrix identity and locate the assumption it needs.',
    prompt: 'For square complex matrices A and B, investigate whether $e^{A+B}=e^A e^B$. Give a worked counterexample if the claim fails, then prove a sufficient condition and record it in the proof graph.',
  },
  {
    title: 'Find a paper',
    description: 'Trace the area law for entanglement to its sources.',
    prompt: 'Find original papers on the entanglement area law for gapped one-dimensional spin chains. Compare their hypotheses and distinguish the rigorous theorem from numerical evidence. Cite each result.',
  },
  {
    title: 'Test numerical convergence',
    description: 'Compare a truncated series with its exact limit.',
    requiresSympy: true,
    prompt: 'Use the Compute Worker to study the partial sums of the inverse-square series. Record a convergence check across increasing cutoffs, compare with $\\pi^2/6$, and state how the truncation error scales.',
  },
];

function makeEl(tag, className = '', text = '') {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text) el.textContent = text;
  return el;
}

export function initWorkedExample() {
  const dialog = document.getElementById('worked-example');
  if (!dialog) return;
  const check = dialog.querySelector('#example-check');
  const result = dialog.querySelector('#example-result');
  const feedback = dialog.querySelector('#example-feedback');
  const choices = [...dialog.querySelectorAll('[data-prediction]')];
  function reset() {
    check.hidden = false;
    result.hidden = true;
    result.querySelector('details').open = false;
    feedback.textContent = '';
    choices.forEach((choice) => choice.setAttribute('aria-pressed', 'false'));
  }
  choices.forEach((choice) => choice.addEventListener('click', () => {
    choices.forEach((other) => other.setAttribute('aria-pressed', String(choice === other)));
    feedback.textContent = 'Run the calculation to test your prediction.';
    result.hidden = true;
    check.hidden = false;
  }));
  check.addEventListener('click', () => {
    const force = (a, b) => [2 * a - b, -a + 2 * b];
    const [u, v] = force(2, -1);
    const [p, q] = force(2, 1);
    dialog.querySelector('#example-values').textContent = `The proposed signs give (${u}/3, ${v}/3). Neither component matches the applied force (1, 0).`;
    dialog.querySelector('#example-calculation').textContent = `(2, −1) → (${u}, ${v})\n(2, 1) → (${p}, ${q})\nAll entries are in thirds.`;
    const prediction = choices.find((choice) => choice.getAttribute('aria-pressed') === 'true')?.dataset.prediction;
    feedback.textContent = prediction === 'no' ? 'Your prediction was correct.' :
      prediction === 'yes' ? 'The computed forces disagree with that prediction.' : '';
    check.hidden = true;
    result.hidden = false;
    result.querySelector('h3').focus();
  });
  dialog.querySelector('#example-again').addEventListener('click', () => { reset(); choices[0].focus(); });
  dialog.addEventListener('close', reset);
  reset();
}

export function buildEmptyHero({ getSetupInfo, onOpenConnect, onOpenInvestigation, onOpenProjects, onPromptPick } = {}) {
  const info = getSetupInfo?.() || {};
  const hasProvider = Number(info.connectedCount) > 0;
  const connectionsKnown = info.connectionsKnown !== false;
  const hasSympyWorker = info.sympyWorker === 'configured';

  const hero = makeEl('div', 'empty-hero');
  hero.appendChild(makeEl('h2', '', 'Start a research question'));
  hero.appendChild(makeEl('p', '', 'Write your question below or choose a task.'));

  const tasks = makeEl('div', 'hero-tasks');
  const addShortcut = (className, label, onClick) => {
    const btn = makeEl('button', className);
    btn.type = 'button';
    btn.appendChild(document.createTextNode(label));
    const arrow = makeEl('span', '', '→');
    arrow.setAttribute('aria-hidden', 'true');
    btn.appendChild(arrow);
    btn.addEventListener('click', onClick);
    tasks.appendChild(btn);
  };
  addShortcut('project-shortcut investigation-shortcut', 'Investigate a paper', () => onOpenInvestigation?.());
  addShortcut('project-shortcut', 'Explore an idea', () => document.getElementById('new-explore-btn')?.click());
  addShortcut('project-shortcut', 'Solve a problem', () => document.getElementById('new-solve-btn')?.click());
  addShortcut('project-shortcut', 'Open a research project', () => onOpenProjects?.());
  hero.appendChild(tasks);

  if (connectionsKnown && !hasProvider) {
    const callout = makeEl('div', 'provider-callout');
    const copy = makeEl('div');
    copy.appendChild(makeEl('strong', '', 'Connect a model to run your first question'));
    copy.appendChild(makeEl('span', '', 'Use a subscription, an API key, or a local Ollama model.'));
    const connectBtn = makeEl('button', 'pill-btn primary hero-connect-btn', 'Connect model');
    connectBtn.type = 'button';
    connectBtn.addEventListener('click', () => onOpenConnect?.('providers'));
    callout.appendChild(copy);
    callout.appendChild(connectBtn);
    hero.appendChild(callout);
  }

  const exampleBtn = makeEl('button', 'pill-btn example-launch', 'Try a worked example offline');
  exampleBtn.type = 'button';
  exampleBtn.addEventListener('click', () => {
    const menu = document?.getElementById?.('topbar-session-menu');
    if (menu) { menu.open = false; document?.getElementById?.('topbar-session-menu-btn')?.setAttribute?.('aria-expanded', 'false'); }
    const dialog = document.getElementById('worked-example');
    dialog.showModal();
    renderMathInContainer(dialog);
  });
  const examples = makeEl('div', 'hero-examples');
  examples.appendChild(makeEl('h3', '', 'Example questions'));
  examples.appendChild(exampleBtn);
  hero.appendChild(examples);

  const grid = makeEl('div', 'starter-grid');
  grid.setAttribute('aria-label', 'Example research questions');
  for (const item of STARTER_PROMPTS) {
    if (item.requiresSympy && !hasSympyWorker) continue;
    const btn = makeEl('button', 'starter-chip');
    btn.type = 'button';
    btn.appendChild(makeEl('strong', '', item.title));
    const desc = makeEl('span');
    renderRichInline(desc, item.description);
    btn.appendChild(desc);
    btn.addEventListener('click', () => {
      if (typeof onPromptPick === 'function') onPromptPick(item.prompt);
    });
    grid.appendChild(btn);
  }
  hero.appendChild(grid);

  return hero;
}

export function buildUserMessageRow(text, { optimistic = false } = {}) {
  const row = makeEl('div', 'msg-row user');
  if (optimistic) row.dataset.optimistic = 'true';
  const bubble = makeEl('div', 'msg-bubble-user rich-prose');
  renderRichBlock(bubble, text);
  row.appendChild(bubble);
  return row;
}

export function buildWarningRow(text, action = null) {
  const row = makeEl('div', 'msg-row warning');
  row.setAttribute('role', 'status');
  const line = makeEl('div', 'msg-warning');
  renderRichInline(line, text);
  row.appendChild(line);
  if (action) {
    const button = makeEl('button', 'pill-btn sm', action.label);
    button.type = 'button';
    button.addEventListener('click', action.onClick);
    row.appendChild(button);
  }
  return row;
}

export function summarizeTraceCounts(toolTraces) {
  const list = toolTraces || [];
  if (list.length === 0) return 'Reasoning & agent log';
  const sympy = list.filter((t) => (t.tool || t.tool_id) === 'sympy_eval').length;
  const dag = list.filter((t) => /^ledger_/.test(t.tool || t.tool_id || '')).length;
  const parts = [`${list.length} tool call${list.length === 1 ? '' : 's'}`];
  if (sympy > 0) parts.push(`${sympy} SymPy`);
  if (dag > 0) parts.push(`${dag} Proof step${dag === 1 ? '' : 's'}`);
  return `Activity & reasoning (${parts.join(' · ')})`;
}

export function buildThinkingAccordion(thinkingText, toolTraces, onInspectStep = null) {
  const det = makeEl('details', 'thinking-accordion');
  const summary = makeEl('summary');
  summary.appendChild(makeEl('span', '', summarizeTraceCounts(toolTraces)));
  summary.appendChild(makeEl('span', 'badge', 'Activity'));
  det.appendChild(summary);

  const body = makeEl('div', 'thinking-body');
  const notes = makeEl('div', 'thinking-notes');
  if (thinkingText) renderRichInline(notes, thinkingText, { preserveLineBreaks: true });
  body.appendChild(notes);

  const list = makeEl('div', 'trace-list');
  list.style.display = 'flex';
  list.style.flexDirection = 'column';
  list.style.gap = '8px';
  for (const tr of toolTraces || []) {
    list.appendChild(buildStructuredTraceCard(tr, { onInspectStep }));
  }
  body.appendChild(list);
  det.appendChild(body);
  return det;
}

export function buildAssistantBodyWrap() {
  const wrap = makeEl('div', 'msg-assistant');
  const avatar = makeEl('div', 'assistant-avatar', '∑');
  avatar.setAttribute('aria-hidden', 'true');
  const body = makeEl('div', 'msg-assistant-body rich-prose');
  wrap.appendChild(avatar);
  wrap.appendChild(body);
  return { wrap, body };
}

export function buildLiveAssistantRow() {
  const row = makeEl('div', 'msg-row assistant');
  row.dataset.live = 'true';
  row.appendChild(buildAssistantBodyWrap().wrap);
  return row;
}

export function attachAssistantFooterCards(row, msgMeta, { onInspectStep, onRecoveryAction } = {}) {
  const verdictCard = buildVerificationVerdictCard(msgMeta, onInspectStep, onRecoveryAction);
  if (verdictCard) row.appendChild(verdictCard);
  if (msgMeta && msgMeta.honesty && msgMeta.honesty.passed === false
      && Array.isArray(msgMeta.honesty.findings) && msgMeta.honesty.findings.length > 0) {
    const honestyCard = buildHonestyNoticeCard(msgMeta.honesty);
    if (honestyCard) row.appendChild(honestyCard);
  }
}

export function buildAssistantMessageRow(text, thinkingText, toolTraces, msgMeta, ctx = {}) {
  const row = makeEl('div', 'msg-row assistant');
  if (thinkingText || (toolTraces && toolTraces.length > 0)) {
    row.appendChild(buildThinkingAccordion(thinkingText, toolTraces, ctx.onInspectStep));
  }
  if (text && String(text).trim()) {
    const { wrap, body } = buildAssistantBodyWrap();
    renderRichBlock(body, text);
    linkStepCitations(body, ctx.onInspectStep);
    if (ctx.lineCiteCites?.length && ctx.onOpenLineCite) {
      linkLineCitations(body, ctx.lineCiteCites, ctx.onOpenLineCite);
    }
    row.appendChild(wrap);
    if (msgMeta?.seq && !msgMeta.narrator) ctx.attachClaimTrace?.(row, text, msgMeta, ctx.sessionId);
  }
  attachAssistantFooterCards(row, msgMeta, ctx);
  return row;
}
