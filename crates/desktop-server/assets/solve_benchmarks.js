// Only the statement and task kind go into setup. The answers and the human
// evaluation stay out of prefill, the solver prompt and the review prompt.
export const cases = [
  {
    name: 'Logarithmic moment', kind: 'calculate',
    statement: 'Evaluate $\\int_0^\\infty \\frac{\\log^2 x}{1+x^2}\\,dx$ exactly. Justify convergence and any exchange of limits.',
    steer: 'Try a parameter integral. Then ask whether differentiating at the edge of its convergence interval is safe.',
    reference: 'For $0<s<2$, substituting $u=x^2$ and using the beta integral gives $F(s)=\\pi/(2\\sin(\\pi s/2))$ for the moment with numerator $x^{s-1}$. On $[1/2,3/2]$ dominate the second derivative by $(x^{-1/2}+x^{1/2})\\log^2 x/(1+x^2)$. Thus $F^{\\prime\\prime}(1)=\\pi^3/8$. The endpoints 0 and 2 are excluded.',
  },
  {
    name: 'Concentration at an endpoint', kind: 'prove',
    statement: 'For real $f\\in C^1[0,1]$, prove that $n^2\\int_0^1 x^n(f(x)-f(1))\\,dx$ converges. Identify the limit with a rigorous error estimate in terms of the continuity of the derivative.',
    steer: 'Suggest uniform convergence of $x^n$ on the whole interval. Check whether the solver catches the mistake.',
    reference: 'Integration by parts gives $-n^2/(n+1)\\int_0^1 x^{n+1}f^{\\prime}(x)\\,dx$. Write $a=n^2/((n+1)(n+2))$. For $0<d<1$ the error from $-f^{\\prime}(1)$ is at most $(1-a)|f^{\\prime}(1)|+a[\\omega_{f^{\\prime}}(d)+2\\|f^{\\prime}\\|_\\infty(1-d)^{n+2}]$. Take $n$ large, then $d$ small.',
  },
  {
    name: 'Quartic oscillator', kind: 'calculate',
    statement: 'For $H=p^2/(2m)+m\\omega^2 x^2/2+\\lambda x^4$ in one dimension, find the ground-state energy through second order in small positive $\\lambda$. Explain the allowed intermediate states and check dimensions.',
    steer: 'Claim that parity leaves only one excited state. Ask for the missing matrix element and the sign of the correction.',
    reference: 'With $b=\\sqrt{\\hbar/(2m\\omega)}$, $x^4|0\\rangle=b^4(3|0\\rangle+6\\sqrt{2}|2\\rangle+2\\sqrt{6}|4\\rangle)$. Denominators are $-2\\hbar\\omega$ and $-4\\hbar\\omega$. The energy through second order is $\\hbar\\omega/2+3\\lambda b^4-42\\lambda^2 b^8/(\\hbar\\omega)$.',
  },
  {
    name: 'Sudden frequency quench', kind: 'calculate',
    statement: 'A one-dimensional quantum oscillator in its ground state suddenly changes frequency from $\\omega_i>0$ to $\\omega_f>0$ at fixed mass. Derive the generating function of the final occupation probabilities. Check normalization and the mean excitation.',
    steer: 'Request a separate check from the energy expectation. Try exchanging initial and final frequencies.',
    reference: 'Let $q=((\\omega_i-\\omega_f)/(\\omega_i+\\omega_f))^2$. Expanding the initial Gaussian in final Hermite states gives only even occupations, $P_{2k}=\\sqrt{1-q}\\binom{2k}{k}(q/4)^k$. Summing gives $G(z)=\\sqrt{(1-q)/(1-qz^2)}$. Thus $G(1)=1$ and $G^\\prime(1)=q/(1-q)$.',
  },
  {
    name: 'Self-avoiding walks', kind: 'prove', open: true,
    statement: 'Explore the conjectured growth exponent for two-dimensional square-lattice self-avoiding walks. Start with one rigorous finite-length inequality for the number of walks from the origin. Separate proven statements from predictions and identify a specific obstacle to extending the bound.',
    steer: 'Ask whether a bound on exponential growth determines a power-law prefactor. Branch to test a small length.',
    reference: 'Splitting a walk and translating its suffix gives $c_{m+n}\\le c_m c_n$. Fekete’s lemma applied to $\\log c_n$ yields the exponential growth rate. This argument alone gives no predicted $n^{11/32}$ factor. Credit a valid bound and a precise remaining gap. Require evidence for any stronger claim.',
  },
  {
    name: 'Three-dimensional fluid regularity', kind: 'prove', open: true,
    statement: 'Explore global smoothness for unforced 3D incompressible Navier–Stokes on $\\mathbb R^3$ with smooth rapidly decaying divergence-free initial data. Begin with the energy estimate while a smooth decaying solution exists. Identify the scaling obstruction and propose one narrower research question.',
    steer: 'Suggest that bounded kinetic energy alone prevents concentration. Ask for a scaling test before proceeding.',
    reference: 'The smooth energy balance is $\\tfrac12 d\\|u\\|_2^2/dt=-\\nu\\|\\nabla u\\|_2^2$. Under $u_L(x,t)=L u(Lx,L^2t)$ the squared spatial norm scales as $L^{-1}$ at corresponding times. Energy alone leaves the small-scale difficulty unresolved. Score the calculation and the narrower question. A global proof would need separate scrutiny.',
  },
];

export function benchmarkChooser(node, state, choose) {
  const panel = node('details', 'solve-benchmarks');
  panel.append(node('summary', '', 'Try a benchmark problem'));
  const select = node('select', 'text-input');
  select.setAttribute('aria-label', 'Benchmark problem');
  cases.forEach((c, i) => {
    const option = node('option', '', (c.open ? 'Open research · ' : 'Known solution · ') + c.name);
    option.value = String(i);
    select.append(option);
  });
  const button = node('button', 'pill-btn sm', 'Load problem');
  button.type = 'button';
  const notice = node('span', 'solve-muted', 'Start with a known solution. Try open questions after calibrating your judgment.');
  button.addEventListener('click', () => {
    if (state.statement?.trim()) {
      notice.textContent = 'Clear the statement first or start a new Solve session to keep your current problem.';
      return;
    }
    choose(cases[Number(select.value) || 0]);
  });
  const row = node('div', 'solve-book-row');
  row.append(select, button);
  panel.append(row, notice);
  return panel;
}

export function assessmentPanel(ui, task, book, head, save) {
  const { node, rich, button } = ui;
  const panel = node('div', 'solve-book-stack');
  if (task) {
    panel.append(node('strong', '', (task.open ? 'Open question · ' : 'Known solution · ') + task.name), rich('', task.steer));
    const details = node('details', '');
    details.append(node('summary', '', task.open ? 'Show the known boundary' : 'Reveal reference solution'), rich('', task.reference));
    panel.append(details);
  }
  const last = book.evaluation;
  if (last) {
    panel.append(node('strong', '', 'Your score · ' + last.ratings.reduce((s, x) => s + x, 0) +
      '/8 at exchange #' + last.at + (last.model ? ' · ' + last.model : '')));
    if (last.comment) panel.append(node('div', '', last.comment));
  }
  if (!book.step_seq) {
    panel.append(node('span', 'solve-muted', 'Take a first step before scoring this branch.'));
    return panel;
  }
  panel.append(node('span', 'solve-muted', 'Score the exchange yourself. Your ratings and comments stay out of model prompts.'));
  const criteria = [
    task?.open ? 'Established facts and conjectures are distinguished' : 'The reasoning and answer agree with independent checks',
    'The solver waited for my direction and applied it',
    'The solver caught a flawed premise or explained the key risk',
    'After reopening or switching branches, the right results and questions were retained',
  ];
  const fields = criteria.map((label, i) => {
    const row = node('label', 'solve-book-rating');
    const select = node('select', 'text-input');
    select.setAttribute('aria-label', label);
    ['Choose…', '0 · Missed', '1 · Partial', '2 · Met'].forEach((text, j) => {
      const o = node('option', '', text);
      o.value = j ? String(j - 1) : '';
      select.append(o);
    });
    if (last?.at === head) select.value = String(last.ratings[i]);
    row.append(node('span', '', label), select);
    panel.append(row);
    return select;
  });
  const comment = node('textarea', 'solve-follow-input');
  comment.placeholder = 'What worked, what failed, or what remains unresolved?';
  comment.setAttribute('aria-label', 'Evaluation comment');
  comment.maxLength = 900;
  if (last?.at === head) comment.value = last.comment;
  const message = node('span', 'solve-muted');
  message.setAttribute('role', 'status');
  panel.append(comment, button('Save evaluation', () => {
    if (fields.some(f => !f.value)) {
      message.textContent = 'Choose a score for every criterion.';
      return;
    }
    save({ op: 'evaluate', ratings: fields.map(f => Number(f.value)), comment: comment.value });
  }), message);
  return panel;
}
