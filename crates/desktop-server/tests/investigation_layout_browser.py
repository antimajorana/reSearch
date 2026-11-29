"""Regression suite for Package 1 (#1-7): composer height/focus, canvas/DAG chrome, and Investigate V3 layout."""

import json
from pathlib import Path
import tempfile
import time

from playwright.sync_api import expect
from recovery_example_browser import open_install

SAMPLE_TEX = r"""\documentclass{article}
\begin{document}
\title{Spectral Cohomology Bounds}
\begin{abstract}
Bounds on spectral gaps via reduced cohomology.
\end{abstract}
\section{SPECTRAL COHOMOLOGY GROUPS AND MULTIPLICITY BOUNDS}
\subsection{Reduced COHOMOLOGY Decompositions}
\begin{theorem}[Spectral COHOMOLOGY Bound]\label{thm:spectral}
Every compact $d$-regular expander satisfies $\lambda_2 \le 2\sqrt{d-1}$ by COHOMOLOGY.
\end{theorem}
\begin{proof}
Follows by iterating non-backtracking walk bounds and applying Lemma~\ref{lem:cohom}.
\end{proof}
\section{Cohomological Reduction and Unreferenced Estimates}
\begin{lemma}[Cohomology Vanishing]\label{lem:cohom}
Let $X$ be a finite regular complex; its reduced COHOMOLOGY concentrates in top degree.
\end{lemma}
\begin{proof}
Consider the boundary-coboundary Hodge decomposition on cochains.
\end{proof}
\end{document}
"""


def _assert_composer_healthy(page, label):
    composer = page.locator("#composer-input")
    expect(composer).to_be_visible()
    metrics = composer.evaluate(
        """el => {
            const r = el.getBoundingClientRect();
            const cs = getComputedStyle(el);
            return { height: r.height, width: r.width, minHeight: cs.minHeight };
        }"""
    )
    assert metrics["height"] >= 30.0, f"{label}: composer squashed: {metrics}"
    assert metrics["width"] >= 80.0, f"{label}: composer collapsed horizontally: {metrics}"


def _ensure_canvas(page, want_open):
    target = "true" if want_open else "false"
    shell = page.locator("#app-shell")
    if shell.get_attribute("data-canvas-open") != target:
        page.locator("#canvas-toggle").click()
    expect(shell).to_have_attribute("data-canvas-open", target)


def _open_new_research(page):
    more = page.locator("#rail-more-menu")
    if more.get_attribute("open") is None:
        more.locator("summary").first.click()
    page.locator("#new-research-btn").click()
    expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "research")


def _augment_mapview_route(route):
    if route.request.method != "GET":
        route.continue_()
        return
    resp = route.fetch()
    if resp.status != 200:
        route.fulfill(response=resp)
        return
    mv = resp.json()
    nodes = list(mv.get("nodes") or [])
    edges = list(mv.get("edges") or [])
    if not nodes:
        route.fulfill(response=resp)
        return
    sections = [n for n in nodes if n.get("kind") == "section"]
    stmts = [n for n in nodes if n.get("kind") not in ("section", "proof")]
    sec1_id = sections[0]["id"] if sections else "sec-1"
    sec_ids = [s["id"] for s in sections]
    stmt_id = stmts[0]["id"] if stmts else nodes[0]["id"]
    start_order = max((n.get("order") or 0 for n in nodes), default=1) + 1
    while len(sec_ids) < 8 and len(nodes) < 82:
        s_idx = len(sec_ids) + 1
        sid = f"sec-synth-{s_idx}"
        label = f"{s_idx} Spectral Cohomology Applications"
        sec_node = {
            "id": sid, "kind": "section", "label": label, "group": sid, "parent": None,
            "grade": "code", "badges": [{"text": "Code", "icon": "code", "tone": "ok"}],
            "flags": [], "stale": False, "dim": s_idx >= 6, "order": start_order,
            "number": str(s_idx), "number_basis": "explicit", "env_name": "section",
            "title": label, "tex_label": f"sec:synth-{s_idx}", "spans": [],
            "proof_of": None, "proof_tag": None, "head_cites": [], "cites": [],
            "intro_refs": [], "fp": f"fp-s-{s_idx}", "words": 80, "eq_count": 0,
            "read_minutes": 4.0, "confidence": "explicit",
        }
        nodes.append(sec_node)
        sections.append(sec_node)
        sec_ids.append(sid)
        start_order += 1
    idx = 0
    while len(nodes) < 82:
        idx += 1
        sec_pos = idx % len(sec_ids)
        parent_sec = sec_ids[sec_pos]
        nid = f"n-synth-{idx}"
        nodes.append({
            "id": nid, "kind": "lemma", "label": f"Lemma {idx}: COHOMOLOGY Bound",
            "group": parent_sec, "parent": parent_sec, "grade": "code",
            "badges": [{"text": "Code", "icon": "code", "tone": "ok"}],
            "flags": [], "stale": False, "dim": parent_sec in sec_ids[-3:],
            "order": start_order + idx, "number": f"{idx}",
            "number_basis": "explicit", "env_name": "lemma",
            "title": f"Auxiliary COHOMOLOGY Estimate {idx}",
            "tex_label": f"lem:synth-{idx}", "spans": [], "proof_of": None,
            "proof_tag": None, "head_cites": [], "cites": [], "intro_refs": [],
            "fp": f"fp-{idx}", "words": 40, "eq_count": 1, "read_minutes": 1.0,
            "confidence": "explicit",
        })
        edges.append({
            "src": stmt_id, "dst": nid, "kind": "uses", "role": "depends_on",
            "basis": "code", "rule": "tex_ref", "confidence": "explicit", "site": None,
        })
    mv["nodes"] = nodes
    mv["edges"] = edges
    mv["main_result_tags"] = [stmt_id]
    skip_sections = []
    for i, sec in enumerate(sections):
        is_last = i == len(sections) - 1 and len(sections) > 1
        skip_sections.append({
            "section_tag": sec["id"],
            "label": sec.get("label") or sec.get("title") or sec["id"],
            "need": "unreferenced" if is_last else "statement",
            "reason": "Not referenced by main result" if is_last else "Contains main result",
            "read_minutes": 119.0 if is_last else 29.0,
            "dim": is_last,
        })
    mv["skip_plan"] = {
        "empty": False, "main_result_tags": [stmt_id], "basis": "code",
        "basis_text": "Explicit dependency graph",
        "statement_closure": [stmt_id], "proof_closure": [],
        "statement_minutes": 58.0, "proof_minutes": 58.0,
        "unreferenced_minutes": 119.0, "total_minutes": 235.0,
        "sections": skip_sections,
        "summary_line": "Main statements: 58 min · Full proofs: 58 min · Unreferenced: 119 min",
    }
    mv["tasks"] = [{
        "request_seq": 1, "task": "orient", "tags": [],
        "source_id": mv.get("source_id") or "src-1",
        "skeleton_seq": mv.get("skeleton_seq") or 1,
        "stored_status": "partial", "run_state": "paused",
        "run_state_label": "Paused", "run_state_action": "continue",
        "model_calls": {"cap": 8, "used": 2, "remaining": 6},
        "saved_items": 1, "saved_edges": 0, "rejected_items": 0,
        "unresolved_rejected_items": 0, "rejected_edges": 0,
    }]
    mv["orient_call_cap"] = 8
    headers = dict(resp.headers)
    headers.pop("content-length", None)
    route.fulfill(status=200, headers=headers, body=json.dumps(mv))


def _check_layout_at_viewport(page, width, height, canvas_open):
    page.set_viewport_size({"width": width, "height": height})
    _ensure_canvas(page, canvas_open)
    page.wait_for_timeout(150)
    report = page.evaluate(
        """() => {
            const cols = [...document.querySelectorAll('#investigation-v3-shell .inv-col')];
            const colStats = cols.map((el) => ({
                cls: el.className,
                clientWidth: el.clientWidth,
                scrollWidth: el.scrollWidth,
            }));
            const actionBtns = [...document.querySelectorAll('#investigation-v3-shell .inv-node-action-btn')];
            const tallBtns = actionBtns
                .map((b) => ({ text: b.textContent.trim(), h: b.getBoundingClientRect().height }))
                .filter((x) => x.h >= 40);

            const singleWordRects = (sel) => {
                const res = [];
                for (const el of document.querySelectorAll(sel)) {
                    if (!(el.textContent || '').includes('COHOMOLOGY')) continue;
                    const w = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
                    let n;
                    while ((n = w.nextNode())) {
                        const i = n.textContent.indexOf('COHOMOLOGY');
                        if (i !== -1) {
                            const r = document.createRange();
                            r.setStart(n, i); r.setEnd(n, i + 10);
                            res.push(r.getClientRects().length);
                            break;
                        }
                    }
                }
                return res;
            };
            const cohomAllRects = singleWordRects('#investigation-v3-shell .inv-outline-title, #investigation-v3-shell .inv-node-statement, #investigation-v3-shell .ui-node-card-title, #investigation-v3-shell .inv-wm-rel-btn');
            const outlineStacked = [];
            for (const item of document.querySelectorAll('#investigation-v3-shell .inv-outline-item')) {
                const row = item.querySelector(':scope > .inv-outline-row');
                const sub = item.querySelector(':scope > .inv-outline-list');
                const btn = row ? row.querySelector('.inv-outline-btn') : null;
                if (row && sub && sub.offsetParent !== null) {
                    const rr = row.getBoundingClientRect(), sr = sub.getBoundingClientRect();
                    const br = btn ? btn.getBoundingClientRect() : null;
                    outlineStacked.push({
                        verticalOk: sr.top >= rr.bottom - 1,
                        btnRatio: br && rr.width > 0 ? br.width / rr.width : 0,
                        btnBg: btn ? getComputedStyle(btn).backgroundColor : '',
                    });
                }
            }
            const relCols = [...document.querySelectorAll('#investigation-v3-shell .inv-wm-rel-col')]
                .filter((el) => el.offsetParent !== null)
                .map((el) => ({ clientWidth: el.clientWidth, scrollWidth: el.scrollWidth }));

            const centerCol = document.querySelector('#investigation-v3-shell .inv-col--center');
            const rightCol = document.querySelector('#investigation-v3-shell .inv-col--node');
            const continueBtn = document.querySelector('#investigation-v3-shell [data-run-action="continue"]');
            const notesHdr = document.querySelector('#investigation-v3-shell .inv-v10-notes-header');
            const symInput = document.querySelector('#investigation-v3-shell .inv-symbol-input');
            const notesForm = document.querySelector('#investigation-v3-shell .inv-v10-notes-form');
            const notesInput = document.querySelector('#investigation-v3-shell .inv-v10-notes-input');
            const skipTimes = document.querySelector('#investigation-v3-shell .inv-skip-times');

            const box = (el) => el ? el.getBoundingClientRect().toJSON() : null;
            const overlap = (a, b) => Boolean(a && b && a.left < b.right - 0.5 && a.right > b.left + 0.5 && a.top < b.bottom - 0.5 && a.bottom > b.top + 0.5);
            const cRect = box(centerCol);
            const rRect = box(rightCol);
            const contRect = box(continueBtn);
            const hdrRect = box(notesHdr);
            const symRect = box(symInput);
            const formRect = box(notesForm);
            const niRect = box(notesInput);

            return {
                colCount: cols.length,
                colStats,
                tallBtns,
                cohomAllRects,
                outlineStacked,
                relCols,
                hasContinue: Boolean(continueBtn),
                continueFitsCenter: Boolean(contRect && cRect && contRect.left >= cRect.left - 1 && contRect.right <= cRect.right + 1),
                continueOverlapsNotes: overlap(contRect, hdrRect),
                hasSymInput: Boolean(symInput),
                symFitsCenter: Boolean(symRect && cRect && symRect.left >= cRect.left - 1 && symRect.right <= cRect.right + 1),
                hasNotesInput: Boolean(notesInput && notesForm),
                notesFillRatio: (niRect && formRect && formRect.width > 0) ? (niRect.width / formRect.width) : 0,
                notesFitsRight: Boolean(niRect && rRect && niRect.right <= rRect.right + 1),
                skipTimesText: skipTimes ? skipTimes.textContent.replace(/\\s+/g, ' ').trim() : null,
            };
        }"""
    )
    tag = f"{width}x{height} canvas={canvas_open}"
    assert report["colCount"] == 3, f"{tag}: expected 3 .inv-col columns: {report}"
    for col in report["colStats"]:
        assert col["clientWidth"] >= 280, f"{tag}: column narrower than 280px: {col}"
        assert col["scrollWidth"] <= col["clientWidth"] + 1, f"{tag}: horizontal overflow in {col}"
    assert not report["tallBtns"], f"{tag}: action buttons wrapped vertically: {report['tallBtns']}"
    assert report["cohomAllRects"] and all(r == 1 for r in report["cohomAllRects"]), f"{tag}: COHOMOLOGY wrapped mid-word: {report}"
    assert report["outlineStacked"] and all(o["verticalOk"] and o["btnRatio"] >= 0.7 and o["btnBg"] != "rgb(240, 240, 240)" for o in report["outlineStacked"]), (
        f"{tag}: outline subsection layout broken: {report['outlineStacked']}"
    )
    for rc in report["relCols"]:
        assert rc["clientWidth"] >= 160 and rc["scrollWidth"] <= rc["clientWidth"] + 1, f"{tag}: focus rel col crushed: {rc}"
    assert report["hasContinue"] and report["continueFitsCenter"], f"{tag}: Continue overflowed center col: {report}"
    assert not report["continueOverlapsNotes"], f"{tag}: Continue overlaps Notes header: {report}"
    assert report["hasSymInput"] and report["symFitsCenter"], f"{tag}: Symbol input overflowed center col: {report}"
    assert report["hasNotesInput"] and report["notesFillRatio"] >= 0.9 and report["notesFitsRight"], (
        f"{tag}: Notes textarea did not fill right col cleanly: {report}"
    )
    assert report["skipTimesText"] == "Main statements: 58 min · Full proofs: 58 min · Unreferenced: 119 min", (
        f"{tag}: Unexpected skip-times text: {report['skipTimesText']!r}"
    )


def _assert_whole_graph_geometry(page, width, height, canvas_open=False):
    page.set_viewport_size({"width": width, "height": height})
    _ensure_canvas(page, canvas_open)
    page.wait_for_timeout(150)
    res = page.evaluate(
        """() => {
            const shell = document.querySelector('#investigation-v3-shell');
            const banner = document.querySelector('#investigation-v3-shell .inv-quality-line');
            const center = document.querySelector('#investigation-v3-shell .inv-col--center');
            const nodeCol = document.querySelector('#investigation-v3-shell .inv-col--node');
            const resultsList = document.querySelector('#investigation-v3-shell .inv-results-list');
            const vp = document.querySelector('.inv-wm-root[data-mode="whole"] .gv-viewport');
            const stage = document.querySelector('.inv-wm-root[data-mode="whole"] .gv-svg g.gv-stage');
            const cols = [...document.querySelectorAll('#investigation-v3-shell .inv-col')].map((c) => ({ w: c.clientWidth, sw: c.scrollWidth }));
            if (!shell || !banner || !center || !nodeCol || !vp || !stage) return { ok: false, reason: 'missing elements' };
            const tr = stage.getAttribute('transform') || '';
            const m = /scale\\(([^,\\s)]+)/.exec(tr);
            const scale = m ? parseFloat(m[1]) : 0;
            const br = banner.getBoundingClientRect(), cr = center.getBoundingClientRect();
            const nr = nodeCol.getBoundingClientRect(), vr = vp.getBoundingClientRect(), sr = stage.getBoundingClientRect();
            const rr = resultsList ? resultsList.getBoundingClientRect() : null;
            const intersects = sr.width > 0 && sr.height > 0 && sr.right > vr.left && sr.left < vr.right && sr.bottom > vr.top && sr.top < vr.bottom;
            return {
                ok: true, cols, vpWidth: vp.clientWidth, shellWidth: shell.clientWidth,
                bannerBottom: br.bottom, centerTop: cr.top, centerBottom: cr.bottom,
                nodeTop: nr.top, resultsHeight: rr ? rr.height : 0, scale, intersects, transform: tr,
            };
        }"""
    )
    tag = f"{width}x{height} whole canvas={canvas_open}"
    assert res["ok"], f"{tag} missing DOM: {res}"
    assert all(c["w"] >= 280 and c["sw"] <= c["w"] + 1 for c in res["cols"]), f"{tag} .inv-col issue: {res}"
    assert res["vpWidth"] >= 0.8 * res["shellWidth"], f"{tag} viewport not full width: {res}"
    assert res["bannerBottom"] <= res["centerTop"] + 1, f"{tag} banner overlaps whole graph: {res}"
    assert res["resultsHeight"] <= 440, f"{tag} results list bloated whole mode height: {res}"
    assert res["scale"] > 0.08, f"{tag} whole-graph zoom unreadable: {res}"
    assert res["intersects"], f"{tag} whole-graph stage outside viewport: {res}"


def check_investigation_layout(browser, binary):
    with tempfile.TemporaryDirectory(prefix="re-search-pkg1-layout-") as temp:
        root = Path(temp)
        paper_dir = root / "paper"
        paper_dir.mkdir()
        tex_path = paper_dir / "cohomology_bounds.tex"
        tex_path.write_text(SAMPLE_TEX, encoding="utf-8")

        with open_install(browser, binary, root) as page:
            page_errors = []
            page.on("pageerror", lambda err: page_errors.append(str(err)))
            page.set_viewport_size({"width": 1440, "height": 900})
            expect(page.locator("#welcome-banner, #composer-input").first).to_be_visible()

            # #7 Boot in Research -> Canvas auto-opens; switch to Investigate -> Canvas auto-closes & #tab-dag hidden.
            _open_new_research(page)
            _assert_composer_healthy(page, "new research session")
            expect(page.locator("#session-list .session-item").first).to_be_visible()
            page.reload()
            expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "research")
            expect(page.locator("#app-shell")).to_have_attribute("data-canvas-open", "true")

            page.locator("#new-investigation-btn").click()
            expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "investigate")
            expect(page.locator("#app-shell")).to_have_attribute("data-canvas-open", "false")
            expect(page.locator("#tab-dag")).to_be_hidden()

            # #1 + #2 Paper (map) -> Conversation tab switch + paused typing.
            expect(page.locator("#composer-input")).to_be_hidden()
            page.locator("#show-investigation-chat").click()
            expect(page.locator("#app-shell")).to_have_attribute("data-investigation-view", "chat")
            _assert_composer_healthy(page, "Paper->Conversation switch")
            page.locator("#composer-input").click()
            typed = "a1b2c3"
            prefix = ""
            for ch in typed:
                page.keyboard.type(ch)
                prefix += ch
                time.sleep(0.6)
                state = page.evaluate(
                    """() => {
                        const el = document.getElementById('composer-input');
                        return {
                            activeId: document.activeElement?.id || '',
                            val: el ? el.value : '',
                            h: el ? el.getBoundingClientRect().height : 0,
                        };
                    }"""
                )
                assert state["activeId"] == "composer-input", f"Focus lost after {prefix!r}: {state}"
                assert state["val"] == prefix, f"Input corrupted after {prefix!r}: {state}"
                assert state["h"] >= 30.0, f"Height squashed after {prefix!r}: {state}"

            # #1 View-switch height checks: Inv(map)->New research, Projects->session, Solve->Research.
            page.locator("#show-paper-map").click()
            expect(page.locator("#composer-input")).to_be_hidden()
            _open_new_research(page)
            _assert_composer_healthy(page, "Investigate(map)->New research")

            page.locator("#projects-open-btn").click()
            expect(page.locator("#project-overview")).to_be_visible()
            page.locator("#project-create-btn").click()
            page.locator("#project-title-input").fill("Pkg1 Layout Check")
            page.locator("#project-edit-save").click()
            expect(page.locator("#project-new-session")).to_be_visible()
            page.locator("#project-new-session").click()
            expect(page.locator("#project-overview")).to_be_hidden()
            _assert_composer_healthy(page, "Projects->new session")

            page.locator("#projects-open-btn").click()
            page.locator(".project-session-link").first.click()
            expect(page.locator("#project-overview")).to_be_hidden()
            _assert_composer_healthy(page, "Projects->session link")

            page.locator("#new-solve-btn").click()
            expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "solve")
            expect(page.locator("#solve-session-stage")).to_be_visible()
            expect(page.locator("#solve-session-stage button", has_text="Run").first).to_be_visible()
            expect(page.locator("#composer-input")).to_be_hidden()
            _open_new_research(page)
            _assert_composer_healthy(page, "Solve->Research")

            # #1 Multi-line composer height survives hidden -> visible cycle; #2 rapid Solve->Research race.
            page.locator("#composer-input").fill("line1\nline2\nline3")
            multi_h = page.locator("#composer-input").evaluate("el => el.getBoundingClientRect().height")
            assert multi_h > 60.0, f"Expected multi-line composer height > 60px, got {multi_h}"
            page.locator("#new-solve-btn").click()
            time.sleep(0.03)
            _open_new_research(page)
            page.wait_for_timeout(300)
            expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "research")
            expect(page.locator("#solve-session-stage")).to_be_hidden()
            _assert_composer_healthy(page, "Rapid Solve->Research race")

            # #7 Reload on Investigate keeps Canvas closed; manual toggle sticks across Investigate switches.
            page.locator("#new-investigation-btn").click()
            expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "investigate")
            expect(page.locator("#app-shell")).to_have_attribute("data-canvas-open", "false")
            page.reload()
            expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "investigate")
            expect(page.locator("#app-shell")).to_have_attribute("data-canvas-open", "false")
            expect(page.locator("#tab-dag")).to_be_hidden()

            _ensure_canvas(page, True)
            expect(page.locator("#tab-dag")).to_be_hidden()
            expect(page.locator("#tab-latex")).to_be_visible()
            page.locator("#new-investigation-btn").click()
            expect(page.locator("#app-shell")).to_have_attribute("data-session-mode", "investigate")
            expect(page.locator("#app-shell")).to_have_attribute("data-canvas-open", "true")
            expect(page.locator("#tab-dag")).to_be_hidden()
            _ensure_canvas(page, False)

            # #3, #4, #5, #6 Upload TeX paper with augmented 82-node mapview.
            page.route("**/investigation/mapview", _augment_mapview_route)
            page.locator("#investigation-file").set_input_files(str(tex_path))
            page.locator("#investigation-setup button[type='submit']").click()
            expect(page.locator("#investigation-v3-shell")).to_be_visible(timeout=15000)
            expect(page.locator("#investigation-v3-shell .inv-outline-title", has_text="COHOMOLOGY").first).to_be_visible()

            # #2 Direct V3 Paper -> Conversation tab switch from empty composer + paused typing.
            page.locator("#show-investigation-chat").click()
            expect(page.locator("#app-shell")).to_have_attribute("data-investigation-view", "chat")
            _assert_composer_healthy(page, "Direct V3 Paper->Conversation")
            page.locator("#composer-input").click()
            empty_typed = ""
            for ch in "xy":
                page.keyboard.type(ch)
                empty_typed += ch
                time.sleep(0.6)
                assert page.locator("#composer-input").input_value() == empty_typed
                assert page.evaluate("document.activeElement?.id") == "composer-input"
                _assert_composer_healthy(page, f"Direct V3 Paper->Conversation paused {empty_typed!r}")
            page.locator("#composer-input").fill("")
            page.locator("#show-paper-map").click()
            expect(page.locator("#investigation-v3-shell")).to_be_visible()

            for w, h, canvas_open in [
                (1280, 900, False), (1280, 900, True),
                (1440, 900, False), (1440, 900, True),
                (1920, 1000, False), (1920, 1000, True),
            ]:
                _check_layout_at_viewport(page, w, h, canvas_open)
            wide_btn = page.locator("#canvas-wide-btn")
            if wide_btn.count() and wide_btn.is_visible():
                page.set_viewport_size({"width": 1440, "height": 900})
                _ensure_canvas(page, True)
                wide_btn.click()
                page.wait_for_timeout(120)
                _check_layout_at_viewport(page, 1440, 900, True)
                wide_btn.click()
                _ensure_canvas(page, False)

            # #4 Whole paper graph across 1280/1440/1920 (Canvas Closed & Open) + Paper->Chat->Paper roundtrip.
            _ensure_canvas(page, False)
            page.locator("#investigation-v3-shell .inv-node-action-btn", has_text="Whole paper graph").click()
            expect(page.locator('.inv-wm-root[data-mode="whole"] .gv-svg g.gv-stage[transform]')).to_be_visible()
            for w, h, canvas_open in [
                (1280, 900, False), (1280, 900, True),
                (1440, 900, False), (1440, 900, True),
                (1920, 1000, False), (1920, 1000, True),
            ]:
                _assert_whole_graph_geometry(page, w, h, canvas_open)
            page.locator("#show-investigation-chat").click()
            _assert_composer_healthy(page, "Whole graph Paper->Conversation")
            page.locator("#show-paper-map").click()
            expect(page.locator('.inv-wm-root[data-mode="whole"] .gv-svg g.gv-stage[transform]')).to_be_visible()
            _assert_whole_graph_geometry(page, 1440, 900, False)

            # #2 V3 'ask' action seeds follow-up composer below the paper map, focuses it, and keeps height >= 30px.
            page.set_viewport_size({"width": 1440, "height": 900})
            page.locator("#investigation-v3-shell .inv-node-action-btn", has_text="Focused argument").click()
            expect(page.locator('#investigation-v3-shell .inv-node-action-btn[data-action="ask"]').first).to_be_visible()
            page.locator('#investigation-v3-shell .inv-node-action-btn[data-action="ask"]').first.click()
            _assert_composer_healthy(page, "V3 ask action")
            ask_state = page.evaluate(
                """() => ({
                    activeId: document.activeElement?.id || '',
                    val: document.getElementById('composer-input')?.value || '',
                })"""
            )
            assert ask_state["activeId"] == "composer-input", f"Ask action lost focus: {ask_state}"
            assert ask_state["val"].startswith("Regarding "), f"Ask action did not seed text: {ask_state}"
            time.sleep(0.6)
            page.keyboard.type(" why does this hold?")
            time.sleep(0.6)
            final_val = page.locator("#composer-input").input_value()
            assert final_val.startswith("Regarding ") and final_val.endswith("why does this hold?"), final_val
            _assert_composer_healthy(page, "V3 ask action after paused typing")

            page.locator("#show-investigation-chat").click()
            expect(page.locator("#app-shell")).to_have_attribute("data-investigation-view", "chat")
            _assert_composer_healthy(page, "V3 Paper->Conversation switch")
            before_chat = page.locator("#composer-input").input_value()
            page.locator("#composer-input").click()
            page.locator("#composer-input").press("End")
            time.sleep(0.6)
            page.keyboard.type(" step2")
            time.sleep(0.6)
            chat_val = page.locator("#composer-input").input_value()
            assert chat_val == before_chat + " step2" and page.evaluate("document.activeElement?.id") == "composer-input", chat_val
            _assert_composer_healthy(page, "V3 Paper->Conversation paused typing")

            assert not page_errors, f"Unexpected pageerror(s): {page_errors}"
            print("Package 1 layout, Whole paper graph, Canvas/DAG chrome, and composer tests passed")
