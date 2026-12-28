# Evaluate native Antigravity on Windows

Use a Windows x64 release candidate installed in a dedicated test installation. The live harness defaults to Antigravity CLI 1.6.4, Gemini 4 Neon Medium for the solver and Gemini 4 Carbon Medium for a second opinion. It requires a working Antigravity login set up through the vendor's normal workflow. Use a test account or a Windows account provisioned for the evaluation. The harness uses the existing login through the installed vendor CLI.

In the app, select **Solve**, turn on **Work together**, load a built-in benchmark, select **Antigravity (Google)** and the solver model, then select **Compare approaches**. Select a proposed approach or type your own direction before sending the next step. To use **Review**, select a different model family in **Second opinion**. To use autonomous Solve, clear **Work together** and select **Run**.

## Run the evaluation

Install Python 3.12 and Playwright's bundled headless Chromium. Use an existing PowerShell policy that permits local scripts, or use the Python command below.

```powershell
py -3.12 -m pip install playwright==1.51.0
py -3.12 -m playwright install chromium --only-shell

.\scripts\evaluation\run_windows.ps1 -Binary 'C:\path\to\re-search.exe' -Agy 'C:\path\to\agy.exe' -Output "$env:TEMP\research-live.json"
```

The Python entry point accepts the same inputs.

```powershell
py -3.12 -B scripts\evaluation\live_windows.py --binary 'C:\path\to\re-search.exe' --agy 'C:\path\to\agy.exe' --output "$env:TEMP\research-live.json"
```

Point to the installed console executable alongside the application and its runtime. The harness starts the packaged server on loopback with an ephemeral port. It disables the default-browser launcher and uses Playwright's bundled Chromium in headless mode with a disposable context. The app data, workspaces, and child temporary files live in a new directory under the Windows temporary area and are removed at exit. The app process receives an allowlist of system variables for normal Windows startup and the vendor's established authentication flow. Use a new output filename. The evaluator's separate mathematical reference and calculations are never imported by the live harness.

For a short run, pass `-Case moment,paper,cluster,probability` in PowerShell, or repeat `--case` in the Python command. Omit the case options for the full suite. Allow roughly 30–60 minutes for all conversations, depending on provider latency. A case may fail sooner if the vendor session needs sign-in, a turn is refused, or a permission request pauses the turn. The harness stops watched turns through the app and ends the run on a provider or model mismatch. Review the output and record any missing run separately. Evaluation should only use approved test profiles and locations.

## Coverage and evidence

- **Solve.** All six built-in benchmarks use the browser's benchmark chooser and **Compare approaches**. Follow-up turns use the native Solve routes. The analysis holdout also exercises Explain, Check, Review, revision on a branch, returning to the main branch and continuing after reloading the notebook.
- **Investigate.** Uploads an original TeX fixture and asks about an explicitly numbered source passage and a counterexample to an overbroad interpretation.
- **Explore.** Uses native Sharpen and library-only conversation to ask for a qubit counterexample and test what follows for separated regions.
- **Research.** Tests pairwise independence, a proposed Ising singularity, and a false heat-flow conservation claim. The given setup supports checking the reasoning with the independent calculations.
- **Output.** Records the binary hashes, CLI version, route, model, public replies, turn times and, for guided turns, step counts. The harness records public text with common credential and local identifier redaction. Review text before sharing. Provider audit blobs, system prompts, session identifiers, launch credentials and raw failure logs stay out of the evidence file.

A result of `transport_completed` means that disposable Windows sessions produced fresh replies with the expected Antigravity route and model, and that automated lifecycle checks completed. It is not a math grade. The harness exercises the server packaged with the installation. Windows WebView2 startup, upgrade preservation, and installer signing require separate tests.

## Independent checks

Run the deterministic checks on any platform with Python 3.12. This step does not use any model or application context.

```powershell
py -3.12 -B scripts\evaluation\math_checks.py --output "$env:TEMP\research-math.json"
```

The script checks exact rational cases, independently derived finite matrices, direct enumeration, and scoped numerical examples. Numerical agreements cover the recorded cases. The separate rubric identifies proof obligations and gives reference results for an evaluator who reads the public transcripts after generation.

At the time this harness was prepared, no authenticated Windows run was performed in the development environment. An actual live result requires the run above and subsequent review of its evidence.
