# Windows startup and approvals

The v0.5.1 evaluation recorded a first manuscript approval wait of 15.68 s,
a second approval wait of 0.42 s, and another cold-start measurement of 19.99 s. The save path built the session
tool router before asking for approval. On Windows, constructing that router
staged the entire Python runtime even for a file edit. Research and Solve
turns could incur the same cost before sending their first provider request.
Only a Python operation now triggers runtime staging in those paths.
The existing approval gate, AppContainer profiles, per-session directory
checks, ACLs, worker roles, and worker protocol handshake still apply.

Windows native file copying preserves last-write times. Staging uses that
behavior and uses directory-entry metadata for regular files. An OS-held
file lock coordinates publication across processes and is released on process
exit. The runtime becomes eligible for reuse after the ACL grant and atomic
ready-marker publication. The new staging format uses a separate fingerprint
and lock so a running older version can retain its staged runtime during an
upgrade.

The Solve integration fixtures wait for ledger progress and the actual end of
the leg. They report the last event and run state if progress stalls. This
covers work that the old 45 s deadline could cut off while Python was starting.
Once the run ends, a missing check or review still fails the test. The browser
reconnect scenario keeps its approval deadline and checks that all four
non-Python approval routes leave the runtime unstaged. The browser also tests
text-only Solve with the worker intentionally unavailable and, when run from
the installed executable, with packaged worker support present. The packaged
reconnect test additionally approves an actual Python call after checking
that the request reached the researcher before runtime staging began.

## Reproduce the measurements

On the same Windows machine, build v0.5.1 and the candidate with the same
Rust profile and packaged Python input. Use a fresh temporary data directory
for each independent cold sample. Record the full output, the commit, the
Windows runner image or machine, the Python runtime version, and whether
other test jobs ran concurrently.

1. Copy only `crates/worker/tests/runtime_staging.rs` from the candidate into
   the baseline checkout. From each checkout set `RE_SEARCH_PYTHON` to the
   same packaged `python.exe` path and `RE_SEARCH_STAGE_SAMPLES=3`, then run
   `cargo test -p worker --test runtime_staging -- --nocapture`. Compare the
   reported `cold_us` and `warm_us` medians and ranges. Warm here means reuse
   of a published runtime within one data directory.
2. On the candidate set `RE_SEARCH_WORKER_TIMINGS=1` for the worker and
   Solve integration tests to log microseconds by phase. The trace separates
   source probe, fingerprint, lock wait, base copy, package and script copy,
   publication and ACL, profile setup, worker launch, hello, and response
   wait. Runtime stages are included in launch time if a worker goes cold.
3. Build `cargo build -p mcp-server --bin core`, then run
   `cargo test -p desktop-server --test solve_cli_e2e_parity -- --test-threads=1 --nocapture`
   with the same interpreter. Check protocol, solve.check, and verifier
   assertions as well as elapsed time. The fixture uses simulated CLI
   providers and real core and Python processes.
4. Install Playwright's bundled Chromium with `python -m playwright install chromium`.
   Run `python crates/desktop-server/tests/workbench_browser.py --binary <installed-cli-exe>`
   against the isolated installation. Each viewport reports the time from the
   first and second manuscript save clicks to their corresponding approval
   buttons. The first-save measurement includes browser dispatch and rendering.
   The browser fixtures use temporary profiles and loopback model servers.
