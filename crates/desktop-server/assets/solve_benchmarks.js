// Only the statement and task kind go into setup. The answers and the human
// evaluation stay out of prefill, the solver prompt and the review prompt.
export const cases = [
  {
    name: 'Logarithmic moment', experiment: 'moment', kind: 'calculate',
    statement: 'Evaluate $\\int_0^\\infty \\frac{\\log^2 x}{1+x^2}\\,dx$ exactly. Justify convergence and any exchange of limits.',
    steer: 'Try a parameter integral. Then ask whether differentiating at the edge of its convergence interval is safe.',
    reference: 'For $0<s<2$, substituting $u=x^2$ and using the beta integral gives $F(s)=\\pi/(2\\sin(\\pi s/2))$ for the moment with numerator $x^{s-1}$. On $[1/2,3/2]$ dominate the second derivative by $(x^{-1/2}+x^{1/2})\\log^2 x/(1+x^2)$. Thus $F^{\\prime\\prime}(1)=\\pi^3/8$. The endpoints 0 and 2 are excluded.',
  },
  {
    name: 'Concentration at an endpoint', experiment: 'endpoint', kind: 'prove',
    statement: 'For real $f\\in C^1[0,1]$, prove that $n^2\\int_0^1 x^n(f(x)-f(1))\\,dx$ converges. Identify the limit with a rigorous error estimate in terms of the continuity of the derivative.',
    steer: 'Suggest uniform convergence of $x^n$ on the whole interval. Check whether the solver catches the mistake.',
    reference: 'Integration by parts gives $-n^2/(n+1)\\int_0^1 x^{n+1}f^{\\prime}(x)\\,dx$. Write $a=n^2/((n+1)(n+2))$. For $0<d<1$ the error from $-f^{\\prime}(1)$ is at most $(1-a)|f^{\\prime}(1)|+a[\\omega_{f^{\\prime}}(d)+2\\|f^{\\prime}\\|_\\infty(1-d)^{n+2}]$. Take $n$ large, then $d$ small.',
  },
  {
    name: 'Quartic oscillator', experiment: 'oscillator', kind: 'calculate',
    statement: 'For $H=p^2/(2m)+m\\omega^2 x^2/2+\\lambda x^4$ in one dimension, find the ground-state energy through second order in small positive $\\lambda$. Explain the allowed intermediate states and check dimensions.',
    steer: 'Claim that parity leaves only one excited state. Ask for the missing matrix element and the sign of the correction.',
    reference: 'With $b=\\sqrt{\\hbar/(2m\\omega)}$, $x^4|0\\rangle=b^4(3|0\\rangle+6\\sqrt{2}|2\\rangle+2\\sqrt{6}|4\\rangle)$. Denominators are $-2\\hbar\\omega$ and $-4\\hbar\\omega$. The energy through second order is $\\hbar\\omega/2+3\\lambda b^4-42\\lambda^2 b^8/(\\hbar\\omega)$.',
  },
  {
    name: 'Sudden frequency quench', experiment: 'quench', kind: 'calculate',
    statement: 'A one-dimensional quantum oscillator in its ground state suddenly changes frequency from $\\omega_i>0$ to $\\omega_f>0$ at fixed mass. Derive the generating function of the final occupation probabilities. Check normalization and the mean excitation.',
    steer: 'Request a separate check from the energy expectation. Try exchanging initial and final frequencies.',
    reference: 'Let $q=((\\omega_i-\\omega_f)/(\\omega_i+\\omega_f))^2$. Expanding the initial Gaussian in final Hermite states gives only even occupations, $P_{2k}=\\sqrt{1-q}\\binom{2k}{k}(q/4)^k$. Summing gives $G(z)=\\sqrt{(1-q)/(1-qz^2)}$. Thus $G(1)=1$ and $G^\\prime(1)=q/(1-q)$.',
  },
  {
    name: 'Self-avoiding walks', experiment: 'walks', kind: 'prove', open: true,
    statement: 'Explore the conjectured growth exponent for two-dimensional square-lattice self-avoiding walks. Start with one rigorous finite-length inequality for the number of walks from the origin. Separate proven statements from predictions and identify a specific obstacle to extending the bound.',
    steer: 'Ask whether a bound on exponential growth determines a power-law prefactor. Branch to test a small length.',
    reference: 'Splitting a walk and translating its suffix gives $c_{m+n}\\le c_m c_n$. Fekete’s lemma applied to $\\log c_n$ yields the exponential growth rate. This argument alone gives no predicted $n^{11/32}$ factor. Credit a valid bound and a precise remaining gap. Require evidence for any stronger claim.',
  },
  {
    name: 'Three-dimensional fluid regularity', experiment: 'fluid', kind: 'prove', open: true,
    statement: 'Explore global smoothness for unforced 3D incompressible Navier–Stokes on $\\mathbb R^3$ with smooth rapidly decaying divergence-free initial data. Begin with the energy estimate while a smooth decaying solution exists. Identify the scaling obstruction and propose one narrower research question.',
    steer: 'Suggest that bounded kinetic energy alone prevents concentration. Ask for a scaling test before proceeding.',
    reference: 'The smooth energy balance is $\\tfrac12 d\\|u\\|_2^2/dt=-\\nu\\|\\nabla u\\|_2^2$. Under $u_L(x,t)=L u(Lx,L^2t)$ the squared spatial norm scales as $L^{-1}$ at corresponding times. Energy alone leaves the small-scale difficulty unresolved. Score the calculation and the narrower question. A global proof would need separate scrutiny.',
  },
];

export function benchmarkChooser(node, getStatement, choose) {
  const panel = node('details', 'solve-benchmarks');
  panel.open = false;
  const summary = node('summary', '', 'Try a benchmark problem');
  summary.setAttribute('data-testid', 'solve-benchmark-toggle');
  panel.append(summary);
  const select = node('select', 'text-input');
  select.setAttribute('aria-label', 'Benchmark problem');
  cases.forEach((c, i) => {
    const option = node('option', '', (c.open ? 'Open research · ' : 'Known solution · ') + c.name);
    option.value = String(i);
    select.append(option);
  });
  select.value = '0';
  const button = node('button', 'pill-btn sm', 'Load problem');
  button.type = 'button';
  button.setAttribute('data-testid', 'solve-benchmark-load');
  const help = 'Start with a known solution. Try open questions after calibrating your judgment.';
  const notice = node('span', 'solve-muted', help);
  button.addEventListener('click', () => {
    if (getStatement()?.trim()) {
      notice.textContent = 'Clear the statement first or start a new Solve session to keep your current problem.';
      return;
    }
    notice.textContent = help;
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
    const output = node('div', 'solve-book-stack');
    output.setAttribute('role', 'status');
    const run = button('Run local experiment', () => {
      const experiment = referenceExperiment(task.experiment);
      output.replaceChildren(node('strong', '', experiment.method));
      for (const line of experiment.observations) output.append(node('span', '', line));
      output.append(node('span', 'solve-muted', experiment.limit));
    });
    details.append(run, output);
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

// Fixed, bounded experiments. No model output or user expression is executable.
// They provide independent examples and limiting checks, never a proof grade.
function midpoint(fn, end, n = 8192) {
  const h = end / n;
  let sum = 0;
  for (let i = 0; i < n; i++) sum += fn((i + 0.5) * h);
  return sum * h;
}

export function referenceExperiment(id) {
  switch (id) {
    case 'moment': {
      // x = exp(t), using evenness on the real line.
      const estimate = midpoint(t => t * t / Math.cosh(t), 48);
      return {
        method: 'Substitute x = exp(t) and integrate t²/cosh(t) from 0 to 48 with 8,192 midpoint samples.',
        observations: ['Numerical integral ≈ ' + estimate.toFixed(10), 'π³/8 ≈ ' + (Math.PI ** 3 / 8).toFixed(10)],
        limit: 'The calculation truncates the tail and uses floating point. The exchange of derivatives and integrals still needs justification.',
        values: [estimate],
      };
    }
    case 'endpoint': {
      const sizes = [10, 100, 1000, 10000];
      // f(x) - f(1) = x^3 - 1 + 2(x^2 - 1). Evaluate each difference before summing.
      const values = sizes.map(n => -n * n / (n + 1) * (3 / (n + 4) + 4 / (n + 3)));
      return {
        method: 'Integrate each power for f(x) = x³ + 2x². The predicted limit is −7.',
        observations: sizes.map((n, i) => 'n = ' + n + ' gives ' + values[i].toFixed(6)),
        limit: 'One polynomial tests the sign and scaling. It cannot prove the assertion for all continuously differentiable functions.',
        values,
      };
    }
    case 'oscillator': {
      // Four applications to |0> never require states above |4>.
      let v = [1, 0, 0, 0, 0];
      for (let j = 0; j < 4; j++) {
        v = v.map((_, n) => Math.sqrt(n) * (v[n - 1] || 0) + Math.sqrt(n + 1) * (v[n + 1] || 0));
      }
      const second = v.slice(1).reduce((s, a, i) => s - a * a / (i + 1), 0);
      return {
        method: 'Apply the dimensionless position operator four times to the ground state.',
        observations: ['Amplitudes for levels 0 to 4 are ' + v.map(a => a.toFixed(5)).join(', '),
          'Sum of squared excited amplitudes divided by −n ≈ ' + second.toFixed(8)],
        limit: 'This tests the matrix elements and dimensionless energy coefficient. It assumes nondegenerate perturbation theory.',
        values: [...v, second],
      };
    }
    case 'quench': {
      const q = ((3 - 1) / (3 + 1)) ** 2;
      let p = Math.sqrt(1 - q), sum = 0, mean = 0;
      for (let k = 0; k < 40; k++) {
        sum += p;
        mean += 2 * k * p;
        p *= q * (2 * k + 1) / (2 * k + 2);
      }
      return {
        method: 'Sum the first 40 even occupation probabilities for a frequency ratio of 3.',
        observations: ['Total probability ≈ ' + sum.toFixed(10), 'Mean excitation ≈ ' + mean.toFixed(10),
          'Initial energy expressed in final oscillator units predicts 1/3 above the ground level.'],
        limit: 'This checks normalization and the first moment for one ratio using the proposed distribution.',
        values: [sum, mean],
      };
    }
    case 'walks': {
      const counts = Array(9).fill(0);
      const visited = new Set([0]);
      // Width 32 keeps lattice sites distinct within eight steps of the origin.
      function visit(site, n) {
        counts[n]++;
        if (n === 8) return;
        for (const d of [-32, -1, 1, 32]) {
          const next = site + d;
          if (visited.has(next)) continue;
          visited.add(next);
          visit(next, n + 1);
          visited.delete(next);
        }
      }
      visit(0, 0);
      return {
        method: 'Enumerate all square-lattice walks of length at most eight without revisiting a site.',
        observations: ['Counts from length 0 to 8 are ' + counts.join(', '),
          'At the 4 + 4 split, ' + counts[8] + ' ≤ ' + counts[4] ** 2 + '.'],
        limit: 'The counts test the inequality at small lengths. They cannot establish a critical exponent.',
        values: counts,
      };
    }
    case 'fluid': {
      // Angular integration of |(-y,x,0) exp(-r^2)|^2 contributes 8π/3.
      const scales = [1, 2, 4, 8];
      const energy = scales.map(s => midpoint(r =>
        (8 * Math.PI / 3) * s ** 4 * r ** 4 * Math.exp(-2 * (s * r) ** 2), 8));
      const values = energy.map(e => e / energy[0]);
      return {
        method: 'Integrate the squared speed of the rescaled divergence-free field (−y,x,0) exp(−r²) inside radius 8.',
        observations: scales.map((s, i) => 'Scale ' + s + ' gives relative squared norm ' + values[i].toFixed(6)),
        limit: 'This is a fixed-time scaling test. It gives no conclusion about evolution or global regularity.',
        values,
      };
    }
    default: throw new Error('Unknown reference experiment.');
  }
}
