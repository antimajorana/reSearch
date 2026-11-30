// Node tests for #21: Settings -> Agents & Models shares catalog rules with the composer picker.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const assetsDir = path.resolve(here, '../assets');
const dataUrl = (code) => `data:text/javascript;base64,${Buffer.from(code, 'utf8').toString('base64')}`;

function makeDom() {
  const byId = new Map();
  const makeEl = (tag = 'div') => {
    let idVal = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const el = {
      tagName: String(tag).toUpperCase(),
      children: [],
      style: {},
      dataset: {},
      type: '',
      title: '',
      value: '',
      label: '',
      textContent: '',
      disabled: false,
      checked: false,
      selected: false,
      hidden: false,
      get id() { return idVal; },
      set id(v) {
        if (idVal && byId.get(idVal) === el) byId.delete(idVal);
        idVal = String(v || '');
        if (idVal) byId.set(idVal, el);
      },
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
        toggle: (c, f) => (f ? classes.add(c) : classes.delete(c)),
      },
      get className() { return [...classes].join(' '); },
      set className(v) { classes.clear(); for (const c of String(v || '').split(/\s+/).filter(Boolean)) classes.add(c); },
      setAttribute(k, v) { attrs.set(k, String(v)); if (k === 'id') this.id = v; },
      getAttribute(k) { return attrs.get(k) ?? null; },
      append(...nodes) { this.children.push(...nodes); },
      appendChild(n) { this.children.push(n); return n; },
      replaceChildren(...nodes) { this.children = [...nodes]; },
      addEventListener(type, fn) { (listeners.get(type) || listeners.set(type, []).get(type)).push(fn); },
      querySelector() { return null; },
      querySelectorAll() { return []; },
    };
    return el;
  };
  return { byId, makeEl };
}

function collectOptionLabels(selectEl) {
  const labels = [];
  for (const child of selectEl.children || []) {
    if (child.tagName === 'OPTGROUP') {
      for (const opt of child.children || []) labels.push(opt.textContent);
    } else if (child.value) {
      labels.push(child.textContent);
    }
  }
  return labels;
}

function collectOptionValues(selectEl) {
  const values = [];
  for (const child of selectEl.children || []) {
    if (child.tagName === 'OPTGROUP') {
      for (const opt of child.children || []) values.push(opt.value);
    } else if (child.value) {
      values.push(child.value);
    }
  }
  return values;
}

test('#21 Settings > Agents & Models shows newest-per-family by default, collapses Antigravity families, and live-updates from Settings > Models', async (t) => {
  const catalogPath = path.join(assetsDir, 'model_catalog_client.js');
  const catalogUrl = pathToFileURL(catalogPath).href;
  const mathUrl = pathToFileURL(path.join(assetsDir, 'math.js')).href;
  const catalogMod = await import(catalogUrl);

  const settingsState = {
    agent_models: { orchestrator: { provider: 'antigravity', model: 'gemini-4-neon-high' } },
    model_picker: { show_older: false, enabled: {} },
  };
  globalThis.__subagentsTestApi = {
    async listSubagents() {
      return {
        builtin: [
          { role_key: 'orchestrator', name: 'Orchestrator', category: 'builtin', role: 'Lead', summary: 'Main', when: 'Always' },
          { role_key: 'compute_worker', name: 'Compute', category: 'worker', role: 'SymPy', summary: 'Math', when: 'Calc' },
        ],
        custom: [],
      };
    },
    async getProviderSettings() { return structuredClone(settingsState); },
    async updateProviderSettings(body) { return body; },
    async getModels() {
      return {
        providers: [
          {
            id: 'openai',
            label: 'OpenAI',
            route: 'api',
            catalog: [
              { id: 'gpt-5', base_id: 'gpt-5', label: 'GPT-5', family: 'gpt', is_latest: true, default: true, default_effort: 'medium', efforts: ['default', 'low', 'medium', 'high'] },
              { id: 'gpt-4.1', base_id: 'gpt-4.1', label: 'GPT-4.1', family: 'gpt', is_latest: false, default: false, default_effort: 'default', efforts: ['default'] },
              { id: 'o4-mini', base_id: 'o4-mini', label: 'o4-mini', family: 'o-mini', is_latest: true, default: false, default_effort: 'medium', efforts: ['low', 'medium', 'high'] },
            ],
          },
          {
            id: 'antigravity',
            label: 'Antigravity (Google)',
            route: 'antigravity',
            catalog: [
              {
                id: 'gemini-4-neon-medium',
                base_id: 'gemini-4-neon',
                label: 'Gemini 4 Neon',
                family: 'gemini-neon',
                is_latest: true,
                default: true,
                default_effort: 'medium',
                efforts: ['low', 'medium', 'high'],
                effort_models: {
                  low: 'gemini-4-neon-low',
                  medium: 'gemini-4-neon-medium',
                  high: 'gemini-4-neon-high',
                },
              },
            ],
          },
        ],
      };
    },
  };
  const apiUrl = dataUrl(`
    export const listSubagents = (...a) => globalThis.__subagentsTestApi.listSubagents(...a);
    export const getProviderSettings = (...a) => globalThis.__subagentsTestApi.getProviderSettings(...a);
    export const updateProviderSettings = (...a) => globalThis.__subagentsTestApi.updateProviderSettings(...a);
    export const getModels = (...a) => globalThis.__subagentsTestApi.getModels(...a);
    export const createSubagent = async () => ({});
    export const deleteSubagent = async () => ({});
    export const draftSubagent = async () => ({});
  `);

  const subSrc = fs.readFileSync(path.join(assetsDir, 'subagents.js'), 'utf8')
    .replace("'/assets/api.js'", JSON.stringify(apiUrl))
    .replace("'/assets/math.js'", JSON.stringify(mathUrl))
    .replace("'/assets/model_catalog_client.js'", JSON.stringify(catalogUrl));

  const { byId, makeEl } = makeDom();
  const prev = { document: globalThis.document, window: globalThis.window, Option: globalThis.Option };
  const builtinBox = makeEl('div');
  builtinBox.id = 'builtin-agents-list';
  const subSel = makeEl('select');
  subSel.id = 'subagent-model-select';

  globalThis.Option = function Option(text, val) {
    const o = makeEl('option');
    o.textContent = text;
    o.value = val;
    return o;
  };
  globalThis.window = { localStorage: { getItem: () => null, setItem() {}, removeItem() {} } };
  globalThis.document = {
    getElementById: (id) => byId.get(id) || null,
    createElement: (tag) => makeEl(tag),
    createTextNode: (t) => ({ nodeType: 3, textContent: String(t ?? '') }),
  };

  t.after(() => {
    Object.assign(globalThis, prev);
    delete globalThis.__subagentsTestApi;
    catalogMod.setPickerSettings({ show_older: false, enabled: {} }, { notify: false });
    catalogMod.setCatalogSnapshot({ providers: [] }, { notify: false });
  });

  const subMod = await import(dataUrl(subSrc));
  subMod.initSubagents({});
  await subMod.loadSubagents();

  const orchSel = byId.get('agent-model-orchestrator');
  const computeSel = byId.get('agent-model-compute_worker');
  assert.ok(orchSel && computeSel, 'expected built-in agent model selectors');

  // Newest-per-family default: GPT-4.1 (is_latest: false) is hidden.
  assert.equal(collectOptionValues(computeSel).includes('openai::gpt-5'), true);
  assert.equal(collectOptionValues(computeSel).includes('openai::o4-mini'), true);
  assert.equal(collectOptionValues(computeSel).includes('openai::gpt-4.1'), false);

  // Antigravity effort variants collapse to ONE family option, and legacy slug maps cleanly.
  const agyValues = collectOptionValues(orchSel).filter((v) => v.startsWith('antigravity::'));
  assert.equal(agyValues.length, 1);
  assert.equal(agyValues[0], 'antigravity::gemini-4-neon-medium');
  assert.equal(orchSel.value, 'antigravity::gemini-4-neon-medium');
  assert.equal(collectOptionLabels(orchSel).some((l) => l.includes('(saved)')), false);

  // Settings > Models disabling o4-mini removes it live from Agents & Models dropdowns.
  catalogMod.setPickerSettings({ show_older: false, enabled: { 'openai::o4-mini': false } });
  assert.equal(collectOptionValues(byId.get('agent-model-compute_worker')).includes('openai::o4-mini'), false);
  assert.equal(collectOptionValues(subSel).includes('openai::o4-mini'), false);

  // Toggling "Show older versions" adds GPT-4.1 live to Agents & Models dropdowns.
  catalogMod.setPickerSettings({ show_older: true, enabled: { 'openai::o4-mini': false } });
  assert.equal(collectOptionValues(byId.get('agent-model-compute_worker')).includes('openai::gpt-4.1'), true);
  assert.equal(collectOptionValues(subSel).includes('openai::gpt-4.1'), true);

  // Concurrent Settings > Models change while loadSubagents() is in-flight is never overwritten by stale response.
  let resolveModels;
  const origGetModels = globalThis.__subagentsTestApi.getModels;
  globalThis.__subagentsTestApi.getModels = () => new Promise((res) => { resolveModels = res; });
  const inFlight = subMod.loadSubagents();
  catalogMod.setPickerSettings({ show_older: true, enabled: { 'openai::o4-mini': false } });
  const fetched = await origGetModels();
  // Remove `high` from effort_models to prove retired variant fallback keeps antigravity::gemini-4-neon-medium selected!
  fetched.providers[1].catalog[0].efforts = ['low', 'medium'];
  fetched.providers[1].catalog[0].effort_models = { low: 'gemini-4-neon-low', medium: 'gemini-4-neon-medium' };
  resolveModels(fetched);
  await inFlight;
  assert.equal(catalogMod.getPickerSettings().show_older, true, 'in-flight loadSubagents must not clobber live show_older=true');
  assert.equal(collectOptionValues(byId.get('agent-model-compute_worker')).includes('openai::gpt-4.1'), true);

  // Fresh reload still maps retired `gemini-4-neon-high` cleanly without `(saved)` orphan option.
  globalThis.__subagentsTestApi.getModels = async () => fetched;
  await subMod.loadSubagents();
  assert.equal(byId.get('agent-model-orchestrator').value, 'antigravity::gemini-4-neon-medium');
  assert.equal(collectOptionLabels(byId.get('agent-model-orchestrator')).some((l) => l.includes('(saved)')), false);
});
