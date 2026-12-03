// Audit F8: TeX prose `\ref` edges run from an equation to the enclosing section. The whole-paper graph,
// the focused graph and the focused-node card must keep them, so "Used by" agrees with the results list.
import assert from 'node:assert/strict';
import test from 'node:test';

import {
  collectFocusedNeighborhood,
  extractVisibleNodes,
  inspectMapviewCapabilities,
  pickDefaultFocusNode,
  projectFocusedGraph,
  projectWholePaperGraph,
} from '../assets/investigation_wholemap_model.js';

function proseMapview() {
  return {
    nodes: [
      { id: 'eq1', kind: 'equation', label: 'Eq. (1)', group: 'S1' },
      { id: 'eq2', kind: 'equation', label: 'Eq. (2)', group: 'S1' },
      { id: 's1', kind: 'section', label: 'Section 1', group: 'S1' },
      { id: 's2', kind: 'section', label: 'Section 2', group: 'S2' },
      { id: 's3', kind: 'section', label: 'Section 3', group: 'S3' },
      { id: 'fm', kind: 'front_matter', label: 'Front matter' },
      { id: 'bib', kind: 'bibliography', label: 'References' },
    ],
    edges: [
      { src: 'eq1', dst: 's1', kind: 'uses', role: 'prose', rule: 'ref', basis: 'code' },
      { src: 'eq1', dst: 's2', kind: 'uses', role: 'prose', rule: 'ref', basis: 'code' },
      { src: 's1', dst: 's2', kind: 'uses', role: 'prose', rule: 'lifted', basis: 'code' },
      { src: 's1', dst: 'eq2', kind: 'contains', basis: 'code' },
    ],
  };
}

test('F8: whole-paper graph keeps edges whose endpoint is a section', () => {
  const graph = projectWholePaperGraph(proseMapview());
  assert.equal(graph.edges.length, 3);
  const ids = graph.nodes.map((n) => n.id).sort();
  // Linked sections are shown; an unlinked section and non-section structural nodes stay hidden.
  assert.deepEqual(ids, ['eq1', 'eq2', 's1', 's2']);
});

test('F8: focused-node card lists the sections that use an equation', () => {
  const mv = proseMapview();
  const hood = collectFocusedNeighborhood(mv, 'eq1');
  assert.deepEqual(hood.usedBy.map((x) => x.id).sort(), ['s1', 's2']);
  const focused = projectFocusedGraph(mv, 'eq1');
  assert.equal(focused.edges.length, 2);
  assert.ok(focused.edges.every((e) => e.src === 'eq1'));
});

test('F8: section pills and default focus are unchanged by visible sections', () => {
  const mv = proseMapview();
  const caps = inspectMapviewCapabilities(mv);
  assert.deepEqual(caps.sections.map((s) => [s.key, s.count]), [['S1', 2]]);
  assert.equal(pickDefaultFocusNode(mv, caps).id, 'eq1');
});

test('F8: a mapview with only structural nodes still falls back to all nodes', () => {
  const mv = { nodes: [{ id: 's1', kind: 'section' }, { id: 's2', kind: 'section' }], edges: [
    { src: 's1', dst: 's2', kind: 'uses', role: 'prose' },
  ] };
  assert.equal(extractVisibleNodes(mv).length, 2);
});
