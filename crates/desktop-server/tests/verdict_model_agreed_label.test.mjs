// F23: a model-only review is "Model agreed", never "Verified" (reserved for code checks).
// F9 (sidebar): a rail title keeps its raw text as a tooltip, since KaTeX HTML flattens as text.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { pathToFileURL } from 'node:url';
import { assetsDir, importSessionRail, makeStageDom } from './stage_dom_fixture.mjs';

const toDataUrl = (src) => `data:text/javascript;base64,${Buffer.from(src, 'utf8').toString('base64')}`;

async function loadTraceCards() {
  const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
  const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
  const srcLinks = fs.readFileSync(path.join(assetsDir, 'source_links.js'), 'utf8').replaceAll("'/assets/math.js'", mathUrl);
  const src = fs.readFileSync(path.join(assetsDir, 'trace_cards.js'), 'utf8')
    .replaceAll("'/assets/math.js'", mathUrl)
    .replaceAll("'/assets/rich_render.js'", richUrl)
    .replaceAll("'/assets/source_links.js'", JSON.stringify(toDataUrl(srcLinks)));
  return import(toDataUrl(src));
}

test('research verdict card labels an accepted model review "Model agreed", not "Verified"', async () => {
  const dom = makeStageDom();
  try {
    const trace = await loadTraceCards();
    const card = trace.buildVerificationVerdictCard({
      verified_status: 'verified',
      verifications: [{ verified_status: 'verified', summary: 'ok' }],
    });
    assert.ok(card, 'verdict card must render for a verified status');
    assert.match(card.innerHTML, /Model agreed/);
    assert.doesNotMatch(card.innerHTML, /\bVerified\b/);
  } finally {
    dom.restore();
  }
});

test('session rail: model-review badge tooltip avoids "verified"; titles keep a raw-text tooltip', async () => {
  const dom = makeStageDom();
  try {
    const rail = await importSessionRail();
    const nav = document.createElement('nav');
    const title = 'Compute $\\int_0^1 x^2\\,dx$ "now"';
    rail.renderSessionRailList(nav, {
      activeSessionId: 's1',
      sessions: [{ id: 's1', mode: 'research', title, archived: false, stats: { verified_status: 'verified' } }],
    });
    const html = nav.children[0].children[0].innerHTML;
    assert.match(html, /title="Answer accepted by a reviewing model \(Model agreed\)"/);
    assert.doesNotMatch(html, /verified by model/i);
    assert.ok(
      html.includes('class="session-item-title" title="Compute $\\int_0^1 x^2\\,dx$ &quot;now&quot;"'),
      `rail title must carry the escaped raw title as a tooltip:\n${html}`,
    );
  } finally {
    dom.restore();
  }
});
