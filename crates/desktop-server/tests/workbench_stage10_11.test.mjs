import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(__dirname, '..');
const assetsDir = path.join(crateRoot, 'assets');

function assertNoXss(html) {
  assert.doesNotMatch(html, /<script\b/i, `Unescaped <script> found in:\n${html}`);
  assert.doesNotMatch(html, /<img\b/i, `Unescaped <img> found in:\n${html}`);
  for (const tag of html.match(/<[^>]+>/g) || []) {
    assert.doesNotMatch(tag, /\bon[a-z]+\s*=/i, `Event handler attribute found in tag ${tag}`);
    assert.doesNotMatch(tag, /href\s*=\s*["']\s*javascript:/i, `javascript: href found in tag ${tag}`);
  }
}

test('Stage 10 UI wiring: Stop button, live text_delta streaming, session literature approval, and in-place workspace attach', () => {
  const indexHtml = fs.readFileSync(path.join(assetsDir, 'index.html'), 'utf8');
  const streamJs = fs.readFileSync(path.join(assetsDir, 'stream.js'), 'utf8');
  const composerJs = fs.readFileSync(path.join(assetsDir, 'composer.js'), 'utf8');
  const appJs = fs.readFileSync(path.join(assetsDir, 'app.js'), 'utf8');
  const apiJs = fs.readFileSync(path.join(assetsDir, 'api.js'), 'utf8');

  assert.match(indexHtml, /id="composer-stop"/, 'Composer must render a Stop button');
  assert.match(streamJs, /Approve for Session/, 'Literature approval card must offer Approve for Session');
  assert.match(streamJs, /export function handleTextDelta/, 'Stream must handle incremental text_delta events');
  assert.match(composerJs, /pickWorkspaceFolder/, 'Workspace button must invoke native folder picker endpoint');
  assert.match(appJs, /const id = state\.activeSessionId;[\s\S]*setSessionWorkspace\(id, workspaceRoot\)/, 'Workspace attach must update active session in-place');
  assert.match(apiJs, /'text_delta'/, 'EventSource client must subscribe to text_delta');
});

test('Stage 11 Workbench UI: pipeline stepper, rigor presets, conventions popover, resizable Canvas, and XSS-safe trace/verdict cards', async () => {
  const indexHtml = fs.readFileSync(path.join(assetsDir, 'index.html'), 'utf8');
  const assetsRs = fs.readFileSync(path.join(crateRoot, 'src', 'assets.rs'), 'utf8');

  assert.match(indexHtml, /id="pipeline-bar"/, 'Live multi-agent pipeline bar must exist');
  assert.match(indexHtml, /data-rigor-preset="verified"/, 'Rigor segmented control must expose Verified preset');
  assert.match(indexHtml, /data-rigor-preset="deep"/, 'Rigor segmented control must expose Deep preset');
  assert.match(indexHtml, /id="conventions-popover"/, 'Quick Pinned Conventions popover must exist');
  assert.match(indexHtml, /id="canvas-resizer"/, 'Right Canvas resizer handle must exist');
  assert.match(indexHtml, /data-latex-mode="preview"/, 'LaTeX Canvas must expose Split/Edit/Preview modes');
  assert.match(indexHtml, /id="session-search"/, 'Session filter input must exist');
  assert.match(indexHtml, /id="rail-tab-archived"/, 'Archived chats tab must exist');
  assert.doesNotMatch(indexHtml, /id="topbar-stop-btn"/, 'Redundant topbar Stop button must be removed');
  assert.match(indexHtml, /id="topbar-session-menu"/, 'Topbar session overflow menu must exist');
  assert.match(indexHtml, /id="topbar-archive-btn"/, 'Topbar Archive button must exist inside session menu');
  assert.match(indexHtml, /id="topbar-delete-btn"/, 'Topbar Delete button must exist inside session menu');
  assert.match(indexHtml, /id="session-grants-pill"/, 'Session tool grants pill must exist');
  assert.match(assetsRs, /"\/assets\/workbench\.css"/);
  assert.match(assetsRs, /"\/assets\/trace_cards\.js"/);
  assert.match(assetsRs, /"\/assets\/workbench\.js"/);
  assert.match(assetsRs, /"\/assets\/session_rail\.js"/);

  // Import trace_cards.js by mapping /assets/math.js, /assets/rich_render.js, and /assets/source_links.js cleanly.
  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
  const srcLinksCode = fs
    .readFileSync(path.join(assetsDir, 'source_links.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl);
  const srcLinksDataUrl = JSON.stringify(`data:text/javascript;base64,${Buffer.from(srcLinksCode, 'utf8').toString('base64')}`);
  const traceSrc = fs
    .readFileSync(path.join(assetsDir, 'trace_cards.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/rich_render.js'", richUrl)
    .replace("'/assets/source_links.js'", srcLinksDataUrl);
  const dataUrl = `data:text/javascript;base64,${Buffer.from(traceSrc, 'utf8').toString('base64')}`;
  const traceMod = await import(dataUrl);
  const workbenchSrc = fs
    .readFileSync(path.join(assetsDir, 'workbench.js'), 'utf8')
    .replace("'/assets/math.js'", mathUrl)
    .replace("'/assets/api.js'", JSON.stringify(pathToFileURL(path.join(assetsDir, 'api.js')).href))
    .replace("'/assets/workbench_canvas.js'", JSON.stringify(pathToFileURL(path.join(assetsDir, 'workbench_canvas.js')).href));
  const workbenchMod = await import(`data:text/javascript;base64,${Buffer.from(workbenchSrc, 'utf8').toString('base64')}`);

  const prevDoc = globalThis.document;
  try {
    const stages = new Map();
    const pipelineElements = new Map([
      ['pipeline-bar', { hidden: true }],
      ['pipeline-round-badge', { textContent: '' }],
    ]);
    globalThis.document = {
      getElementById: (id) => pipelineElements.get(id) || null,
      querySelector: (selector) => ({ setAttribute: (_name, value) => stages.set(selector, value) }),
      createElement: (tag) => ({
        tagName: tag.toUpperCase(),
        className: '',
        dataset: {},
        innerHTML: '',
        querySelector: () => null,
      }),
    };

    const sympyCard = traceMod.buildStructuredTraceCard({
      call_id: 'c1',
      tool: 'sympy_eval',
      status: 'ok',
      args: { code: 'import sympy as sp\nx = sp.Symbol("<script>alert(1)</script>")' },
      output: JSON.stringify({ ok: true, result: '2*pi + <img src=x onerror=alert(1)>' }),
    });
    assert.match(sympyCard.innerHTML, /SymPy \/ Python Sandbox/);
    assert.match(sympyCard.innerHTML, /sc-result-row/);
    assertNoXss(sympyCard.innerHTML);

    const mismatchCard = traceMod.buildStructuredTraceCard({
      tool: 'check_expression_sanity',
      status: 'ok',
      output: JSON.stringify({ ok: false, numeric_match: false, samples_checked: 5, lhs: '<img src=x>', rhs: 'x' }),
    });
    assert.match(mismatchCard.innerHTML, /badge err">mismatch · 5 sampled points/);
    assertNoXss(mismatchCard.innerHTML);

    const ledgerCard = traceMod.buildStructuredTraceCard({
      call_id: 'c2',
      tool: 'ledger_append',
      status: 'ok',
      args: { entry_type: 'derivation', summary: 'Check <script>evil()</script>', depends_on: ['e-1'] },
      output: JSON.stringify({ entry_id: 'e-2' }),
    });
    assert.match(ledgerCard.innerHTML, /Proof Step · derivation/);
    assert.match(ledgerCard.innerHTML, /Inspect e-2/);
    assertNoXss(ledgerCard.innerHTML);

    const verdictCard = traceMod.buildVerificationVerdictCard({
      verified_status: 'unverified',
      verification_rounds: 2,
      verifications: [{
        kind: 'full',
        verified_status: 'unverified',
        verdict: 'rejected',
        target_entry_id: 'e-2',
        summary: 'Sign mismatch <img src=x onerror=alert(2)>',
        issues: [{ severity: 'major', entry_id: 'e-2', description: 'Missing <script>x</script> factor' }],
      }, {
        kind: 'step',
        verdict: 'accepted',
        target_entry_id: 'e-9',
        summary: 'Checked one step.',
      }],
    });
    assert.ok(verdictCard && verdictCard.className.includes('is-unverified'));
    assert.match(verdictCard.innerHTML, /Unverified Draft/);
    assert.match(verdictCard.innerHTML, /Inspect e-2/);
    assert.match(verdictCard.innerHTML, /Sign mismatch/);
    assertNoXss(verdictCard.innerHTML);
    assert.equal(traceMod.buildVerificationVerdictCard({
      verifications: [{ kind: 'step', verdict: 'accepted', target_entry_id: 'e-2' }],
    }), null);
    const verifierStage = '#pipeline-bar [data-stage="verifier"]';
    workbenchMod.updatePipelineFromEvent('dag_updated', {
      kind: 'proof.verification', payload: { kind: 'step', verdict: 'accepted' },
    });
    assert.equal(stages.get(verifierStage), undefined);
    workbenchMod.updatePipelineFromEvent('session_event', { kind: 'campaign.phase', data: { phase: 'VERIFY', round: 2, max_rounds: 4 } });
    assert.equal(stages.get(verifierStage), 'active');
    assert.equal(pipelineElements.get('pipeline-round-badge').textContent, 'Review 2/4');
    workbenchMod.updatePipelineFromEvent('dag_updated', {
      kind: 'proof.verification', payload: { kind: 'full', verdict: 'accepted' }, verified_status: 'verified',
    });
    assert.equal(stages.get(verifierStage), 'done');
    workbenchMod.updatePipelineFromEvent('dag_updated', { kind: 'proof.entry', verification_invalidated: true });
    assert.equal(stages.get(verifierStage), 'idle');
    const strategistStage = '#pipeline-bar [data-stage="strategist"]';
    const stats = { verified_status: 'verified', verification_rounds: 2, proof_entries: 10 };
    workbenchMod.applySessionTelemetry(stats, true);
    assert.equal(stages.get(strategistStage), 'idle');
    assert.match(pipelineElements.get('pipeline-round-badge').textContent, /Full solution accepted.*2 full reviews.*0 separate step checks/);
    workbenchMod.updatePipelineFromEvent('round_reset', { round: 1 });
    assert.equal(stages.get(strategistStage), 'idle');
    workbenchMod.updatePipelineFromEvent('session_event', { kind: 'strategist.consult' });
    assert.equal(stages.get(strategistStage), 'done');
    workbenchMod.applySessionTelemetry({ ...stats, strategist_consultations: 1, step_checks: 1 }, true);
    assert.match(pipelineElements.get('pipeline-round-badge').textContent, /1 separate step check\b/);

    // Stage 12 literature card links + XSS neutralization
    const litCard = traceMod.buildStructuredTraceCard({
      call_id: 'c3',
      tool: 'arxiv_search',
      status: 'ok',
      args: { query: 'kitaev' },
      output: JSON.stringify({
        papers: [
          {
            id: '2301.12345v1',
            title: 'Kitaev Chain <script>x</script>',
            url: 'javascript:alert(1)',
            doi: '10.1103/PhysRevB.1.1',
          },
        ],
      }),
    });
    assert.match(litCard.innerHTML, /https:\/\/arxiv\.org\/abs\/2301\.12345v1/);
    assert.match(litCard.innerHTML, /https:\/\/doi\.org\/10\.1103\/PhysRevB\.1\.1/);
    assertNoXss(litCard.innerHTML);
  } finally {
    globalThis.document = prevDoc;
  }

  for (const id of ['composer-subagent-btn', 'settings-tab-subagents', 'settings-tab-guide', 'source-reader-dialog', 'explain-export-md-btn', 'explain-export-html-btn', 'set-auto-approve-tools', 'subagent-model-select']) {
    assert.match(indexHtml, new RegExp(`id="${id}"`), `Missing #${id} in index.html`);
  }
  assert.doesNotMatch(indexHtml, /id="(effort-popover|composer-effort-btn)"/, 'legacy effort popover controls must be absent');
  assert.match(indexHtml, /Orchestrator/, 'UI must label Orchestrator');
  assert.match(indexHtml, /Explain/, 'UI must label Explain');
  assert.match(fs.readFileSync(path.join(assetsDir, 'subagents.js'), 'utf8'), /agent-model-select/, 'subagents.js must render per-agent model selectors');
  for (const a of ['/assets/modals.css', '/assets/effort_picker.js', '/assets/subagents.js', '/assets/guide.js', '/assets/source_links.js']) {
    assert.ok(assetsRs.includes(a), `Missing static asset registration ${a}`);
  }
  const guideJs = fs.readFileSync(path.join(assetsDir, 'guide.js'), 'utf8');
  assert.doesNotMatch(guideJs, /<em>Validation<\/em>.*tabs?/i, 'guide.js must not claim a separate Validation tab exists');
  assert.match(guideJs, /<em>Findings<\/em>/, 'guide.js must reference the Findings tab');
});
