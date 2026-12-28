import assert from 'node:assert/strict';
import test from 'node:test';
import { createResearchStatus } from '../assets/solve_research_status.js';
import { makeStageDom } from './stage_dom_fixture.mjs';

const flush = () => new Promise(resolve => setImmediate(resolve));

test('research status uses an explicit search and saves branch-local receipts', async () => {
  const dom = makeStageDom();
  const originalFetch = globalThis.fetch;
  const calls = [];
  let checked = false;
  globalThis.fetch = async (path, request) => {
    calls.push({ path, method: request.method, payload: JSON.parse(request.body || 'null') });
    let payload;
    if (path.endsWith('/literature')) {
      checked = true;
      payload = { count: 0 };
    } else if (request.method === 'POST') payload = { seq: 12 };
    else payload = {
      setup_seq: 4, branch_id: 7, included_count: 0, sources: [],
      records: [{ seq: 10, checked_at_ms: 0, assessment: {
        status: 'Conjecture', claim: 'Older result', searches: [], scope: 'Limited', qualifier: 'Review',
      } }],
      statuses: ['Preliminary search, inconclusive'],
      searches: checked ? [{ seq: 11, provider: 'arxiv', query: 'alternative formulation', count: 0, fetched_at_ms: 0 }] : [],
    };
    return { ok: true, text: async () => JSON.stringify(payload) };
  };
  try {
    const node = (tag, cls, text = '') => Object.assign(document.createElement(tag), { className: cls, textContent: text });
    const panel = createResearchStatus({ sessionId: 'status' }, { node });
    panel.update({ guidance: { setup_seq: 4, notebook: { active: 7 } } });
    assert.equal(calls.length, 0);
    panel.element.open = true;
    panel.element.dispatch('toggle');
    await flush();
    assert.equal(calls.length, 1);
    const [search, assess] = panel.element.querySelectorAll('form');
    search.querySelector('select').value = 'arxiv';
    search.querySelector('input').value = 'alternative formulation';
    search.dispatch('submit');
    await flush();
    assert.match(panel.element.textContent, /Novelty remains unverified/);
    assert.match(panel.element.textContent, /Outside model context/);
    const attach = panel.element.querySelector('details').querySelector('input');
    attach.checked = true;
    attach.dispatch('change');
    const [claim, scope] = assess.querySelectorAll('textarea');
    claim.value = 'Can the premise be weakened?';
    scope.value = 'arXiv only. Current papers still need inspection.';
    const [status, source] = assess.querySelectorAll('select');
    source.value = '';
    status.value = 'Preliminary search, inconclusive';
    assess.dispatch('submit');
    await flush();
    const saved = calls.find(call => call.method === 'POST' && call.path.endsWith('/research-status'));
    assert.equal(saved.payload.branch_id, 7);
    assert.equal(saved.payload.assessment_seq, 10);
    assert.deepEqual(saved.payload.searches, [11]);
    assert.equal(saved.payload.passage, null);
  } finally {
    globalThis.fetch = originalFetch;
    dom.restore();
  }
});
