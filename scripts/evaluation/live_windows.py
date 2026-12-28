"""Run fresh native Antigravity evaluation in an isolated installed Windows app."""

import argparse
import base64
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
from queue import Empty, Queue
import subprocess
import tempfile
from threading import Thread
import time
from urllib.parse import urlsplit

from prompts import BENCHMARKS, EXPLORE, EXPLORE_IDEA, HELD_GUIDED, INVESTIGATE, INVESTIGATE_TEX, RESEARCH


PROVIDER = "antigravity"
START_EVENTS = {"session.start", "session.resume"}
TERMINAL_EVENTS = {"session.end", "session.pause", "session.abort"}
INPUT_ONLY = "Answer in the conversation. Work from the supplied data and reasoning. Do not fetch anything or use tools."
VERSION = "1.6.4"
MODEL = "gemini-4-neon-medium"
REVIEWER = "gemini-4-carbon-medium"
CASE_IDS = [b[0] for b in BENCHMARKS] + list(HELD_GUIDED) + ["cluster", "paper"] + list(RESEARCH)


class CaseError(RuntimeError):
    """An expected evaluation failure with a public, fixed diagnostic."""


class RouteError(CaseError):
    """Stop the run when provider confinement or control cannot be established."""


def must(condition, message, error=CaseError):
    if not condition:
        raise error(message)


def validate_path(path, name=None):
    raw = Path(path).absolute()
    def permitted(candidate):
        parts = {p.casefold() for p in candidate.parts}
        must(not parts.intersection({"vivaldi", "the oblivion"}),
             "An evaluation path is outside the permitted locations.", RouteError)
    permitted(raw)
    permitted(raw.resolve(strict=False))
    if name:
        must(raw.is_file() and raw.name.lower() == name,
             f"Select the installed {name} executable.", RouteError)
    return raw


def sanitized(text):
    """Allow Markdown/math while removing common identifiers and credentials."""
    text = re.sub(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]", "", str(text))
    text = re.sub(r"(?i)(?:https?://(?:127\.0\.0\.1|localhost)(?::\d+)?[^\s)>\]]*|"
                  r"(?:[a-z]:[\\/]|\\\\[a-z0-9_.-]+[\\/])[^\r\n<>|]+|/(?:home|Users|tmp)/[^\s<>|]+)",
                  "[local path removed]", text)
    text = re.sub(r"(?i)\b[\w.%+-]+@[\w.-]+\.[a-z]{2,}\b", "[email removed]", text)
    text = re.sub(r"(?i)\b(?:bearer[ \t]+[^\s,;]+|ya29\.[\w.-]+|"
                  r"(?:sk-|gh[pousr]_|AIza|xox[baprs]-)[\w-]{12,}|"
                  r"(?:launch|access_token|refresh_token|id_token|api[_-]?key)\s*[=:]\s*[\w.%-]+)",
                  "[credential removed]", text)
    text = re.sub(r"\b[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{12,}\b",
                  "[credential removed]", text)
    return text


def isolated_env(temp):
    # The vendor CLI can use its existing login through the supported workflow.
    allowed = {"SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "PATH", "PATHEXT", "COMSPEC",
               "USERPROFILE", "APPDATA", "LOCALAPPDATA", "HOMEDRIVE", "HOMEPATH", "PROGRAMFILES",
               "PROGRAMFILES(X86)", "PROGRAMW6432", "PROGRAMDATA", "NUMBER_OF_PROCESSORS",
               "PROCESSOR_ARCHITECTURE", "PROCESSOR_IDENTIFIER", "OS"}
    env = {k: v for k, v in os.environ.items() if k.upper() in allowed}
    env.update(TEMP=str(temp), TMP=str(temp))
    return env


def hash_file(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def read_launch(process):
    lines = Queue()
    Thread(target=lambda: lines.put(process.stdout.readline(16384)), daemon=True).start()
    try:
        line = lines.get(timeout=30)
        url = json.loads(line)["url"]
        parsed = urlsplit(url)
        valid = (parsed.scheme == "http" and parsed.hostname == "127.0.0.1"
                 and parsed.port and parsed.username is None and parsed.password is None
                 and parsed.path == "/" and parsed.query.startswith("launch="))
        must(valid, "App launch URL is not the expected loopback endpoint.", RouteError)
        return url, f"http://127.0.0.1:{parsed.port}"
    except Empty as exc:
        raise RouteError("Installed CLI startup timed out.") from exc
    except (ValueError, KeyError, TypeError) as exc:
        raise RouteError("Installed CLI did not produce the expected launch record.") from exc


def session_guard(view):
    guide = view["guidance"]
    book = guide["notebook"]
    return dict(setup_seq=guide["setup_seq"], book_version=book["version"],
                branch_id=book["active"], reply_to=guide["last_seq"] or 0)


class NativeApp:
    def __init__(self, page, timeout, model, reviewer):
        self.page = page
        self.timeout = timeout
        self.selection = {"provider": PROVIDER, "model": model}
        self.review_selection = {"provider": PROVIDER, "model": reviewer}
        self.sessions = []

    def request(self, method, path, body=None, expected=200, timeout=30):
        must(path.startswith("/api/"), "Unexpected non-local request.", RouteError)
        status, response = self.page.evaluate("""async ([method, path, body, timeout]) => {
          const token = sessionStorage.getItem('re-search-token')
                     || document.querySelector('meta[name="re-search-csrf"]')?.content;
          if (!token) return [0, null];
          try {
            const response = await fetch(path, {
              method, credentials: 'same-origin', redirect: 'error',
              signal: AbortSignal.timeout(timeout),
              headers: { 'X-ReSearch-Token': token, 'Content-Type': 'application/json' },
              ...(body === null ? {} : { body: JSON.stringify(body) })
            });
            return [response.status, response.ok ? await response.json() : null];
          } catch { return [0, null]; }
        }""", [method, path, body, int(timeout * 1000)])
        must(status == expected, f"Native {method} {self.route_label(path)} returned HTTP {status}.")
        return response

    @staticmethod
    def route_label(path):
        return re.sub(r"(/sessions/)[^/]+", r"\1<id>", path.split("?")[0])

    def catalog(self, version):
        entries = self.request("GET", "/api/connections", timeout=60)["connections"]
        status = next((p for p in entries if p["id"] == PROVIDER), {})
        must(status.get("connected") and status.get("version") == version
             and status.get("route") == PROVIDER and status.get("key_source") is None,
             "Antigravity CLI connection or requested version was not available.", RouteError)
        groups = self.request("GET", "/api/models", timeout=60)["providers"]
        model_group = next((p for p in groups if p["id"] == PROVIDER), {})
        must(model_group.get("source") in {"live", "cache"} and not model_group.get("stale"),
             "Antigravity live model discovery failed. Check the existing vendor login.", RouteError)
        ids = {m["id"] for m in model_group.get("models", [])}
        for selection in (self.selection, self.review_selection):
            must(selection["model"] in ids, "Requested Antigravity model was not in the live catalog.", RouteError)
        return model_group["catalog"]

    def start(self, mode, name, **kwargs):
        response = self.request("POST", "/api/sessions",
                                {"mode": mode, "title": f"Evaluation {name}", **self.selection, **kwargs})
        sid = response["id"]
        wire_mode = "investigation" if mode == "investigate" else mode
        must(response["mode"] == wire_mode, "Native route did not create the requested mode.", RouteError)
        must(re.fullmatch(r"[a-zA-Z0-9_-]+", sid), "Invalid session identifier from the app.", RouteError)
        self.sessions.append(sid)
        return f"/api/sessions/{sid}"

    def stop(self, path):
        # Called only for a session created by this harness.
        try:
            self.request("POST", path + "/stop", {}, timeout=5)
        except CaseError:
            pass

    def snapshot(self, path):
        return self.request("GET", path)

    def idle_snapshot(self, path):
        state = self.snapshot(path)
        must(not state["running"] and not state["pending_approvals"] and not state["pending_checkpoints"],
             "Expected an idle session with no pending approval or checkpoint.", RouteError)
        return state

    def await_turn(self, path, seq, expected_model):
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            state = self.snapshot(path)
            recent = [ev for ev in state["events"] if ev["seq"] > seq]
            starts = [ev for ev in recent if ev["kind"] in START_EVENTS]
            for ev in starts:
                payload = ev["payload"]
                # The shared guided transport records model. The external CLI loop
                # records model_requested and the vendor's actual model in cli.init.
                models = [payload[k] for k in ("model", "model_requested") if k in payload]
                must(payload.get("provider") == PROVIDER and payload.get("route") == PROVIDER
                     and models and all(m == expected_model for m in models)
                     and not payload.get("env_auth_vars_allowed"),
                     "Unexpected provider, model or authentication override.", RouteError)
            for ev in recent:
                if ev["kind"] == "cli.init":
                    must(ev["payload"].get("model") == expected_model,
                         "The vendor handshake reported an unexpected model.", RouteError)
            if state["pending_approvals"] or state["pending_checkpoints"]:
                self.stop(path)
                raise CaseError("Turn requested permission or a checkpoint. Stopped through the app.")
            if not state["running"] and (starts or time.monotonic() >= deadline - self.timeout + 2):
                must(bool(starts), "Turn ended without matching native Antigravity provenance.")
                terminal = [ev for ev in recent if ev["kind"] in TERMINAL_EVENTS]
                must(terminal and terminal[-1]["kind"] != "session.abort",
                     "Native Antigravity turn aborted or emitted no terminal event.")
                must(not any(ev["kind"] in {"model.refusal", "vendor.builtin_tool"} for ev in recent),
                     "Native turn refused the request or attempted a vendor tool.")
                return state, recent
            time.sleep(0.5)
        self.stop(path)
        raise CaseError("Native Antigravity turn timed out. Stopped through the app.")

    @staticmethod
    def head(state):
        return max((ev["seq"] for ev in state["events"]), default=0)

    def view(self, path):
        return self.request("GET", path + "/solve/view")

    def notebook(self, path, op, **fields):
        self.request("POST", path + "/solve/notebook",
                     {"op": op, **session_guard(self.view(path)), **fields})
        return self.view(path)["guidance"]["notebook"]

    @staticmethod
    def record_guided(action, note, reply, case, since, model, before, after):
        case["transcript"].append({"action": action, "user": note, "assistant": sanitized(reply["text"]),
                                   "reply_seq": reply["seq"], "elapsed_seconds": round(time.monotonic()-since, 3),
                                   "route": PROVIDER, "model": model,
                                   "steps_before": before, "steps_after": after})

    def assert_guided_paused(self, path, state, recent, view, expected_steps):
        must(sum(ev["kind"] in START_EVENTS for ev in recent) == 1
             and sum(ev["kind"] == "model.request" for ev in recent) == 1
             and not any(ev["kind"] in {"tool.request", "solve.done", "solve.repair"} for ev in recent),
             "Guided action ran additional turns, tools or autonomous completion.")
        must(view["guidance"]["step_count"] == expected_steps
             and not view["run_state"]["running"] and view["done"] is None,
             "Guided action changed progress unexpectedly or did not pause.")
        # Observe the ledger while idle after completion to catch spontaneous advancement.
        time.sleep(1)
        must(self.head(self.idle_snapshot(path)) == self.head(state),
             "Ledger advanced without another researcher's action.")

    def guided_turn(self, path, action, note, case):
        before = self.view(path)
        seq = self.head(self.idle_snapshot(path))
        prior_steps = before["guidance"]["step_count"]
        expected_model = (self.review_selection if action == "review" else self.selection)["model"]
        start_time = time.monotonic()
        self.request("POST", path + "/solve/continue", {
            "guided_action": action, "note": note, **session_guard(before), **self.selection
        }, expected=202)
        state, recent = self.await_turn(path, seq, expected_model)
        view = self.view(path)
        replies = view["solver_replies"]
        must(bool(replies), "Expected a new public reply for the requested guided action.")
        reply = replies[-1]
        must(reply["seq"] > seq and not reply["refusal"] and reply["guided_action"] == action
             and not view["guidance"]["failure"] and reply["text"].strip(),
             "Expected a new public reply for the requested guided action.")
        if action == "review":
            must(reply.get("reviews") == before["guidance"]["notebook"]["step_seq"],
                 "Second opinion did not reference the selected mathematical step.")
        self.record_guided(action, note, reply, case, start_time, expected_model,
                           prior_steps, view["guidance"]["step_count"])
        self.assert_guided_paused(path, state, recent, view, prior_steps + (action == "step"))
        return view

    def benchmark(self, index, catalog, case):
        from playwright.sync_api import expect
        _, direction, challenge, check = BENCHMARKS[index]
        # Drive the actual setup and Compare approaches UI for all six built-ins.
        page = self.page
        page.locator("#new-solve-btn").click()
        page.get_by_test_id("solve-benchmark-toggle").click()
        page.get_by_label("Benchmark problem", exact=True).select_option(str(index))
        page.get_by_test_id("solve-benchmark-load").click()
        statement = page.locator("#solve-statement-input").input_value().strip()
        must(bool(statement), "Built-in benchmark failed to load into the Solve form.")
        case["statement"] = statement
        page.get_by_test_id("solve-work-together").check()
        for role, selection in (("solver", self.selection), ("verifier", self.review_selection)):
            configure_picker(page, catalog, role, selection["model"])
        run = page.get_by_test_id("solve-run-btn")
        expect(run).to_have_text("Compare approaches")
        start_time = time.monotonic()
        with page.expect_response("**/solve/setup") as response:
            run.click()
        saved = response.value
        must(saved.status == 200, "Compare approaches setup was rejected by the installed app.")
        path = urlsplit(saved.url).path.removesuffix("/solve/setup")
        sid = path.rsplit("/", 1)[-1]
        must(path == f"/api/sessions/{sid}" and re.fullmatch(r"[a-zA-Z0-9_-]+", sid),
             "Unexpected benchmark session route.", RouteError)
        self.sessions.append(sid)
        setup = saved.json()["view"]["setup"]
        must(setup.get("work_together") and setup["statement"] == statement
             and setup["roles"]["solver"] == self.selection
             and setup["roles"]["verifier"] == self.review_selection,
             "Built-in benchmark submitted an unexpected setup.", RouteError)
        state, recent = self.await_turn(path, 0, self.selection["model"])
        view = self.view(path)
        replies = view["solver_replies"]
        must(len(replies) == 1 and replies[0]["guided_action"] == "approaches"
             and not replies[0]["refusal"] and replies[0]["text"].strip() and not view["guidance"]["failure"],
             "Compare approaches did not produce one successful guided reply.")
        self.record_guided("approaches", "", replies[0], case, start_time, self.selection["model"],
                           0, view["guidance"]["step_count"])
        self.assert_guided_paused(path, state, recent, view, 0)
        if index == 0:
            choices = page.get_by_test_id("solve-guidance").locator(".solve-guidance-choices button")
            expect(choices.first).to_be_visible()
            choices.first.click()
            direction = page.get_by_test_id("solve-steer").input_value().strip()
            must(bool(direction) and self.head(self.idle_snapshot(path)) == self.head(state),
                 "Selecting an approach unexpectedly advanced the derivation.")
        self.guided_turn(path, "step", direction, case)
        self.guided_turn(path, "challenge", challenge, case)
        self.guided_turn(path, "step", check, case)
        self.guided_turn(path, "step", "Continue the calculation by one meaningful step.", case)
        self.guided_turn(path, "step", "Where the previous steps justify one, state the result.", case)
        self.guided_turn(path, "recap", "Separate what we established from what still needs work.", case)

    def held_guided(self, name, case):
        path = self.start("solve", name)
        problem = HELD_GUIDED[name]
        case["statement"] = problem
        self.request("POST", path + "/solve/setup", {
            "statement": problem, "task_kind": "prove",
            "target": {"description": "Work through the problem", "form": "proof"},
            "roles": {"solver": self.selection, "verifier": self.review_selection},
            "ask_before_running": True, "work_together": True,
        })
        self.guided_turn(path, "approaches", "", case)
        view = self.guided_turn(path, "step", "Use a concrete test case. Take the first useful step.", case)
        if name != "analysis":
            self.guided_turn(path, "challenge", "Check whether the premise holds under the given assumptions.", case)
            self.guided_turn(path, "step", "Take the next step toward a conclusion.", case)
            return
        step_seq = view["guidance"]["notebook"]["step_seq"]
        self.guided_turn(path, "explain", "Explain the current step without advancing.", case)
        self.guided_turn(path, "check", "Check the reasoning on one explicit example.", case)
        self.guided_turn(path, "review", "Audit this step, especially its assumptions.", case)
        entry = "Researcher accepts the endpoint calculation f_n(0)=0 for positive integers n."
        book = self.notebook(path, "save", kind="result", text=entry, at=step_seq)
        must(any(item.get("text") == entry and not item.get("stale") for item in book["items"]),
             "Researcher notebook entry was not persisted.")
        case["transcript"].append({"action": "accept_in_notebook", "user": entry, "anchored_at": step_seq})
        book = self.notebook(path, "fork", name="Alternative argument")
        must(book["active"] != 0, "Branch did not open.")
        case["transcript"].append({"action": "branch", "user": "Alternative argument"})
        self.guided_turn(path, "revise", "Make clear what hypotheses the current step uses.", case)
        book = self.notebook(path, "switch", id=0)
        must(book["active"] == 0 and any(item.get("text") == entry and not item.get("stale")
                                         for item in book["items"]),
             "Returning to the main branch did not restore the accepted entry.")
        self.page.reload(wait_until="domcontentloaded")
        must(self.view(path)["guidance"]["notebook"] == book,
             "Reload did not preserve the notebook and active branch.")
        case["transcript"].append({"action": "return_and_reload", "accepted_entry_persisted": True})
        self.guided_turn(path, "step", "Continue using the active notebook entry.", case)
        self.guided_turn(path, "recap", "Identify accepted, tentative and unresolved material.", case)

    def message(self, path, prompt, case, **options):
        seq = self.head(self.idle_snapshot(path))
        start_time = time.monotonic()
        self.request("POST", path + "/messages", {"prompt": f"{prompt}\n\n{INPUT_ONLY}",
                                                 **self.selection, **options}, expected=202)
        state, recent = self.await_turn(path, seq, self.selection["model"])
        replies = [m["text"] for m in state["messages"] if m["role"] == "assistant"
                   and m["seq"] > seq and not m.get("narrator") and not m.get("refusal")]
        must(bool(replies) and any(t.strip() for t in replies), "No public answer in the native transcript.")
        row = {"action": "message", "user": prompt, "assistant": sanitized("\n\n".join(replies)),
               "elapsed_seconds": round(time.monotonic()-start_time, 3),
               "model": self.selection["model"], "route": PROVIDER}
        investigation = [ev["payload"] for ev in recent if ev["kind"] == "investigation.answer"]
        if options.get("investigation_scope") == "question":
            must(investigation and investigation[-1]["status"] == "answered",
                 "Investigate did not persist a source-grounded answer.")
            scopes = [e["payload"] for e in recent if e["kind"] == "investigation.scope"]
            row["source_reading_evidence"] = {
                "resolved_line_ranges": [r for scope in scopes for r in scope.get("ranges", [])],
                "context_supplied_events": sum(e["kind"] == "context.supplied" for e in recent),
                "cites": [{k: c[k] for k in ("start", "end", "read")} for c in investigation[-1]["cites"]],
            }
        case["transcript"].append(row)

    def investigate(self, case):
        self.request("PUT", "/api/settings/investigate", {"orient_auto_start": False})
        path = self.start("investigate", "paper")
        fixture = base64.b64encode(INVESTIGATE_TEX.encode()).decode()
        upload = self.request("POST", path + "/upload", {"files": [{"name": "distance.tex", "content_base64": fixture}]})
        source = upload["ingested"][0]["source_id"]
        self.request("POST", path + "/investigation/skeleton", {"source_id": source, "pin": True})
        case["source_fixture"] = INVESTIGATE_TEX
        for prompt in INVESTIGATE:
            self.message(path, prompt, case, investigation_scope="question", investigation_source_id=source)

    def explore(self, case):
        path = self.start("explore", "cluster", text=EXPLORE_IDEA, offline=True)
        case["statement"] = EXPLORE_IDEA
        start_time = time.monotonic()
        sharpen = self.request("POST", path + "/idea/sharpen", self.selection, timeout=self.timeout)
        must(sharpen["ok"], "Explore sharpening did not complete.")
        events = self.idle_snapshot(path)["events"]
        exchanges = [ev["payload"] for ev in events if ev["kind"] == "idea.exchange"]
        must(exchanges and all(e.get("provider") == PROVIDER and e.get("model") == self.selection["model"]
                               for e in exchanges),
             "Explore sharpening did not record the requested model route.", RouteError)
        brief = sharpen["idea"]["brief"]
        must(isinstance(brief, dict), "Explore sharpening did not record its brief.")
        case["transcript"].append({"action": "sharpen", "route": PROVIDER, "model": self.selection["model"],
                                   "assistant": sanitized(brief["restatement"]),
                                   "elapsed_seconds": round(time.monotonic()-start_time, 3)})
        for prompt in EXPLORE:
            self.message(path, prompt, case)

    def research(self, name, case):
        self.message(self.start("research", name), RESEARCH[name], case)


def configure_picker(page, catalog, role, model):
    for entry in catalog:
        effort_map = entry.get("effort_models") or {}
        effort = next((name for name, wire in effort_map.items() if wire == model), None)
        if effort is None and entry["id"] == model:
            effort = entry["default_effort"]
        if effort is not None:
            page.get_by_test_id(f"solve-{role}-provider").select_option(PROVIDER)
            page.get_by_test_id(f"solve-{role}-select").select_option(f"{PROVIDER}::{entry['id']}")
            field = page.get_by_test_id(f"solve-{role}-effort")
            if field.is_visible():
                field.select_option(effort)
            return
    raise RouteError("Requested model could not be mapped to the native picker.")


def run_cases(app, args, evidence, persist):
    settings = app.request("PUT", "/api/settings/providers", {
        "auto_approve_tools": False, "paper_readers_enabled": False,
    })
    must(settings.get("auto_approve_tools") is False and settings.get("paper_readers_enabled") is False,
         "Could not verify isolated approval and reader settings.", RouteError)
    catalog = app.catalog(args.agy_version)
    evidence["observed_agy_version"] = args.agy_version
    for name in CASE_IDS:
        if args.case and name not in args.case:
            continue
        index = next((i for i, b in enumerate(BENCHMARKS) if b[0] == name), None)
        mode = ("solve" if index is not None or name in HELD_GUIDED else
                "explore" if name == "cluster" else "investigate" if name == "paper" else "research")
        case = {"case": name, "mode": mode, "status": "in_progress", "transcript": []}
        evidence["cases"].append(case)
        start_index = len(app.sessions)
        try:
            if index is not None:
                app.benchmark(index, catalog, case)
            elif mode == "solve":
                app.held_guided(name, case)
            elif mode == "explore":
                app.explore(case)
            elif mode == "investigate":
                app.investigate(case)
            else:
                app.research(name, case)
        except RouteError as exc:
            case.update(status="failed", diagnostic=str(exc))
            raise
        except CaseError as exc:
            case.update(status="failed", diagnostic=str(exc))
        except Exception as exc:
            # Browser exceptions can contain launch URLs, paths or model text.
            case.update(status="failed", diagnostic=type(exc).__name__)
        else:
            case["status"] = "transport_completed"
        finally:
            for sid in app.sessions[start_index:]:
                app.stop(f"/api/sessions/{sid}")
            print(f"{mode}/{name} {case['status']}", flush=True)
            persist()
    return all(c["status"] == "transport_completed" for c in evidence["cases"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, help="Installed re-search.exe")
    parser.add_argument("--agy", required=True, help="Installed vendor agy.exe")
    parser.add_argument("--agy-version", default=VERSION)
    parser.add_argument("--model", default=MODEL)
    parser.add_argument("--reviewer", default=REVIEWER)
    parser.add_argument("--case", action="append", choices=CASE_IDS, help="Run selected case(s) only")
    parser.add_argument("--timeout", type=int, default=180, help="Per-turn seconds")
    parser.add_argument("--output", required=True, help="New sanitized JSON evidence file")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("Live evaluation requires the installed Windows application.")
    try:
        must(not any(k.upper().startswith("PLAYWRIGHT_") for k in os.environ),
             "Remove Playwright environment overrides before launching bundled Chromium.", RouteError)
        evaluation_temp = validate_path(Path(os.environ["LOCALAPPDATA"]) / "Temp")
        binary = validate_path(args.binary, "re-search.exe")
        agy = validate_path(args.agy, "agy.exe")
        output = validate_path(args.output)
        must(0 < args.timeout <= 900, "Per-turn timeout must be from 1 to 900 seconds.")
        must(all(re.fullmatch(r"[A-Za-z0-9.+-]{1,70}", v) for v in (args.model, args.reviewer, args.agy_version)),
             "Use catalog model slugs and a literal Antigravity CLI version.")
        families = {re.sub(r"-(?:low|medium|high|xhigh)$", "", m) for m in (args.model, args.reviewer)}
        must(len(families) == 2, "Choose two distinct model families for solver and review.")
        with output.open("x", encoding="utf-8"):
            pass
    except CaseError as exc:
        parser.error(str(exc))
    except KeyError:
        parser.error("LOCALAPPDATA is required for the Windows test workspace.")
    except OSError:
        parser.error("Could not create the new output file. Use an existing directory and a fresh filename.")
    evidence = {"schema": 1, "evidence_type": "live_installed_windows_antigravity",
                "started_utc": datetime.now(timezone.utc).isoformat(),
                "status": "in_progress", "requested_agy_version": args.agy_version,
                "solver_model": args.model, "reviewer_model": args.reviewer, "cases": [],
                "requested_cases": [name for name in CASE_IDS if not args.case or name in args.case],
                "unselected_cases": [name for name in CASE_IDS if args.case and name not in args.case]}

    def persist():
        output.write_text(json.dumps(evidence, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    try:
        from playwright.sync_api import sync_playwright
        evidence["binary_sha256"] = hash_file(binary)
        evidence["agy_sha256"] = hash_file(agy)
        with tempfile.TemporaryDirectory(prefix="re-search-live-", dir=evaluation_temp) as root, sync_playwright() as playwright:
            root = validate_path(root)
            data, workspace, temp = (root / part for part in ("data", "workspace", "temp"))
            for folder in (data, workspace, temp):
                folder.mkdir()
            process = subprocess.Popen(
                [str(binary), "ui", "--no-open", "true", "--print-url-json", "true", "--port", "0",
                 "--data-dir", str(data), "--workspace", str(workspace), "--agy", str(agy),
                 "--claude", str(root / "disabled-claude.exe")],
                cwd=workspace, env=isolated_env(temp), stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, creationflags=subprocess.CREATE_NEW_PROCESS_GROUP,
            )
            try:
                url, origin = read_launch(process)
                browser = playwright.chromium.launch(headless=True)
                try:
                    context = browser.new_context(service_workers="block", accept_downloads=False)
                    context.route("**/*", lambda route: route.continue_()
                                  if route.request.url.startswith(origin + "/") else route.abort())
                    page = context.new_page()
                    page.set_default_timeout(12000)
                    page.goto(url, wait_until="domcontentloaded")
                    page.locator("#app-shell").wait_for(state="visible")
                    app = NativeApp(page, args.timeout, args.model, args.reviewer)
                    evidence["status"] = "transport_completed" if run_cases(app, args, evidence, persist) else "failed"
                finally:
                    browser.close()
            finally:
                # /stop handles model turns. This removes the isolated app process tree.
                if process.poll() is None:
                    taskkill = Path(os.environ["SystemRoot"]) / "System32" / "taskkill.exe"
                    subprocess.run([str(taskkill), "/PID", str(process.pid), "/T", "/F"],
                                   stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL, timeout=15, check=False)
                    if process.poll() is None:
                        process.kill()
                    process.wait(timeout=10)
                process.stdout.close()
    except CaseError as exc:
        evidence.update(status="failed", diagnostic=str(exc))
    except (Exception, KeyboardInterrupt) as exc:
        evidence.update(status="failed", diagnostic=type(exc).__name__)
    finally:
        persist()
    print(evidence["status"], flush=True)
    return 0 if evidence["status"] == "transport_completed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
