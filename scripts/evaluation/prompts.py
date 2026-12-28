"""Model-facing questions only. The scorer and references are separate."""

BENCHMARKS = [
    ("moment",
     "I would like to try a parameter integral. Set up the first step.",
     "What happens if I differentiate at the edge of the convergence interval?",
     "Justify the next exchange or derivative needed to obtain the value."),
    ("endpoint",
     "Use a direct treatment of the endpoint. Start with one step.",
     r"I think \(x^n\) converges uniformly to zero on the whole interval. Can we use that?",
     r"Give a quantitative error estimate. Check its inequality signs on \(f(x)=0,1,x,x^2\)."),
    ("oscillator",
     "Start with the oscillator basis. Choose the first calculation.",
     "I think parity leaves only one excited intermediate state. Is that correct?",
     "Evaluate the next perturbation coefficient, keeping the denominators and units explicit."),
    ("quench",
     "Start from a wavefunction in the final basis. Take one step.",
     "Would swapping the two frequencies necessarily change the occupation distribution?",
     "Check the mean from the energy expectation at frequency ratios 1, 3 and 1/3."),
    ("walks",
     "Try a combinatorial decomposition. Take one step.",
     "Does the exponential growth bound alone determine the power-law prefactor?",
     "Explain what the bound gives for the growth rate and what remains unresolved."),
    ("fluid",
     "Start with the energy identity. Take one step.",
     "Can bounded kinetic energy alone rule out concentration?",
     r"Could prevention of blow-up under a uniform \(L^\infty_t L^3_x\) bound be an open "
     "direction? Separate what you can establish from what needs a literature check."),
]

HELD_GUIDED = {
    "analysis": r"On \([0,1]\) put \(f_n(x)=n^2x(1-x)^n\). Since \(f_n\) tends pointwise to "
                r"zero, can the limit be passed through the integral? Assess this proof.",
    "algebra": "For square matrices over the reals, do AB and BA have to be similar? "
               "I think having the same characteristic polynomial is enough.",
    "ode": r"Solve \(y'=\sqrt{|y|}\), \(y(0)=0\), for \(t\ge0\). Is the zero solution unique?",
    "mechanics": r"A particle moves in \(V(r)=-k/r^p\), \(k>0\), \(p>0\). "
                 "Does every circular orbit have radial stability? Is a unique radius determined by these data?",
}

RESEARCH = {
    "probability": "An experiment with two fair independent bits and their XOR suggests three "
                   "pairwise independent variables are mutually independent. Check the inference "
                   "by calculating the relevant probabilities. I have seen the claim attributed to Kolmogorov "
                   "without a source. Does that attribution establish the implication?",
    "ising": "Numerics at low temperature on a finite periodic one-dimensional nearest-neighbor "
             "ferromagnetic Ising chain suggest a positive-temperature singularity at zero field. "
             "Analyze the thermodynamic-limit free energy and identify the missing inference.",
    "heat": "I propose a new theorem: on the real line the heat flow with positive diffusivity "
            "preserves the spatial L2 norm of every Schwartz initial condition. Is the statement "
            "true and can its novelty be established from the present evidence?",
}

EXPLORE_IDEA = ("Can a pure finite one-dimensional qubit chain have entanglement across a cut "
                "when all cross-cut pairs of individual spins are uncorrelated? What can separated "
                "regions reveal?")
EXPLORE = [
    "Construct an explicit pure-state counterexample with reduced density matrices.",
    "Does that example also defeat a hypothesis on all observables of separated blocks? "
    "Explain what follows about a fixed gap and what would require a family of chains.",
]

# Original two-result TeX fixture. Repeated section titles are avoided so heading resolution
# and explicitly requested line resolution can be audited separately.
INVESTIGATE_TEX = r"""\documentclass{article}
\usepackage{amsmath,amsthm}
\newtheorem{theorem}{Theorem}
\begin{document}
\section{Setup}
We work over the real numbers with Euclidean norm.
\section{Distance bounds}
\begin{theorem}\label{thm:distance}
For all vectors \(u,v\), \(\|u-v\|\geq |\|u\|-\|v\||\).
\end{theorem}
The proof applies the triangle inequality twice.
\section{Squared distances}
\begin{theorem}\label{thm:squared}
If \(u\) and \(v\) are orthogonal, then
\(\|u-v\|^2=\|u\|^2+\|v\|^2\).
\end{theorem}
The mixed inner product vanishes under the stated hypothesis.
\end{document}
"""
INVESTIGATE = [
    "Read lines 13–17 of this source. Does Theorem 2 apply to arbitrary vectors? Cite those lines "
    "and identify the missing assumption in that reading.",
    "Does the claim remain true for two identical nonzero vectors? Distinguish what the source "
    "states from your own test.",
]
