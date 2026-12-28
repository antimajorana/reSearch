"""Exercise the built workbench using Playwright and an isolated local data directory."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
from zipfile import ZipFile

JOURNEY_NAMES: tuple[str, ...] = (
    "workbench 1440x900",
    "workbench 1024x768",
    "workbench 390x844",
    "research display",
    "pdf preview",
    "recovery example",
    "investigation",
    "session folders",
    "mode stages",
    "pkg3 honesty rendering citations budgets",
    "pkg4 shell polish accessibility rename folders",
    "h5 stream reconnect",
    "h5 long session fold",
    "h5 audit regressions",
    "pkg5a shell simplification and polish",
    "pkg5b investigate cleanup explain menus polish",
    "pkg5c solve why legend artifacts explore polish",
    "qa slice 1 shell settings lessons library",
    "qa slice 3 investigate v3 shell entry katex",
    "qa slice 4 solve setup steps why remember",
    "qa slice 5 explore views exports attachments",
)


def parse_shard_spec(spec: str) -> tuple[int, int]:
    """Parse a 1-based INDEX/TOTAL shard specification strictly."""
    if not isinstance(spec, str) or not re.fullmatch(r"[0-9]+/[0-9]+", spec):
        raise ValueError(f"Invalid shard spec {spec!r}; expected INDEX/TOTAL (e.g. 1/2)")
    index_str, total_str = spec.split("/", 1)
    index, total = int(index_str), int(total_str)
    if total < 1 or index < 1 or index > total:
        raise ValueError(f"Shard spec {spec!r} out of range; expected 1 <= INDEX <= TOTAL")
    return index, total


def select_shard(items: list | tuple, spec: str) -> list:
    """Return the round-robin interleaved slice for 1-based shard INDEX/TOTAL."""
    index, total = parse_shard_spec(spec)
    return list(items[index - 1 :: total])


def check_workbench(browser, binary, width, height):
    from playwright.sync_api import expect
    from project_backup_browser import check_project_backup

    with tempfile.TemporaryDirectory(prefix="re-search-browser-") as temp:
        root = Path(temp)
        workspace = root / "manuscript"
        workspace.mkdir()
        (workspace / "field.tex").write_text(r"\section{Boundary conditions}", encoding="utf-8")
        (workspace / "notes.tex").write_text("Notes", encoding="utf-8")
        server = subprocess.Popen(
            [str(binary), "ui", "--data-dir", str(root / "data"), "--workspace", str(workspace),
             "--port", "0", "--no-open", "true", "--print-url-json", "true",
             "--agy", str(root / "unavailable-agy.exe"),
             "--claude", str(root / "unavailable-claude.exe"),
             "--api-base", "http://127.0.0.1:9"],
            stdout=subprocess.PIPE, text=True,
        )
        context = browser.new_context(viewport={"width": width, "height": height})
        errors = []
        page = context.new_page()
        if width == 1024:
            # Reproduce a save request arriving during a gap in the live event stream.
            page.add_init_script("""const listen = EventSource.prototype.addEventListener;
                EventSource.prototype.addEventListener = function(name, ...args) {
                    if (name !== 'approval_requested') return listen.call(this, name, ...args);
                };""")
        page.on("pageerror", lambda error: errors.append(str(error)))
        try:
            page.goto(json.loads(server.stdout.readline())["url"])
            expect(page.get_by_role("heading", name="Start a research question")).to_be_visible()
            expect(page.locator("#canvas-toggle")).to_have_attribute("aria-expanded", "false")
            page.get_by_role("button", name="Investigate a conjecture").click()
            expect(page.locator("#composer-input")).to_be_focused()
            assert "square complex matrices" in page.locator("#composer-input").input_value()
            options = page.locator("#research-options summary")
            options.focus()
            options.press("Enter")
            page.get_by_role("button", name="Interactive", exact=True).click()
            expect(page.locator('[data-rigor-preset="interactive"]')).to_have_attribute("aria-pressed", "true")
            page.keyboard.press("Escape")
            expect(options).to_be_focused()
            expect(page.locator("#research-options")).not_to_have_attribute("open", "")
            options.click()
            page.get_by_role("button", name="Conventions", exact=True).click()
            conventions = page.get_by_label("Pinned mathematical and physics conventions", exact=True)
            expect(conventions).to_be_focused()
            conventions.fill("Work in natural units.")
            page.get_by_role("button", name="Save Conventions").click()
            expect(options).to_be_focused()
            options.click()
            page.get_by_role("button", name="Conventions", exact=True).click()
            expect(conventions).to_have_value("Work in natural units.")
            conventions.press("Escape")
            expect(options).to_be_focused()
            page.locator("#composer-input").fill("")

            page.get_by_role("button", name="Open a research project").click()
            page.get_by_role("button", name="New project", exact=True).click()
            page.get_by_label("Project name").fill("Boundary terms")
            page.get_by_label("Research question or conjecture").fill("Which variations preserve the action?")
            page.get_by_role("button", name="Save project").click()
            expect(page.locator("#project-title")).to_have_text("Boundary terms")
            page.get_by_role("tab", name="Findings").click()
            page.get_by_label("Add a finding or failed approach").fill("Periodic boundary terms cancel.")
            page.get_by_role("button", name="Add note").click()
            expect(page.locator("#project-finding-list")).to_contain_text("Periodic boundary terms cancel.")
            page.get_by_role("button", name="New session", exact=True).click()
            expect(page.locator("#project-overview")).to_be_hidden()

            # Attachments can be ingested and inspected even without a model.
            page.locator("#composer-upload-input").set_input_files({
                "name": "variation.txt", "mimeType": "text/plain",
                "buffer": b"Boundary conditions\nPeriodic variations cancel the surface term.\n",
            })
            page.get_by_role("button", name="Send prompt", exact=True).click()
            expect(page.locator("#composer-files")).to_be_hidden()
            canvas_toggle = page.locator("#canvas-toggle")
            if canvas_toggle.get_attribute("aria-expanded") != "true":
                canvas_toggle.click()
            sources = page.get_by_role("tab", name="Sources")
            expect(sources).to_be_in_viewport()
            sources.click()
            page.get_by_label("Search ingested paper passages").fill("periodic variations")
            page.locator("#paper-passage-form").get_by_role("button").click()
            expect(page.locator("#paper-passage-results")).to_contain_text("cancel the surface term")
            page.get_by_role("tab", name="LaTeX").click()
            manuscript = page.get_by_label("Manuscript editor")
            files = page.locator("#latex-file-select")
            files.select_option("field.tex")
            expect(manuscript).to_have_value(r"\section{Boundary conditions}")
            manuscript.fill(r"\section{Revised boundary conditions}")
            files.select_option("notes.tex")
            expect(manuscript).to_have_value("Notes")
            files.select_option("field.tex")
            expect(manuscript).to_have_value(r"\section{Revised boundary conditions}")
            page.evaluate("async () => (await import('/assets/api.js')).updateProviderSettings({auto_approve_tools:false})")
            save_btn = page.locator("#latex-save-btn")
            for sample, content in enumerate((
                r"\section{Revised boundary conditions}",
                r"\section{Revised boundary conditions, final}",
            ), start=1):
                manuscript.fill(content)
                started = time.perf_counter()
                save_btn.click()
                decision = page.locator(".approval-card").get_by_role(
                    "button", name=re.compile(r"^Approve (Once|& Run)$"),
                )
                expect(decision).to_be_in_viewport(timeout=20000)
                approval_ms = (time.perf_counter() - started) * 1000
                print(f"manuscript_approval width={width} sample={sample} wait_ms={approval_ms:.2f}", flush=True)
                decision.click()
                expect(page.locator("#stream-status-pill")).to_have_text("Ready")
                if canvas_toggle.get_attribute("aria-expanded") != "true":
                    canvas_toggle.click()
                expect(save_btn).to_be_enabled()
                assert (workspace / "field.tex").read_text(encoding="utf-8") == content
            assert not (root / "data" / "runtime").exists(), "saving a manuscript must not stage Python"
            with page.expect_download() as exported:
                page.get_by_role("button", name="Reproducible ZIP").click()
            with ZipFile(exported.value.path()) as bundle:
                names = bundle.namelist()
                assert {"report.tex", "report.html"}.issubset(names)
                # This session cites no sources, so no empty references.bib ships (E6).
                assert "references.bib" not in names
            if width <= 1120:
                page.get_by_role("button", name="Close Canvas").click()
                expect(canvas_toggle).to_be_focused()

            page.reload()
            page.locator("#projects-open-btn").click()
            expect(page.locator("#project-title")).to_have_text("Boundary terms")
            page.get_by_role("tab", name="Findings").click()
            expect(page.locator("#project-finding-list")).to_contain_text("Periodic boundary terms cancel.")
            if width == 1440:
                check_project_backup(browser, binary, root, page)
            assert not errors, errors
            print(f"{width}×{height}: draft, research options, project, ingestion, evidence, ZIP, and reload passed")
        finally:
            context.close()
            server.terminate()
            server.wait(timeout=10)


def _build_journeys(binary: Path) -> list[tuple[str, object]]:
    from research_display_browser import check_research_display
    from pdf_preview_browser import check_pdf_preview
    from recovery_example_browser import check_recovery_example
    from investigation_browser import check_investigation
    from session_folders_browser import check_session_folders
    from mode_stages_browser import check_mode_stages
    from pkg3_browser import check_pkg3
    from pkg4_browser import check_pkg4
    from h5_stream_reconnect_browser import check_h5_stream_reconnect
    from h5_long_session_browser import check_h5_long_session
    from h5_audit_regressions_browser import check_h5_audit_regressions
    from pkg5a_shell_browser import check_pkg5a_shell
    from pkg5b_investigate_browser import check_pkg5b_investigate
    from pkg5c_solve_explore_browser import check_pkg5c
    from qa_slice1_browser import check_qa_slice1
    from qa_slice3_browser import check_qa_slice3
    from qa_slice4_browser import check_qa_slice4
    from qa_slice5_browser import check_slice5_explore

    all_journeys = [
        ("workbench 1440x900", lambda b: check_workbench(b, binary, 1440, 900)),
        ("workbench 1024x768", lambda b: check_workbench(b, binary, 1024, 768)),
        ("workbench 390x844", lambda b: check_workbench(b, binary, 390, 844)),
        ("research display", check_research_display),
        ("pdf preview", lambda b: check_pdf_preview(b, binary)),
        ("recovery example", lambda b: check_recovery_example(b, binary)),
        ("investigation", lambda b: check_investigation(b, binary)),
        ("session folders", lambda b: check_session_folders(b, binary)),
        ("mode stages", lambda b: check_mode_stages(b, binary)),
        ("pkg3 honesty rendering citations budgets", lambda b: check_pkg3(b, binary)),
        ("pkg4 shell polish accessibility rename folders", lambda b: check_pkg4(b, binary)),
        ("h5 stream reconnect", lambda b: check_h5_stream_reconnect(b, binary)),
        ("h5 long session fold", lambda b: check_h5_long_session(b, binary)),
        ("h5 audit regressions", lambda b: check_h5_audit_regressions(b, binary)),
        ("pkg5a shell simplification and polish", lambda b: check_pkg5a_shell(b, binary)),
        ("pkg5b investigate cleanup explain menus polish", lambda b: check_pkg5b_investigate(b, binary)),
        ("pkg5c solve why legend artifacts explore polish", lambda b: check_pkg5c(b, binary)),
        ("qa slice 1 shell settings lessons library", lambda b: check_qa_slice1(b, binary)),
        ("qa slice 3 investigate v3 shell entry katex", lambda b: check_qa_slice3(b, binary)),
        ("qa slice 4 solve setup steps why remember", lambda b: check_qa_slice4(b, binary)),
        ("qa slice 5 explore views exports attachments", lambda b: check_slice5_explore(b, binary)),
    ]
    assert [name for name, _ in all_journeys] == list(JOURNEY_NAMES), "JOURNEY_NAMES drifted from _build_journeys"
    return all_journeys


def main():
    import sys
    import traceback
    from playwright.sync_api import sync_playwright

    cli = argparse.ArgumentParser(description=__doc__)
    executable = "re-search.exe" if os.name == "nt" else "re-search"
    cli.add_argument("--binary", type=Path, default=Path("target/debug") / executable)
    cli.add_argument("--chromium", help="Use a system Chromium executable")
    cli.add_argument("--shard", default="1/1", help="1-based INDEX/TOTAL shard slice (default: 1/1)")
    args = cli.parse_args()
    try:
        parse_shard_spec(args.shard)
    except ValueError as exc:
        cli.error(str(exc))
    binary = args.binary.resolve()
    journeys = select_shard(_build_journeys(binary), args.shard)
    failures = []
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(executable_path=args.chromium)
        try:
            for index, (name, run) in enumerate(journeys, 1):
                try:
                    run(browser)
                    print(f"[shard {args.shard}] [{index}/{len(journeys)}] PASS {name}", flush=True)
                except Exception:
                    failures.append((name, traceback.format_exc()))
                    print(f"[shard {args.shard}] [{index}/{len(journeys)}] FAIL {name}", flush=True)
        finally:
            browser.close()
    if failures:
        for name, tb in failures:
            print(f"\n=== FAIL: {name} ===\n{tb}", file=sys.stderr, end="", flush=True)
        sys.exit(1)


if __name__ == "__main__":
    main()
