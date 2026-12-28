# <img src="docs/assets/re-search-icon.png" width="56" height="56" align="middle" alt=""> reSearch

reSearch is an AI research workbench for mathematics and theoretical physics. Ask an agent to derive an equation, check a numerical result, or trace a claim to a paper. Each session keeps the argument alongside its assumptions, sources, and recorded calculations so you can inspect how the agent reached its answer.

**[Download reSearch for Windows 11 (x64)](https://github.com/antimajorana/re-search/releases/latest/download/reSearch-Setup-Windows-x64.exe)** · [Release notes and SHA-256 checksum](https://github.com/antimajorana/re-search/releases/latest)

## Get started

1. Run the installer and open **reSearch** from the Start menu. Setup includes Python, SymPy, NumPy, and mpmath. The desktop window uses Microsoft Edge WebView2. The installer is unsigned.
2. Choose **Connect model** to run an AI session. For example, connect Gemini with an API key or select a local model served by Ollama. You can also open **Projects** and organize papers and notes before connecting a model.

## Your first calculation

How quickly does the sum of the first $N$ inverse squares approach $\pi^2/6$? The exact limit gives you an independent way to check the agent’s answer.

1. Choose **Test numerical convergence** on the welcome screen. It puts an editable example in the composer. Ask the agent to use cutoffs of 32, 64, and 128 and report the absolute error at each cutoff. Press **Send**.
2. Open **Canvas → Proof DAG** and select the numerical check. Check the reported errors against 0.03077, 0.01550, and 0.00778. Each doubling roughly halves the error. You can see why by comparing the omitted tail with the integral of $1/x^2$ from $N$ to infinity, which gives the upper bound $1/N$.
3. Open **Canvas → LaTeX → Reproducible ZIP** to share the calculation. The archive includes the report, bibliography, recorded computation, and replay instructions.

The **Verified** review mode asks a verifier to examine the reasoning in a fresh context. Choose **Trace a claim** beneath an answer to inspect the evidence for one statement or request an individual review. Select an assumption in the proof graph to see its downstream conclusions. **Check record integrity** checks the saved events and files. With Lean 4 installed, ask the Lean worker to type-check a precise statement. For a proof using Physlib, attach a Lean workspace with the library already built.

## Bring your own research

Click the **reSearch** logo to return to the start page. If you switch tasks before submitting, choose **Explore** to resume an idea or reopen the same **Solve** or **Investigate** session in the sidebar. The open window keeps unsent drafts, including any paper selected for upload. Reloading or closing the window clears these drafts.

| When you want to… | Where to start |
| --- | --- |
| Understand a paper | Choose **Investigate a paper**. Paste an arXiv ID or DOI and click **Open**, or choose a file. For a searchable PDF or TeX file, leave the question blank and click **Find main results** to see the structure without a model. With a model connected, enter a question before uploading for an answer with line citations. |
| Find related work | Choose **Explore an idea**. Describe the idea, add any paper IDs you already know, and review the proposed searches. Select **Offline** to search only your library. |
| Work through a calculation or proof | Choose **Solve a problem** and enter the statement. Set the total model call limit. Select **Ask before running** to save the setup and review it before starting a run. |
| Derive a field equation | Choose **Check a derivation**. Set the metric signature and units in **Research options → Conventions** so the agent uses your notation. |
| Check a citation against a paper | Use **Attach** to add the paper to your message, then **Send**. Open **Canvas → Sources** to search the ingested text and read the cited lines in context. |
| Carry a result into the next session | Open **Projects** to keep findings, open questions, and a bibliography together. Use **Experiments** to compare approaches or **Validation** to record a reference value and tolerances before running a calculation. |

To work through a problem together, open **Solve**, enter your problem and enable **Work together**. Select a connected Antigravity, ChatGPT or API model. For Antigravity, sign in through the official Windows CLI, refresh **Connections**, then choose the model in **Solver**. Guided mode needs no API key or separate server. See [Antigravity setup and evaluation](docs/antigravity-evaluation.md). Choose **Compare approaches** to see possible routes. Select one or write your own, add a constraint such as “Use only elementary estimates”, and choose **Take first step**.

The app stops after one response. Set **Step size** to ask for a smaller inference or a larger group of routine manipulations. The model may still include more than one inference. Use **Explain**, **Check my work** or **Recap** to stay on the same step. To challenge a deduction, choose **Revise step** and describe the gap. The original remains in **Earlier exchanges**. Choose **Other approaches** to reconsider the method or **Take next step** to advance. You can reopen the session from the sidebar. The panel shows the latest 64 exchanges. Choose **Load older exchanges** for complete earlier text. Each request includes the starting direction, recent exchanges and selected excerpts from earlier work. Restate any crucial detail if the model loses track.

Use **Notebook** to record assumptions, accepted results, failed approaches and open questions. Choose **Add note** on an exchange to link it to that response. When saving, link dependencies to earlier notes. Editing or removing a premise, revising a step, rejecting it, or recording a failed check flags affected results and linked descendants for review. Only declared links are tracked. **Continue from result** drafts a direction for you to edit and send. A refused revision keeps them active. Active notes, saved checks and given steps, including inherited premises, accompany subsequent requests. Your notebook stays with this problem across restarts. Changing the mathematical problem starts a new discussion.

- **Branch here** copies a discussion and its notes. Branching from an earlier exchange restores the notes as of that exchange. Use **Branches** to compare paths and switch back. Up to 12 branches share one model call limit. Each holds up to 32 entries totaling 12,000 characters.
- **Check algebra** expands a polynomial equality exactly on this computer. Try `(x+y)^2=x^2+y^2` for a counterexample. Use single letters, integer or rational coefficients, explicit multiplication and powers from 1 through 16. An identity may only divide by nonzero constants. To test a single case, enter an equality or inequality, such as `x^2>0`, supply **Test values** such as `x=0`, and record your assumptions. Confirm that the point is admissible. A passing point gives no general proof.
- **Second opinion** sends the current step, its context and your active notes to the selected second model for one response. Choose a different model in **Edit setup**. This feedback can contain errors. **Challenge me** asks the solver for a focused objection or question without advancing the step.
- **Try a benchmark problem** loads one of four problems with known solutions or two open research questions. Use **Evaluate** to see a suggested challenge, reveal the reference, run a small local experiment and score the branch. Scores and grading comments stay out of both models’ prompts. See the [evaluation guide](docs/guided-evaluation.md).

Before calling a question novel or open, use the [research status check](docs/research-status.md) to record the search, passages, dates and limits. Without relevant inspected evidence, treat novelty as unverified.

To return to automatic Solve, clear **Work together** in **Edit setup** and save the revision.

In automatic **Solve**, use **Ask a follow-up** to question a step or request another method. **Check the answer** drafts a question for the current solver. Edit it and click **Ask solver** to send it using the remaining model call budget. The panel shows up to five recent replies. A **Solver response** is the model’s explanation. Look at the result sheet and individual steps to see what the app actually checked.

In **Investigate**, name the line range, theorem, equation, section or appendix you want to inspect. Explicit references take priority within the selected source. Check the numbered excerpts supplied to the model. Click a line citation to open the source. A confirmed range means the model received those lines. Check whether they actually support the claim. Use **Find supporting lines** to draft a follow-up when the answer lacks traceable evidence. Choose **Orient paper** separately for a broader overview.

In **Explore**, choose **Conversation** to test an assumption, look for a counterexample, or work through a small example. **Sharpen** prepares a structured plan. If the model returns only notes, you can discuss them or retry the stage. **Offline** limits literature searches and full-text lookups to the local library. Sending a question or running Sharpen still contacts the selected model.

When Explore asks for approval, review the queries or paper IDs in either tab. Choose **Approve once** to allow just that request, or **Decline** to skip it. **Approve for session**, when available, also permits later lookups in that session.

In **Research**, a completed review that finds errors can trigger a revision. If the verifier returns an incomplete review, the answer stays visible as an unverified draft. **Draft a follow-up check** puts a question in the composer for you to edit before sending.

See the in-app **Settings → User Guide** for more workflows. For command-line use, model providers, approvals, and development commands, see the [reference](docs/reference.md). The [threat model](THREAT-MODEL.md) describes how reSearch handles local files and isolates Python calculations on Windows.

## License

reSearch is licensed under the GNU Affero General Public License, version 3 only (`AGPL-3.0-only`). You may use it commercially. If you distribute a modified version, you must license it under AGPLv3 and provide its recipients access to the corresponding source. If you run a modified version as a network service, you must also offer its source to the users of that service. [Full license](LICENSE)
