// In-app user guide rendered inside Settings -> Guide.

const b = (t) => ['strong', t];
const i = (t) => ['em', t];
const c = (t) => ['code', t];
const k = (t) => ['kbd', t, 'guide-kbd'];

const GUIDE_SECTIONS = [
  {
    title: 'Starting a research session',
    items: [
      [b('Providers & Effort:'), ' Open ', i('Settings -> Providers'), ' to add an API key, sign in with ChatGPT, or use Claude Code, Codex CLI, Antigravity CLI, or Ollama. Choose provider, model, and reasoning effort beside Send.'],
      [b('Paper Workspace:'), ' Choose ', i('Research options → Workspace'), ' to attach your manuscript folder. Use ', i('Attach'), ' to ingest individual papers.'],
      ['Open ', i('Projects'), ' to keep a question, notation, papers, findings, and auto-consolidated ', b('Cross-session memory'), ' across sessions (injected into project turns). Its ', i('Findings'), ' tab includes validation criteria, and ', i('Experiments'), ' compares approaches. Solve and Explore inherit pinned conventions unless overridden per session.'],
      [b('Review mode under Research options.'), ' ', c('Direct'), ' (single-pass), ', c('Verified'), ' (Orchestrator, calculation guard, and Independent Verifier), ', c('Deep'), ' (adds Research Strategist diagnosis & recovery), or ', c('Interactive'), ' (plan approval & ', c('Pause on Explore'), ' branch selection).'],
    ],
  },
  {
    title: 'Research agents, sandboxes, CAS & MCP',
    items: [
      [b('Specialist Workers:'), ' Orchestrator exposes ', c('lean_verify'), ' (with ', c('#print axioms'), ', immutable ', c('target_statement'), ' locking, and structured tactic goal states), ', c('external_cas_eval'), ', ', c('mcp_ext__*'), ', and ', c('explore_approaches'), ' (parallel approach swarm with early stopping, multi-round refinement, optional synthesis, & ', c('recommended_branch'), ') across Research, Solve, and CLI routes, alongside ', i('Compute'), ', ', i('Literature'), ', and ', i('Paper Reader'), ' workers. Primary and worker overrides live in ', i('Agents'), '.'],
      [b('Sandboxed Compute & External CAS:'), ' Local code execution runs inside OS sandboxes (Linux ', c('bubblewrap'), ', macOS ', c('sandbox-exec'), ', Windows ', c('AppContainer'), ') with an isolated Python/SymPy/NumPy worker. Installed external CAS engines (', c('SageMath'), ', ', c('PARI/GP'), ', ', c('Cadabra2'), ', ', c('FORM'), ', ', c('Julia'), ', ', c('Maxima'), ') are detected under ', i('Settings -> Advanced'), '.'],
      [b('Outbound MCP:'), ' Configure external stdio MCP or Streamable HTTP MCP tool servers (', c('https://'), ' or loopback ', c('http://'), ') in ', c('mcp_servers.json'), ' under ', i('Settings -> Advanced'), ', with explicit ', c('env_allowlist'), ' filtering, secret redaction, and comma-safe argument parsing.'],
      ['To create a specialist, describe its task in ', i('Agents'), ', choose ', i('Draft instructions'), ', then review and save.'],
      [b('Constructive Rejection Recovery:'), ' If verification cannot accept a draft, the Verifier verdict card summarizes what is solid and offers ', c('Try Another Approach'), ', ', c('Fix Flagged Issues'), ', or ', c('Discuss in Explain'), '.'],
    ],
  },
  {
    title: 'Steering and follow-up questions',
    items: [
      ['In ', i('Solve'), ', enter a problem, enable ', b('Work together'), ' (with server-gated tools and CLI parity across ', c('Claude Code'), ', ', c('Codex CLI'), ', and ', c('Antigravity'), '), and choose ', b('Compare approaches'), '. Select a method or write your own, add constraints, then choose ', b('Take first step'), '.'],
      ['Each turn waits for your next instruction. Use ', b('Explain'), ' to unpack a step, ', b('Revise step'), ' to challenge it, ', b('Check my work'), ' to test your reasoning, or ', b('Recap'), ' to review progress. Choose ', b('Other approaches'), ' to reconsider your method, or ', b('Challenge me'), ' for a critical question.'],
      ['Save assumptions, results, failed approaches, and questions in ', b('Notebook'), '. Use ', b('Branch here'), ' on an exchange to explore another direction, and compare paths in ', b('Branches'), '.'],
      [b('Check algebra'), ' tests polynomial identities locally. ', b('Second opinion'), ' sends the step and its context to a different model on request.'],
      ['Choose ', b('Try a benchmark problem'), ' during setup to practice on known or open problems. Use ', b('Evaluate'), ' to reveal the reference and save your assessment.'],
      [b('Live Steering:'), ' During an in-core turn, Submit becomes ', c('Steer'), ' so you can redirect the agent at its next step without aborting.'],
      [b('Plan & Explore Checkpoints:'), ' ', c('Interactive'), ' mode and ', c('Pause on Explore'), ' (under ', i('Research options'), ') pause for branch comparison or convention decisions.'],
      [b('Explain Tab:'), ' Ask clarifying questions or click ', c('Explain in Detail'), ' on any Proof-DAG node without altering the ledger, then promote notes via ', c('Pin to Conventions'), ' or ', c('Send to Orchestrator'), '.'],
    ],
  },
  {
    title: 'Proof graph and sources',
    items: [
      ['Select a step in ', i('Proof DAG'), ' to inspect assumptions, dependencies, recorded checks, and individual verdicts. The full-solution verdict applies to the answer as a whole.'],
      ['Choose ', i('Trace a claim'), ' under an answer to inspect recorded support or request an individual model review. Select an assumption in the proof graph to see which later results depend on it.'],
      ['Use ', i('Check record integrity'), ' to verify saved events and files, or choose ', i('Narrate Proof'), ' for a walkthrough of the reasoning.'],
      ['Open ', i('Sources Used'), ' in the Sources tab to see citations and proof links, or ', i('Read cited lines'), ' to inspect a recorded passage. Other search results stay in ', i('Search History'), '.'],
    ],
  },
  {
    title: 'Shortcuts and session management',
    items: [
      [b('Shortcuts:'), ' ', k('Ctrl+K'), ' filter chats · ', k('Ctrl+B'), ' toggle rail · ', k('Ctrl+\\'), ' toggle Canvas · ', k('Esc'), ' stop active turn.'],
      [c('Stop'), ' requests cancellation of the active turn. ', i('Archive'), ' moves a session out of the active list; restore it anytime.'],
    ],
  },
];

function appendPart(parent, part) {
  if (typeof part === 'string') {
    parent.appendChild(document.createTextNode ? document.createTextNode(part) : Object.assign(document.createElement('span'), { textContent: part }));
    return;
  }
  const [tag, text, cls] = part;
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  node.textContent = text;
  parent.appendChild(node);
}

export function renderGuide() {
  const host = document.getElementById('settings-guide-content');
  if (!host || host.dataset.rendered === 'true') return;
  const grid = document.createElement('div');
  grid.className = 'guide-grid';
  for (const sec of GUIDE_SECTIONS) {
    const card = document.createElement('section');
    card.className = 'guide-card';
    const heading = document.createElement('h3');
    heading.textContent = sec.title;
    const list = document.createElement('ul');
    for (const parts of sec.items) {
      const li = document.createElement('li');
      for (const part of parts) appendPart(li, part);
      list.appendChild(li);
    }
    card.append(heading, list);
    grid.appendChild(card);
  }
  if (host.replaceChildren) host.replaceChildren(grid);
  else {
    host.textContent = '';
    host.appendChild(grid);
  }
  host.dataset.rendered = 'true';
}
