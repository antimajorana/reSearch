//! Deterministic 12-trace PRM800K-style dataset for offline step-verifier calibration
//! (6 completely correct traces + 6 traces with a planted first wrong step at index `0..3`).

use super::calibration::PrmLabel;

#[derive(Debug, Clone, Copy)]
pub(super) enum StepCheckSpec {
    SymbolicPass,
    NumericPass { points: u64, digits: u64 },
    ModelAccepted,
    SymbolicFail { residual: &'static str },
    ReviewRejected { issue: &'static str },
}

pub(super) struct TraceStepSpec {
    pub(super) summary: &'static str,
    pub(super) prm_label: PrmLabel,
    pub(super) check: StepCheckSpec,
}

pub(super) struct PrmTraceSpec {
    pub(super) id: &'static str,
    pub(super) problem: &'static str,
    pub(super) ground_truth_first_wrong: Option<usize>,
    pub(super) steps: &'static [TraceStepSpec],
}

pub(super) const TRACE_SPECS: &[PrmTraceSpec] = &[
    // --- 6 completely correct traces ---
    PrmTraceSpec {
        id: "prm-ok-01-quadratic-roots",
        problem: "Solve x^2 - 5x + 6 = 0.",
        ground_truth_first_wrong: None,
        steps: &[
            TraceStepSpec { summary: "Factor x^2 - 5x + 6 = (x - 2)(x - 3)", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Verify x = 2 gives 4 - 10 + 6 = 0", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Verify x = 3 gives 9 - 15 + 6 = 0", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
        ],
    },
    PrmTraceSpec {
        id: "prm-ok-02-gaussian-moments",
        problem: "Evaluate E[X^2] for standard normal X.",
        ground_truth_first_wrong: None,
        steps: &[
            TraceStepSpec { summary: "Integrate by parts with u = x, dv = x exp(-x^2/2) dx", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Check integral numerically at 16 quadrature nodes to 50 digits", prm_label: PrmLabel::Positive, check: StepCheckSpec::NumericPass { points: 16, digits: 50 } },
            TraceStepSpec { summary: "Conclude second moment equals 1", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
        ],
    },
    PrmTraceSpec {
        id: "prm-ok-03-euler-identity",
        problem: "Verify e^{i pi} + 1 = 0 from Taylor series.",
        ground_truth_first_wrong: None,
        steps: &[
            TraceStepSpec { summary: "Expand exp(i theta) = cos(theta) + i sin(theta)", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Note absolute convergence of the complex power series on C", prm_label: PrmLabel::Neutral, check: StepCheckSpec::ModelAccepted },
            TraceStepSpec { summary: "Evaluate at theta = pi to obtain -1 + 1 = 0", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
        ],
    },
    PrmTraceSpec {
        id: "prm-ok-04-harmonic-oscillator",
        problem: "Verify ground-state energy E_0 = hbar omega / 2.",
        ground_truth_first_wrong: None,
        steps: &[
            TraceStepSpec { summary: "Write Hamiltonian in ladder form H = hbar omega (a^dag a + 1/2)", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Confirm Gaussian psi_0 normalization numerically", prm_label: PrmLabel::Positive, check: StepCheckSpec::NumericPass { points: 20, digits: 50 } },
            TraceStepSpec { summary: "Evaluate expectation <psi_0|H|psi_0> = hbar omega / 2 numerically", prm_label: PrmLabel::Positive, check: StepCheckSpec::NumericPass { points: 20, digits: 50 } },
        ],
    },
    PrmTraceSpec {
        id: "prm-ok-05-binomial-theorem",
        problem: "Sum binomial coefficients sum_{k=0}^n C(n,k) = 2^n.",
        ground_truth_first_wrong: None,
        steps: &[
            TraceStepSpec { summary: "Invoke binomial expansion (a + b)^n = sum C(n,k) a^k b^{n-k}", prm_label: PrmLabel::Positive, check: StepCheckSpec::ModelAccepted },
            TraceStepSpec { summary: "Substitute a = 1 and b = 1 into the expansion", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Simplify (1 + 1)^n = 2^n", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
        ],
    },
    PrmTraceSpec {
        id: "prm-ok-06-stirling-approx",
        problem: "Verify Stirling leading term for ln(n!).",
        ground_truth_first_wrong: None,
        steps: &[
            TraceStepSpec { summary: "Compare ln(Gamma(n+1)) against n ln n - n + (1/2) ln(2 pi n)", prm_label: PrmLabel::Positive, check: StepCheckSpec::NumericPass { points: 16, digits: 50 } },
            TraceStepSpec { summary: "Recall Euler-Maclaurin remainder decays as O(1/n)", prm_label: PrmLabel::Neutral, check: StepCheckSpec::ModelAccepted },
            TraceStepSpec { summary: "Confirm relative error vanishes at large n", prm_label: PrmLabel::Positive, check: StepCheckSpec::NumericPass { points: 16, digits: 50 } },
        ],
    },
    // --- 6 traces with planted first wrong step at known index 0..3 ---
    PrmTraceSpec {
        id: "prm-err-01-prime-factorization",
        problem: "Compute prime factorization of 200,000.",
        ground_truth_first_wrong: Some(1),
        steps: &[
            TraceStepSpec { summary: "Write 200,000 = 2 * 10^5", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Planted wrong exponent: 200,000 = 2^5 * 10^4", prm_label: PrmLabel::Negative, check: StepCheckSpec::SymbolicFail { residual: "120000" } },
            TraceStepSpec { summary: "Expand 2^5 * (2*5)^4 = 2^9 * 5^4", prm_label: PrmLabel::Negative, check: StepCheckSpec::SymbolicPass },
        ],
    },
    PrmTraceSpec {
        id: "prm-err-02-ibp-sign-flip",
        problem: "Compute integral of x cos(x) dx.",
        ground_truth_first_wrong: Some(2),
        steps: &[
            TraceStepSpec { summary: "Choose u = x and dv = cos(x) dx", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Differentiate du = dx and integrate v = sin(x)", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Planted sign flip: integral x cos(x) dx = x sin(x) - cos(x)", prm_label: PrmLabel::Negative, check: StepCheckSpec::SymbolicFail { residual: "-2*cos(x)" } },
        ],
    },
    PrmTraceSpec {
        id: "prm-err-03-dropped-factor",
        problem: "Compute d/dx sin(2x) at x = 0.",
        ground_truth_first_wrong: Some(0),
        steps: &[
            TraceStepSpec { summary: "Planted dropped chain-rule factor: d/dx sin(2x) = cos(2x)", prm_label: PrmLabel::Negative, check: StepCheckSpec::SymbolicFail { residual: "cos(2*x)" } },
            TraceStepSpec { summary: "Evaluate cos(0) = 1 at x = 0", prm_label: PrmLabel::Negative, check: StepCheckSpec::SymbolicPass },
        ],
    },
    PrmTraceSpec {
        id: "prm-err-04-boundary-error",
        problem: "Compute definite integral of sin(x) from 0 to pi.",
        ground_truth_first_wrong: Some(2),
        steps: &[
            TraceStepSpec { summary: "Antiderivative of sin(x) is -cos(x)", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Evaluate upper endpoint -cos(pi) = 1", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Planted boundary error: -cos(pi) - (-cos(0)) = 0", prm_label: PrmLabel::Negative, check: StepCheckSpec::SymbolicFail { residual: "-2" } },
        ],
    },
    PrmTraceSpec {
        id: "prm-err-05-div-by-zero",
        problem: "Solve (x^2 - 1)/(x - 1) = 2 for real x.",
        ground_truth_first_wrong: Some(1),
        steps: &[
            TraceStepSpec { summary: "Factor numerator x^2 - 1 = (x - 1)(x + 1)", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Planted division by zero: cancel (x - 1) and keep x = 1 as a root", prm_label: PrmLabel::Negative, check: StepCheckSpec::ReviewRejected { issue: "x = 1 makes denominator zero and is outside domain" } },
            TraceStepSpec { summary: "Report solution set {1}", prm_label: PrmLabel::Negative, check: StepCheckSpec::ModelAccepted },
        ],
    },
    PrmTraceSpec {
        id: "prm-err-06-wrong-int-limit",
        problem: "Compute integral of exp(2x) from x = 0 to x = 1.",
        ground_truth_first_wrong: Some(3),
        steps: &[
            TraceStepSpec { summary: "Substitute u = 2x", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Compute differential du = 2 dx so dx = du / 2", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Transform lower limit u(0) = 0", prm_label: PrmLabel::Positive, check: StepCheckSpec::SymbolicPass },
            TraceStepSpec { summary: "Planted wrong upper limit: (1/2) int_0^1 exp(u) du = (e - 1)/2", prm_label: PrmLabel::Negative, check: StepCheckSpec::SymbolicFail { residual: "(e**2 - e)/2" } },
        ],
    },
];
