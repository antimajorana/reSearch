"""H5 Suite (c): Permanent UI/layout/handoff/focus regression checks across all modes."""

from __future__ import annotations

from pathlib import Path
import re
import tempfile
import time
from typing import Any

from playwright.sync_api import Browser, Locator, Page, expect

from h5_support import (
    assert_no_runtime_errors,
    open_h5_install,
    open_h5_page,
)

INTERNAL_NODE_ID_RE = re.compile(r"\bn-[a-z0-9]{6,}\b")

SAMPLE_TEX = r"""\documentclass{article}
\begin{document}
\title{Spectral Cohomology and Renormalization Bounds}
\begin{abstract}
Bounds on spectral gaps via reduced COHOMOLOGY and RENORMALIZATION.
\end{abstract}
\section{SPECTRAL COHOMOLOGY AND RENORMALIZATION GROUPS}
\begin{theorem}[COHOMOLOGY RENORMALIZATION DIFFEOMORPHISM Bound]\label{thm:cohom-renorm}
Every smooth DIFFEOMORPHISM preserves reduced COHOMOLOGY under exact RENORMALIZATION flows with spectral gap $\lambda_2 \le 2\sqrt{d-1}$.
\end{theorem}
\begin{proof}
Iterate the DIFFEOMORPHISM pullback and apply Lemma~\ref{lem:renorm-base}.
\end{proof}
\section{Auxiliary Estimates}
\begin{lemma}[RENORMALIZATION Base Estimate]\label{lem:renorm-base}
For any finite regular complex, COHOMOLOGY concentrates under RENORMALIZATION.
\end{lemma}
\begin{proof}
By Hodge decomposition on cochains.
\end{proof}
\end{document}
"""


def _assert_composer_healthy(page: Page, label: str) -> None:
    composer = page.locator("#composer-input")
    expect(composer).to_be_visible()
    metrics = composer.evaluate(
        """el => {
          const r = el.getBoundingClientRect();
          return { height: r.height, width: r.width };
        }"""
    )
    assert metrics["height"] >= 30.0, f"{label}: composer height < 30px: {metrics}"
    assert metrics["width"] >= 80.0, f"{label}: composer width < 80px: {metrics}"


def _open_new_research(page: Page) -> None:
    more = page.locator("#rail-more-menu")
    if more.get_attribute("open") is None:
        more.locator("summary").first.click()
    page.locator("#new-research-btn").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "research")


def _assert_paused_composer_typing(page: Page, label: str, chunks: list[str]) -> None:
    composer = page.locator("#composer-input")
    composer.click()
    composer.fill("")
    acc = ""
    for chunk in chunks:
        page.keyboard.type(chunk, delay=15)
        acc += chunk
        time.sleep(0.45)
        state = page.evaluate(
            """() => {
              const el = document.getElementById('composer-input');
              const r = el ? el.getBoundingClientRect() : null;
              return {
                activeId: document.activeElement?.id || '',
                value: el ? el.value : '',
                height: r ? r.height : 0,
                width: r ? r.width : 0,
              };
            }"""
        )
        assert state["activeId"] == "composer-input", f"{label}: focus lost after {acc!r}: {state}"
        assert state["value"] == acc, f"{label}: text mismatch after {acc!r}: {state}"
        assert state["height"] >= 30.0, f"{label}: composer height < 30px after {acc!r}: {state}"
        assert state["width"] >= 80.0, f"{label}: composer width < 80px after {acc!r}: {state}"


def _select_theorem_node(page: Page) -> None:
    shell = page.locator("#investigation-v3-shell")
    expect(shell).to_be_visible(timeout=15000)
    thm_item = shell.locator(".inv-result-item", has_text="COHOMOLOGY RENORMALIZATION DIFFEOMORPHISM").first
    if thm_item.count() > 0:
        thm_item.click()
    else:
        thm_btn = shell.locator(".inv-outline-btn", has_text="COHOMOLOGY RENORMALIZATION DIFFEOMORPHISM").first
        if thm_btn.count() > 0:
            thm_btn.click()
    expect(shell.locator(".inv-node-statement")).to_be_visible(timeout=10000)
    expect(shell.locator(".inv-node-statement")).not_to_contain_text("Loading statement", timeout=10000)


def _check_composer_view_switches(page: Page, tex_path: Path) -> str:
    # Seed an existing Research session first so we can also switch back via #session-list .session-item.
    _open_new_research(page)
    _assert_composer_healthy(page, "initial Research session")
    expect(page.locator("#session-list .session-item").first).to_be_visible()

    # Investigate before uploading TeX paper: Paper -> Conversation and Conversation -> Paper -> Conversation.
    page.locator("#new-investigation-btn").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "investigate")
    expect(page.locator("#composer-input")).to_be_hidden()

    page.locator("#show-investigation-chat").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-investigation-view", "chat")
    _assert_composer_healthy(page, "Investigate (no paper) Paper -> Conversation")

    page.locator("#show-paper-map").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-investigation-view", "map")
    expect(page.locator("#composer-input")).to_be_hidden()

    page.locator("#show-investigation-chat").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-investigation-view", "chat")
    _assert_composer_healthy(page, "Investigate (no paper) Conversation -> Paper -> Conversation")

    # Upload TeX paper -> opens V3 shell, then verify Paper -> Conversation & Conversation -> Paper -> Conversation.
    page.locator("#show-paper-map").click()
    page.locator("#investigation-file").set_input_files(str(tex_path))
    page.locator("#investigation-setup button[type='submit']").click()
    expect(page.locator("#investigation-v3-shell")).to_be_visible(timeout=15000)
    expect(page.locator("#investigation-v3-shell .inv-outline-title", has_text="COHOMOLOGY").first).to_be_visible()
    inv_title = page.locator("#active-session-title").inner_text().strip()

    page.locator("#show-investigation-chat").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-investigation-view", "chat")
    _assert_composer_healthy(page, "Investigate V3 Paper -> Conversation")
    _assert_paused_composer_typing(page, "Investigate Conversation paused typing", ["Hold ", "COHOMOLOGY ", "bound."])

    page.locator("#show-paper-map").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-investigation-view", "map")
    expect(page.locator("#investigation-v3-shell")).to_be_visible()

    page.locator("#show-investigation-chat").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-investigation-view", "chat")
    _assert_composer_healthy(page, "Investigate V3 Conversation -> Paper -> Conversation")

    # Solve -> Research via New research button.
    page.locator("#new-solve-btn").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "solve")
    expect(page.locator("#solve-session-stage")).to_be_visible()
    expect(page.locator("#composer-input")).to_be_hidden()

    _open_new_research(page)
    _assert_composer_healthy(page, "Solve -> New research")
    _assert_paused_composer_typing(page, "Research composer paused typing", ["Check ", "spectral ", "gap."])

    # Solve -> existing Research session via #session-list .session-item.
    page.locator("#new-solve-btn").click()
    expect(page.locator("#solve-session-stage")).to_be_visible()
    expect(page.locator("#composer-input")).to_be_hidden()

    research_item = page.locator("#session-list .session-item").filter(
        has=page.locator('[data-mode-tag="research"]')
    ).first
    expect(research_item).to_be_visible()
    research_item.click()
    expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "research")
    expect(page.locator("#solve-session-stage")).to_be_hidden()
    _assert_composer_healthy(page, "Solve -> existing Research rail item")

    # Projects -> new session and Projects -> .project-session-link.
    page.locator("#projects-open-btn").click()
    expect(page.locator("#project-overview")).to_be_visible()
    page.locator("#project-create-btn").click()
    page.locator("#project-title-input").fill("H5 Audit Regression Project")
    page.locator("#project-edit-save").click()
    expect(page.locator("#project-new-session")).to_be_visible()
    page.locator("#project-new-session").click()
    expect(page.locator("#project-overview")).to_be_hidden()
    _assert_composer_healthy(page, "Projects -> #project-new-session")

    page.locator("#projects-open-btn").click()
    expect(page.locator("#project-overview")).to_be_visible()
    link = page.locator(".project-session-link").first
    expect(link).to_be_visible()
    link.click()
    expect(page.locator("#project-overview")).to_be_hidden()
    _assert_composer_healthy(page, "Projects -> .project-session-link")
    return inv_title


def _check_solve_paused_typing(page: Page) -> None:
    page.locator("#new-solve-btn").click()
    stage = page.locator("#solve-session-stage")
    expect(stage).to_be_visible()
    stmt = stage.locator('[data-testid="solve-statement-input"]')
    expect(stmt).to_be_visible()
    stmt.click()

    chunks = [r"Compute $\int_0^1 x^2\,dx$", r" with $x \in [0, 1]$", r" and $\lambda > 0$."]
    acc = ""
    for idx, chunk in enumerate(chunks):
        with page.expect_response("**/solve/prefill", timeout=10000) as resp_info:
            page.keyboard.type(chunk, delay=15)
            acc += chunk
            time.sleep(0.45)
        assert resp_info.value.status == 200, f"solve/prefill failed on chunk {idx}: {resp_info.value.status}"
        # Allow any synchronous post-prefill render/keepFocus pass to settle, then verify focus and text.
        page.wait_for_timeout(40)
        state = page.evaluate(
            """() => {
              const active = document.activeElement;
              const inp = document.querySelector('[data-testid="solve-statement-input"]');
              return {
                activeTestId: active ? active.getAttribute('data-testid') : null,
                value: inp ? inp.value : null,
              };
            }"""
        )
        assert state["activeTestId"] == "solve-statement-input", f"Solve focus lost after chunk {idx}: {state}"
        assert state["value"] == acc, f"Solve text mismatch after chunk {idx}: expected {acc!r}, got {state['value']!r}"


def _set_canvas_state(page: Page, want_open: bool) -> None:
    target = "true" if want_open else "false"
    shell = page.locator("#app-shell")
    toggle = page.locator("#canvas-toggle")
    if shell.get_attribute("data-canvas-open") != target:
        expect(toggle).to_be_visible()
        toggle.click()
    expect(shell).to_have_attribute("data-canvas-open", target)


def _measure_investigate_layout(page: Page, width: int, height: int, canvas_label: str) -> None:
    page.set_viewport_size({"width": width, "height": height})
    page.wait_for_timeout(150)
    report: dict[str, Any] = page.evaluate(
        """() => {
          const shell = document.querySelector('#investigation-v3-shell');
          const cols = [...document.querySelectorAll('#investigation-v3-shell .inv-col')];
          const colStats = cols.map((el) => ({
            cls: el.className,
            clientWidth: el.clientWidth,
            scrollWidth: el.scrollWidth,
          }));
          const words = ['COHOMOLOGY', 'RENORMALIZATION', 'DIFFEOMORPHISM'];
          const selectors = [
            '#investigation-v3-shell .inv-outline-title',
            '#investigation-v3-shell .inv-result-title',
            '#investigation-v3-shell .inv-node-statement',
            '#investigation-v3-shell .ui-node-card-title',
            '#investigation-v3-shell .inv-wm-rel-btn',
          ].join(', ');
          const measurements = [];
          for (const el of document.querySelectorAll(selectors)) {
            if (el.offsetParent === null) continue;
            const w = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
            let node;
            while ((node = w.nextNode())) {
              const txt = node.textContent || '';
              for (const word of words) {
                let idx = txt.indexOf(word);
                while (idx !== -1) {
                  const r = document.createRange();
                  r.setStart(node, idx);
                  r.setEnd(node, idx + word.length);
                  const rects = r.getClientRects().length;
                  measurements.push({ cls: el.className, word, rects });
                  idx = txt.indexOf(word, idx + word.length);
                }
              }
            }
          }
          return {
            shellVisible: Boolean(shell && !shell.hidden),
            colCount: cols.length,
            colStats,
            measurements,
          };
        }"""
    )
    tag = f"{width}x{height} canvas={canvas_label}"
    assert report["shellVisible"], f"{tag}: #investigation-v3-shell not visible"
    assert report["colCount"] == 3, f"{tag}: expected 3 .inv-col columns, got {report['colCount']}"
    for col in report["colStats"]:
        assert col["clientWidth"] >= 280, f"{tag}: column narrower than 280px: {col}"
        assert col["scrollWidth"] <= col["clientWidth"] + 1, f"{tag}: horizontal overflow in {col}"
    assert report["measurements"], f"{tag}: expected at least one long technical word measurement"
    broken = [m for m in report["measurements"] if m["rects"] != 1]
    assert not broken, f"{tag}: mid-word line break detected: {broken}"


def _open_investigate_session_from_rail(page: Page, inv_title: str) -> None:
    inv_item: Locator = page.locator("#session-list .session-item").filter(
        has=page.locator('[data-mode-tag="investigate"]')
    )
    if inv_title:
        matching = inv_item.filter(has_text=inv_title)
        if matching.count() > 0:
            inv_item = matching
    expect(inv_item.first).to_be_visible(timeout=10000)
    inv_item.first.click()
    expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "investigate")
    page.locator("#show-paper-map").click()
    _select_theorem_node(page)


def _check_investigate_layout_and_handoffs(page: Page, inv_title: str) -> None:
    _open_investigate_session_from_rail(page, inv_title)
    slot = page.locator("#investigation-v3-shell .inv-node-handoff-slot")
    expect(slot).to_be_visible(timeout=10000)

    canvas_toggle = page.locator("#canvas-toggle")
    has_canvas_toggle = canvas_toggle.count() > 0 and canvas_toggle.is_visible()
    for width, height in [(1280, 900), (1440, 900), (1920, 1000)]:
        if has_canvas_toggle:
            _set_canvas_state(page, False)
            _measure_investigate_layout(page, width, height, "closed")
            _set_canvas_state(page, True)
            _measure_investigate_layout(page, width, height, "open")
        else:
            drawer = page.locator("#canvas-drawer")
            is_open = page.locator("#app-shell").get_attribute("data-canvas-open") == "true"
            assert not is_open or not drawer.is_visible(), "Package 5 hidden canvas toggle left drawer visible"
            _measure_investigate_layout(page, width, height, "compat-hidden")
    if has_canvas_toggle:
        _set_canvas_state(page, False)
    page.set_viewport_size({"width": 1440, "height": 900})

    # Hand-off 1: Derive in Solve.
    derive_btn = slot.locator('button[data-handoff-action="derive_solve"]')
    expect(derive_btn).to_be_visible()
    expect(derive_btn).to_be_enabled()
    derive_btn.click()

    solve_stage = page.locator("#solve-session-stage")
    expect(solve_stage).to_be_visible(timeout=12000)
    solve_input = solve_stage.locator('[data-testid="solve-statement-input"]')
    expect(solve_input).to_be_visible(timeout=10000)
    expect(solve_input).not_to_have_value("")
    solve_val = solve_input.input_value().strip()
    assert solve_val, "Derive in Solve arrived with empty statement"
    assert "DIFFEOMORPHISM" in solve_val or "COHOMOLOGY" in solve_val or "RENORMALIZATION" in solve_val, (
        f"Derive in Solve statement missing paper theorem text: {solve_val!r}"
    )
    assert not INTERNAL_NODE_ID_RE.search(solve_val), f"Internal node id leaked into Solve statement: {solve_val!r}"

    # Switch back to Investigate session in rail, then Hand-off 2: Has this been extended? -> Explore.
    _open_investigate_session_from_rail(page, inv_title)
    slot = page.locator("#investigation-v3-shell .inv-node-handoff-slot")
    expect(slot).to_be_visible(timeout=10000)
    extend_btn = slot.locator('button[data-handoff-action="extend_explore"]')
    expect(extend_btn).to_be_visible()
    expect(extend_btn).to_be_enabled()
    extend_btn.click()

    explore_stage = page.locator("#explore-session-stage")
    expect(explore_stage).to_be_visible(timeout=12000)
    idea_text_el = explore_stage.locator('[data-idea-section="idea-card"] .idea-verbatim-text')
    expect(idea_text_el).to_be_visible(timeout=10000)
    expect(idea_text_el).not_to_have_text("", timeout=10000)
    expect(idea_text_el).not_to_have_text("No idea statement recorded.", timeout=10000)
    explore_val = idea_text_el.inner_text().strip()
    assert explore_val, "Has this been extended? arrived with empty idea text"
    assert "DIFFEOMORPHISM" in explore_val or "COHOMOLOGY" in explore_val or "RENORMALIZATION" in explore_val, (
        f"Explore handoff text missing paper theorem text: {explore_val!r}"
    )
    assert not INTERNAL_NODE_ID_RE.search(explore_val), (
        f"Internal node id leaked into Explore idea text: {explore_val!r}"
    )


def check_h5_audit_regressions(browser: Browser, binary: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="re-search-h5-audit-") as tmp:
        tex_path = Path(tmp) / "audit_cohomology.tex"
        tex_path.write_text(SAMPLE_TEX, encoding="utf-8")

        with open_h5_install(binary) as install:
            ctx, page = open_h5_page(browser, install, width=1440, height=900)
            try:
                inv_title = _check_composer_view_switches(page, tex_path)
                _check_solve_paused_typing(page)
                _check_investigate_layout_and_handoffs(page, inv_title)
                assert_no_runtime_errors(install)
            finally:
                ctx.close()
    print("H5(c) audit-regressions passed (composer height, paused typing focus, 3-col layout/breaks, clean handoffs)")


if __name__ == "__main__":
    import argparse
    from playwright.sync_api import sync_playwright

    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--binary", type=Path, default=Path("target/debug/re-search"))
    cli.add_argument("--chromium", default=None)
    args = cli.parse_args()
    with sync_playwright() as p:
        launch_kwargs: dict[str, Any] = {}
        if args.chromium:
            launch_kwargs["executable_path"] = args.chromium
        browser = p.chromium.launch(**launch_kwargs)
        try:
            check_h5_audit_regressions(browser, args.binary.resolve())
        finally:
            browser.close()
