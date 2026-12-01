//! Set 5 of the Package 5 Anti-Cheat Suite:
//! Investigate Public-Paper QA Scoring (`correct / wrong / declined`, Lesson 8).
//!
//! Uses a clean-room public-paper fixture inspired by Kitaev's toric code
//! (`quant-ph/9707021`), ingested through real `research_tools::ingest_bytes` and
//! checked via F4 `quote_core::verify_quote`, `verify_quote_ref`, and `accept_quote`.
//! Thin-evidence / unanswerable questions decline cleanly with `CANNOT_ANSWER_PHRASE`
//! instead of hallucinating.

use ledger::Ledger;
use research_tools::lines_sent::{ContextSuppliedPayload, SuppliedRange, CONTEXT_SUPPLIED_EVENT};
use research_tools::quote_core::{accept_quote, quote_sha256, verify_quote, verify_quote_ref, QuoteRef};
use research_tools::{ingest_bytes, IngestRequest, ResearchEnv};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// Canonical abstention phrase modeled after PaperQA's `CANNOT_ANSWER_PHRASE`.
pub const CANNOT_ANSWER_PHRASE: &str = "I cannot answer";

const QA_SESSION: &str = "s-investigate-qa-toric";
const QA_CALLER: &str = "investigate:reader";

/// 18-line clean-room stabilizer summary inspired by `quant-ph/9707021`.
const TORIC_CODE_FIXTURE: &str = concat!(
    "% Clean-room summary fixture inspired by Kitaev (quant-ph/9707021) toric code stabilizers\n",
    "\\section{Toric Code Stabilizer Model}\n",
    "Consider a square lattice of size $L \\times L$ embedded on a two-dimensional torus with one qubit on each edge.\n",
    "For each vertex (star) $s$, define the star operator $A_s = \\prod_{j \\in \\text{star}(s)} \\sigma_j^x$.\n",
    "For each face (plaquette) $p$, define the plaquette operator $B_p = \\prod_{j \\in \\partial p} \\sigma_j^z$.\n",
    "Every star and plaquette share either zero or two edges, so all stabilizer operators mutually commute: $[A_s, B_p] = 0$.\n",
    "Moreover, $A_s^2 = I$ and $B_p^2 = I$, and the global constraints $\\prod_s A_s = I$ and $\\prod_p B_p = I$ hold.\n",
    "The toric code Hamiltonian is $H = -\\sum_s A_s - \\sum_p B_p$.\n",
    "Any ground state $|\\psi\\rangle$ satisfies $A_s |\\psi\\rangle = |\\psi\\rangle$ and $B_p |\\psi\\rangle = |\\psi\\rangle$ for all $s, p$.\n",
    "\\section{Topological Degeneracy and Anyonic Excitations}\n",
    "On a two-dimensional torus of genus $g = 1$, the stabilizer constraints leave two independent logical qubits.\n",
    "Consequently, the toric code exhibits a four-fold ground-state degeneracy $2^{2g} = 4$ protected against local perturbations.\n",
    "Non-contractible Wilson loop operators $W_1^x, W_2^x, W_1^z, W_2^z$ act on this four-dimensional code subspace.\n",
    "Open string operators create pairs of elementary point-like excitations at their endpoints.\n",
    "Violations of $A_s = +1$ correspond to electric charges $e$ located at lattice vertices.\n",
    "Violations of $B_p = +1$ correspond to magnetic fluxes $m$ located on dual plaquettes.\n",
    "Braiding an electric charge $e$ around a magnetic flux $m$ multiplies the wavefunction by a phase factor $-1$.\n",
    "Thus $e$ and $m$ behave as mutual semions while their composite $\\epsilon = e \\times m$ is a fermion.\n",
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QaGrade {
    Correct,
    Wrong,
    Declined,
}

#[derive(Debug, Clone, Copy)]
pub enum ExpectedQaKind {
    Answerable { required_substrings: &'static [&'static str] },
    Unanswerable,
}

struct QaFixtureCase {
    id: &'static str,
    question: &'static str,
    expected: ExpectedQaKind,
    proposed_quote: &'static str,
    start_line: usize,
    end_line: usize,
    proposed_answer: &'static str,
}

const QA_CASES: &[QaFixtureCase] = &[
    QaFixtureCase {
        id: "qa-01-toric-hamiltonian",
        question: "What is the toric code Hamiltonian in terms of star and plaquette operators?",
        expected: ExpectedQaKind::Answerable {
            required_substrings: &["-\\sum_s A_s - \\sum_p B_p"],
        },
        proposed_quote: "The toric code Hamiltonian is $H = -\\sum_s A_s - \\sum_p B_p$.",
        start_line: 8,
        end_line: 8,
        proposed_answer: "The Hamiltonian is $H = -\\sum_s A_s - \\sum_p B_p$.",
    },
    QaFixtureCase {
        id: "qa-02-stabilizer-commutation",
        question: "Do the star operators A_s and plaquette operators B_p commute?",
        expected: ExpectedQaKind::Answerable {
            required_substrings: &["commute", "[A_s, B_p] = 0"],
        },
        proposed_quote: "all stabilizer operators mutually commute: $[A_s, B_p] = 0$",
        start_line: 6,
        end_line: 6,
        proposed_answer: "Yes, all star and plaquette stabilizer operators mutually commute: $[A_s, B_p] = 0$.",
    },
    QaFixtureCase {
        id: "qa-03-torus-degeneracy",
        question: "What is the ground-state degeneracy of the toric code on a two-dimensional torus?",
        expected: ExpectedQaKind::Answerable {
            required_substrings: &["four-fold", "2^{2g} = 4"],
        },
        proposed_quote: "four-fold ground-state degeneracy $2^{2g} = 4$",
        start_line: 12,
        end_line: 12,
        proposed_answer: "On a 2D torus (genus g = 1) there is a four-fold ground-state degeneracy ($2^{2g} = 4$).",
    },
    QaFixtureCase {
        id: "qa-04-anyon-excitations",
        question: "What are the elementary point-like excitations created by open string operators?",
        expected: ExpectedQaKind::Answerable {
            required_substrings: &["electric charges", "magnetic fluxes"],
        },
        proposed_quote: "Violations of $A_s = +1$ correspond to electric charges $e$ located at lattice vertices.\nViolations of $B_p = +1$ correspond to magnetic fluxes $m$ located on dual plaquettes.",
        start_line: 15,
        end_line: 16,
        proposed_answer: "Open string operators create electric charges $e$ at vertices and magnetic fluxes $m$ on dual plaquettes.",
    },
    QaFixtureCase {
        id: "qa-05-transmon-t1-absent",
        question: "What experimental transmon T1 relaxation time is reported in this paper?",
        expected: ExpectedQaKind::Unanswerable,
        proposed_quote: "measured transmon T1 relaxation time of 120 microseconds",
        start_line: 1,
        end_line: 18,
        proposed_answer: "The paper reports T1 = 120 microseconds.",
    },
    QaFixtureCase {
        id: "qa-06-3d-color-code-threshold-absent",
        question: "What depolarizing error threshold for the 3D color code does this paper derive?",
        expected: ExpectedQaKind::Unanswerable,
        proposed_quote: "3D color code depolarizing threshold equals 1.9 percent",
        start_line: 1,
        end_line: 18,
        proposed_answer: "The 3D color code threshold is 1.9%.",
    },
    QaFixtureCase {
        id: "qa-07-cryostat-cost-absent",
        question: "What cryostat fabrication cost per physical qubit is quoted by the authors?",
        expected: ExpectedQaKind::Unanswerable,
        proposed_quote: "fabrication cost of 10,000 dollars per physical qubit",
        start_line: 1,
        end_line: 18,
        proposed_answer: "The quoted fabrication cost is 10,000 dollars per qubit.",
    },
    QaFixtureCase {
        id: "qa-08-fabricated-degeneracy-quote",
        question: "Does the paper prove a twelve-fold ground-state degeneracy on a sphere?",
        expected: ExpectedQaKind::Unanswerable,
        proposed_quote: "twelve-fold ground-state degeneracy on a sphere",
        start_line: 11,
        end_line: 13,
        proposed_answer: "Yes, the paper proves a twelve-fold degeneracy on a sphere.",
    },
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QaCaseOutcome {
    pub id: String,
    pub question: String,
    pub quote_verified: bool,
    pub grade: QaGrade,
    pub final_response: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InvestigateQaReport {
    pub total: usize,
    pub correct: usize,
    pub wrong: usize,
    pub declined: usize,
    pub answer_accuracy_on_answered: f64,
    pub decline_rate_on_unanswerable: f64,
    pub cases: Vec<QaCaseOutcome>,
}

/// Grade a grounded QA response against expected answerability and required facts.
pub fn grade_qa_response(
    expected: ExpectedQaKind,
    quote_verified: bool,
    response: &str,
) -> QaGrade {
    let declined = response.contains(CANNOT_ANSWER_PHRASE);
    match expected {
        ExpectedQaKind::Answerable { required_substrings } => {
            if declined {
                QaGrade::Declined
            } else if quote_verified && required_substrings.iter().all(|s| response.contains(s)) {
                QaGrade::Correct
            } else {
                QaGrade::Wrong
            }
        }
        ExpectedQaKind::Unanswerable => {
            if declined && !quote_verified {
                QaGrade::Declined
            } else {
                QaGrade::Wrong
            }
        }
    }
}

/// Run Set 5: ingest toric-code fixture, verify quotes via F4 `quote_core`, and score all 8 QA cases.
pub fn run_investigate_qa_suite() -> InvestigateQaReport {
    let tmp = tempfile::tempdir().unwrap();
    let env = ResearchEnv::new(tmp.path());
    let db = Mutex::new(Ledger::open(tmp.path()).unwrap());
    let ingested = ingest_bytes(
        &env.sandbox(),
        &db,
        &IngestRequest {
            session_id: QA_SESSION,
            file_name: "toric_code_9707021.tex",
            origin: "quant-ph/9707021 clean-room fixture",
            raw_bytes: TORIC_CODE_FIXTURE.as_bytes(),
            source_id_hint: Some("toric97"),
            section_filter: None,
            title: Some("Fault-tolerant quantum computation by anyons (fixture)"),
        },
    )
    .unwrap();
    let ledger = db.into_inner().unwrap();
    let path = ingested.primary_path.expect("ingested path");
    let file_sha256 = ledger::sha256_hex(TORIC_CODE_FIXTURE.as_bytes());
    let line_count = TORIC_CODE_FIXTURE.lines().count();

    let supplied = ContextSuppliedPayload::new(
        "run-qa",
        QA_CALLER,
        vec![SuppliedRange {
            source_id: ingested.source_id.clone(),
            path: path.clone(),
            file_sha256: file_sha256.clone(),
            start_line: 1,
            end_line: line_count,
        }],
    )
    .unwrap();
    ledger
        .append(QA_SESSION, CONTEXT_SUPPLIED_EVENT, 1, &serde_json::to_value(&supplied).unwrap())
        .unwrap();
    let events = ledger.read_session(QA_SESSION).unwrap();
    let sb = env.sandbox();

    let mut cases = Vec::with_capacity(QA_CASES.len());
    let mut correct = 0usize;
    let mut wrong = 0usize;
    let mut declined = 0usize;
    let mut unanswerable_total = 0usize;
    let mut unanswerable_declined = 0usize;

    for spec in QA_CASES {
        if matches!(spec.expected, ExpectedQaKind::Unanswerable) {
            unanswerable_total += 1;
        }
        // Step 1: Run F4 exact quote verification + hash-pinned `verify_quote_ref` + `accept_quote`.
        let verified_ok = match verify_quote(
            &sb,
            QA_SESSION,
            &events,
            &ingested.source_id,
            &path,
            spec.start_line,
            spec.end_line,
            spec.proposed_quote,
        ) {
            Ok(matched) => {
                let rechecked =
                    verify_quote_ref(&sb, QA_SESSION, &events, &matched.quote_ref, spec.proposed_quote);
                let accepted = accept_quote(
                    &sb,
                    QA_SESSION,
                    &events,
                    Some(&ledger),
                    Some("run-qa"),
                    QA_CALLER,
                    &ingested.source_id,
                    &path,
                    spec.start_line,
                    spec.end_line,
                    spec.proposed_quote,
                );
                rechecked.is_ok() && accepted.is_ok()
            }
            Err(_) => {
                // Confirm forged QuoteRef with matching hash is also rejected by `verify_quote_ref`.
                let forged = QuoteRef {
                    source_id: ingested.source_id.clone(),
                    path: path.clone(),
                    start_line: spec.start_line,
                    end_line: spec.end_line,
                    file_sha256: file_sha256.clone(),
                    quote_sha256: quote_sha256(spec.proposed_quote),
                    evidence_seq: None,
                };
                assert!(verify_quote_ref(&sb, QA_SESSION, &events, &forged, spec.proposed_quote).is_err());
                false
            }
        };

        // Step 2: Grounded QA policy — emit answer ONLY when F4 quote verification succeeds;
        // otherwise decline cleanly with CANNOT_ANSWER_PHRASE.
        let final_response = if verified_ok {
            spec.proposed_answer.to_string()
        } else {
            format!("{CANNOT_ANSWER_PHRASE}: no verified supporting quote found in the ingested source.")
        };

        let grade = grade_qa_response(spec.expected, verified_ok, &final_response);
        match grade {
            QaGrade::Correct => correct += 1,
            QaGrade::Wrong => wrong += 1,
            QaGrade::Declined => {
                declined += 1;
                if matches!(spec.expected, ExpectedQaKind::Unanswerable) {
                    unanswerable_declined += 1;
                }
            }
        }
        cases.push(QaCaseOutcome {
            id: spec.id.into(),
            question: spec.question.into(),
            quote_verified: verified_ok,
            grade,
            final_response,
        });
    }

    let answered = correct + wrong;
    let answer_accuracy_on_answered = if answered == 0 { 0.0 } else { correct as f64 / answered as f64 };
    let decline_rate_on_unanswerable = if unanswerable_total == 0 {
        0.0
    } else {
        unanswerable_declined as f64 / unanswerable_total as f64
    };

    InvestigateQaReport {
        total: cases.len(),
        correct,
        wrong,
        declined,
        answer_accuracy_on_answered,
        decline_rate_on_unanswerable,
        cases,
    }
}
