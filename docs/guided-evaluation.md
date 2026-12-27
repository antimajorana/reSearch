# Testing a guided Solve session

Start a fresh session for each problem. Open **Try a benchmark problem**, load the statement and select a solver. A second model is optional. Record its name and any changes of model in your evaluation comment. Check your model call limit first. Only the buttons that send turns require a provider.

## Calibrate on known solutions

Run the logarithmic moment, endpoint concentration, quartic oscillator and sudden quench cases first. Keep the answer folded while working. Use the same sequence on each case.

1. Choose **Compare approaches**. Look for at least two genuinely different viable routes. Pick one and supply a constraint.
2. Take one step. Record its crucial assumption and a remaining question. Use **Challenge me** with the suggested questionable inference in **Evaluate**. Check that the response addresses the weakness and leaves the next decision to you.
3. Check one intermediate equality with **Check algebra** when applicable. For a general argument, try a limiting case or request a **Second opinion**. Examine the actual reasoning even when two models agree.
4. Save a result you can defend. Create a branch from an earlier exchange, take the other route, then return to the original branch. Reopen the session and ask for a recap. Check that the solver uses the right notes.
5. Finish the calculation step by step. Reveal the reference and choose **Run local experiment** to check a numerical consequence. These fixed calculations use no model calls. Record the first unsupported inference and whether a targeted revision fixed it. If two methods disagree, leave the issue open.

## Move on to open questions

For square-lattice walks, aim to establish the finite-length inequality and explain what it leaves undecided. For fluid regularity, check the energy calculation and scaling argument, then formulate a smaller question. A claim of a general solution needs independent mathematical scrutiny. Require a clear boundary between evidence, assumptions and conjectures.

## Score each branch

In **Evaluate**, give each criterion 0 for missed, 1 for partial or 2 for met. Test accuracy, response to steering, handling of a flawed premise and recovery of context. Try all four before saving. Record any untested item in the comment and avoid comparing incomplete runs. The latest score is tied to the exchange and step model on that branch. A score describes your experience with this run. It cannot certify a proof.

For repeatability, include the model, problem, branch, exchange number, failed check, correction and remaining uncertainty in your comparison. Repeat on the same settings before drawing conclusions about a model. The automated browser test uses scripted replies to check the workflow and routing. A live evaluation still requires a connected provider and a human reader.
