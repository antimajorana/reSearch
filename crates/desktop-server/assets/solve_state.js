// Pure DOM-free client state model for Solve setup and first screen (package S5b).
// Holds all owner-accepted display strings as single named constants so wording stays
// aligned with `00-overview.md` 2.10, 5.1, 8.1-8.3 and `solve.md` D1, D2, D4, D15, D20, D21.

import {
  ASK_BEFORE_RUNNING_LABEL, DEFAULT_SOLVE_BUDGETS, DEFAULT_SOLVE_REVIEW_BY_KIND, NO_MODEL_BANNER,
  PROVE_PROSE_NOTICE, SAME_MODEL_DETAIL, SAME_MODEL_WARNING, SOLVE_BUDGETS_BY_KIND, SOLVE_PROVIDERS_HINT,
  SYMBOL_ASSUMPTION_PRESETS, TASK_KINDS, TIER_GIVEN_WORD, TIER_MODEL_AGREED_WORD, TIER_NUMERIC_WORD,
  TIER_VERIFIED_WORD, defaultBudgetsForKind, defaultCriteriaForKind, defaultReviewForKind,
  defaultTargetForKind, defaultVerifierFor, formatCriterionLabel, formatTierName, isSameModelSelection, isValidRole,
  pickDistinctVerifierModel, resolveAutoApproveFlag,
} from './solve_state_roles.js';

export {
  ASK_BEFORE_RUNNING_LABEL, DEFAULT_SOLVE_BUDGETS, DEFAULT_SOLVE_REVIEW_BY_KIND, NO_MODEL_BANNER,
  PROVE_PROSE_NOTICE, SAME_MODEL_DETAIL, SAME_MODEL_WARNING, SOLVE_BUDGETS_BY_KIND, SOLVE_PROVIDERS_HINT,
  SYMBOL_ASSUMPTION_PRESETS, TASK_KINDS, TIER_GIVEN_WORD, TIER_MODEL_AGREED_WORD, TIER_NUMERIC_WORD,
  TIER_VERIFIED_WORD, defaultBudgetsForKind, defaultCriteriaForKind, defaultReviewForKind,
  defaultTargetForKind, defaultVerifierFor, formatCriterionLabel, formatTierName, isSameModelSelection,
  pickDistinctVerifierModel,
};

const cloneTarget = (t) => (t && typeof t === 'object' ? { ...t } : null);
const cloneSymbols = (list) => (Array.isArray(list) ? list : []).map((s) => ({
  name: String(s?.name || ''),
  assumptions: Array.isArray(s?.assumptions) ? [...s.assumptions] : [],
}));
const cloneDimensions = (list) => (Array.isArray(list) ? list : []).map((d) => ({
  symbol: String(d?.symbol || ''), base: String(d?.base || ''), power: String(d?.power ?? ''),
}));
const sameJson = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
const sameStringList = (a, b) => Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((v, i) => v === b[i]);

const makeUserOwned = (v) => ({
  taskKind: v, target: v, symbols: v, conventions: v, dimensions: v, done: v, budgets: v, review: v,
});

function snapshotPrefillBase(state) {
  return {
    taskKind: state.taskKind, target: cloneTarget(state.target), symbols: cloneSymbols(state.symbols),
    conventions: state.conventions, dimensions: cloneDimensions(state.dimensions),
    budgets: { ...state.budgets }, review: state.review,
  };
}

export function markFieldOwned(state, field) {
  if (!state) return;
  if (!state.userOwned) state.userOwned = makeUserOwned(false);
  state.userOwned[field] = true;
}

export function markSymbolRemoved(state, name) {
  const norm = String(name || '').trim();
  if (!state || !norm) return;
  if (!Array.isArray(state.removedSymbols)) state.removedSymbols = [];
  if (!state.removedSymbols.includes(norm)) state.removedSymbols.push(norm);
  if (Array.isArray(state.editedSymbols)) state.editedSymbols = state.editedSymbols.filter((n) => n !== norm);
}

export function markSymbolEdited(state, name, prevName = '') {
  if (!state) return;
  const prev = String(prevName || '').trim();
  const next = String(name || '').trim();
  if (prev && prev !== next && (state.prefillBase?.symbols || []).some((s) => String(s?.name || '').trim() === prev)) {
    markSymbolRemoved(state, prev);
  }
  if (!next) return;
  if (!Array.isArray(state.editedSymbols)) state.editedSymbols = [];
  if (!state.editedSymbols.includes(next)) state.editedSymbols.push(next);
  if (Array.isArray(state.removedSymbols)) state.removedSymbols = state.removedSymbols.filter((n) => n !== next);
}

export function markDoneToggled(state, criterionId, enabled) {
  if (!state || !criterionId) return;
  if (!state.doneEnabledById || typeof state.doneEnabledById !== 'object') state.doneEnabledById = {};
  state.doneEnabledById[criterionId] = Boolean(enabled);
}

export function switchTaskKind(state, kindId) {
  if (!state || !kindId) return false;
  markFieldOwned(state, 'taskKind');
  if (state.taskKind === kindId) return false;
  state.taskKind = kindId;
  state.target = defaultTargetForKind(kindId);
  state.userOwned.target = false;
  if (state.prefillBase) state.prefillBase.target = cloneTarget(state.target);
  state.proveNotice = kindId === 'prove' ? PROVE_PROSE_NOTICE : null;
  state.done = defaultCriteriaForKind(kindId, state.allowNumericTarget);
  state.userOwned.done = false;
  state.doneEnabledById = {};
  if (!state.userOwned.budgets) {
    state.budgets = defaultBudgetsForKind(kindId);
    if (state.prefillBase) state.prefillBase.budgets = { ...state.budgets };
    if (!state.setup && state.runState) state.runState.model_calls_max = state.budgets.max_model_calls;
  }
  if (!state.userOwned.review) {
    state.review = defaultReviewForKind(kindId);
    if (state.prefillBase) state.prefillBase.review = state.review;
  }
  return true;
}

export function prefillTaskKindOverride(state) {
  if (!state) return null;
  return (state.userOwned?.taskKind || (state.prefillBase && state.taskKind !== state.prefillBase.taskKind))
    ? (state.taskKind || null) : null;
}

export function setupCardSig(state) {
  if (!state) return '';
  return JSON.stringify([
    state.phase, Boolean(state.setup), Boolean(state.modelConnected), state.toolbox?.line || '',
    state.taskKind || 'calculate', state.proveNotice || null, state.statement || '',
    state.symbols || [], state.conventions || '', state.dimensions || [],
    Boolean(state.allowNumericTarget), Boolean(state.everyStepVerified), state.done || [],
    state.connectedModels || [], state.solver || null, state.verifier || null, state.solverEffort || '', state.verifierEffort || '',
    Boolean(state.sameModel), state.sameModelWarning || null, Boolean(state.acceptSameModel),
    state.approvalGrants?.pre_turn_approver_supported !== false, state.approvalGrants?.grants || [],
    Boolean(state.autoApproveTools), Boolean(state.askBeforeRunning), Boolean(state.workTogether), state.error || '',
  ]);
}

// U2: the setup-card fields that the models block (pickers, same-model banner) and the no-model banner own.
const MODEL_SIG_KEYS = Object.freeze([
  'modelConnected', 'connectedModels', 'solver', 'verifier', 'solverEffort', 'verifierEffort',
  'sameModel', 'sameModelWarning', 'acceptSameModel',
]);

/** setupCardSig without the model fields: equal sigs mean only the models block needs a redraw. */
export function setupCardSigWithoutModels(state) {
  if (!state) return '';
  const rest = { ...state };
  for (const k of MODEL_SIG_KEYS) delete rest[k];
  return setupCardSig(rest);
}

/** U1: one-line summary of a `POST /solve/recheck` response for the collapsed setup bar. */
export function formatRecheckSummary(res) {
  if (!res || typeof res !== 'object') return 'Re-ran checks.';
  if (res.ok === false) return `Re-run checks failed: ${String(res.error || 'unknown error')}`;
  const results = Array.isArray(res.results) ? res.results
    : (typeof res.changed === 'boolean' || typeof res.matched === 'boolean' ? [res] : []);
  if (results.length === 0) return 'Re-ran checks.';
  const n = results.length;
  const changed = results.filter((r) => r?.changed === true || r?.matched === false).length;
  const head = `Re-ran ${n} check${n === 1 ? '' : 's'}`;
  return changed === 0 ? `${head}: all matched recorded results.` : `${head}: ${changed} changed from recorded results.`;
}

// Preserve editable fields while switching sessions. Permissions, results, model
// availability and the saved setup always come from the current server response.
const DRAFT_FIELDS = [
  'phase', 'editRevision', 'statement', 'taskKind', 'target', 'symbols', 'conventions', 'dimensions', 'assumptions',
  'done', 'allowNumericTarget', 'acceptSameModel', 'everyStepVerified', 'budgets', 'review',
  'solver', 'verifier', 'solverEffort', 'verifierEffort', 'solverTouched', 'verifierTouched',
  'askBeforeRunning', 'workTogether', 'userOwned', 'prefillBase', 'removedSymbols', 'editedSymbols', 'doneEnabledById',
];

export function snapshotSolveDraft(state) {
  if (!state || state.phase === 'collapsed') return null;
  const fields = Object.fromEntries(DRAFT_FIELDS.map(key => [key, state[key]]));
  return { revision: state.setup?.revision ?? null, fields: structuredClone(fields) };
}

export function createInitialSolveState(initial = {}) {
  const hasSetup = Boolean(initial.setup);
  const taskKind = initial.taskKind || 'calculate';
  const target = initial.target ? { ...initial.target } : defaultTargetForKind(taskKind);
  const symbols = cloneSymbols(initial.symbols);
  const conventions = String(initial.conventions || '');
  const dimensions = dimensionsObjectToRows(initial.dimensions);
  const done = Array.isArray(initial.done)
    ? initial.done.map((c) => ({ ...c, enabled: c.enabled !== false }))
    : defaultCriteriaForKind(taskKind, Boolean(initial.allowNumericTarget));
  const budgets = { ...defaultBudgetsForKind(taskKind), ...(initial.budgets || {}) };
  const review = initial.review || defaultReviewForKind(taskKind);
  const solver = initial.solver || { provider: '', model: '' };
  const connectedModels = Array.isArray(initial.connectedModels) ? initial.connectedModels : [];
  let verifier = initial.verifier || { provider: '', model: '' };
  if (!hasSetup && !initial.verifierTouched && (!verifier.provider || !verifier.model)) {
    const distinct = pickDistinctVerifierModel(solver, connectedModels);
    if (distinct) verifier = distinct;
  }
  const sameModel = isSameModelSelection(solver, verifier, connectedModels);
  const autoApproveTools = typeof initial.autoApproveTools === 'boolean'
    ? initial.autoApproveTools
    : Boolean(initial.approvalGrants?.auto_approve_tools);
  const doneEnabledById = {};
  for (const c of done) if (c?.id && c.enabled === false) doneEnabledById[c.id] = false;
  const userOwned = {
    taskKind: hasSetup || initial.taskKind !== undefined,
    target: hasSetup || initial.target !== undefined,
    symbols: hasSetup || symbols.length > 0,
    conventions: hasSetup || conventions.length > 0,
    dimensions: hasSetup || dimensions.length > 0,
    done: hasSetup || Array.isArray(initial.done),
    budgets: hasSetup || Boolean(initial.budgets),
    review: hasSetup || initial.review !== undefined,
  };
  const state = {
    phase: hasSetup ? 'collapsed' : 'setup',
    statement: String(initial.statement || ''),
    taskKind, target, symbols, conventions, dimensions,
    assumptions: Array.isArray(initial.assumptions)
      ? initial.assumptions.map((a) => ({ id: String(a.id || ''), text: String(a.text || '') })) : [],
    done,
    allowNumericTarget: Boolean(initial.allowNumericTarget),
    acceptSameModel: Boolean(initial.acceptSameModel),
    everyStepVerified: Boolean(initial.everyStepVerified),
    solver: { provider: String(solver.provider || ''), model: String(solver.model || '') },
    verifier: { provider: String(verifier.provider || ''), model: String(verifier.model || '') },
    solverEffort: String(initial.solverEffort || ''),
    verifierEffort: String(initial.verifierEffort || ''),
    solverTouched: Boolean(initial.solverTouched || (hasSetup && (solver.provider || solver.model))),
    verifierTouched: Boolean(initial.verifierTouched || (hasSetup && (verifier.provider || verifier.model))),
    sameModel,
    sameModelWarning: sameModel ? SAME_MODEL_WARNING : null,
    proveNotice: taskKind === 'prove' ? PROVE_PROSE_NOTICE : null,
    budgets, review,
    askBeforeRunning: Boolean(initial.askBeforeRunning),
    workTogether: Boolean(initial.workTogether ?? initial.setup?.work_together),
    toolbox: initial.toolbox || { available: false, line: 'Toolbox: checking…' },
    approvalGrants: initial.approvalGrants || { pre_turn_approver_supported: false, grants: [] },
    autoApproveTools,
    modelConnected: initial.modelConnected !== undefined ? Boolean(initial.modelConnected) : false,
    connectedModels,
    modelsLoaded: initial.modelsLoaded !== undefined ? Boolean(initial.modelsLoaded) : connectedModels.length > 0,
    setup: initial.setup || null,
    steps: Array.isArray(initial.steps) ? initial.steps : [],
    graph: initial.graph || { nodes: [], edges: [], legend: [] },
    handles: Array.isArray(initial.handles) ? initial.handles : [],
    checks: Array.isArray(initial.checks) ? initial.checks : [],
    receipts: Array.isArray(initial.receipts) ? initial.receipts : [],
    artifacts: Array.isArray(initial.artifacts) ? initial.artifacts : [],
    doneResult: initial.doneResult || null,
    plan: initial.plan || null,
    runState: initial.runState || { state: 'ready', label: 'Ready', model_calls_used: 0, model_calls_max: budgets.max_model_calls },
    userOwned, removedSymbols: [], editedSymbols: [], doneEnabledById, error: '', recheckNotice: '',
  };
  state.prefillBase = snapshotPrefillBase(state);
  if (initial.draft) {
    Object.assign(state, initial.draft.fields);
    state.proveNotice = state.taskKind === 'prove' ? PROVE_PROSE_NOTICE : null;
    state.sameModel = isSameModelSelection(state.solver, state.verifier, connectedModels);
    state.sameModelWarning = state.sameModel ? SAME_MODEL_WARNING : null;
  }
  return state;
}

export function dimensionsObjectToRows(dimsObj) {
  if (!dimsObj || typeof dimsObj !== 'object' || Array.isArray(dimsObj)) return [];
  const rows = [];
  for (const [symbol, bases] of Object.entries(dimsObj)) {
    if (!bases || typeof bases !== 'object') continue;
    for (const [base, power] of Object.entries(bases)) rows.push({ symbol: String(symbol), base: String(base), power: String(power) });
  }
  return rows;
}

export function dimensionRowsToObject(rows) {
  const out = {};
  for (const row of Array.isArray(rows) ? rows : []) {
    const sym = String(row?.symbol || '').trim(), base = String(row?.base || '').trim(), rawPow = String(row?.power ?? '').trim();
    if (!sym || !base || !rawPow) continue;
    (out[sym] ||= {})[base] = /^-?\d+$/.test(rawPow) ? Number(rawPow) : rawPow;
  }
  return out;
}

function mergePrefillSymbols(state, incoming, baseSymbols) {
  const removed = new Set((state.removedSymbols || []).map((n) => String(n || '').trim()).filter(Boolean));
  const edited = new Set((state.editedSymbols || []).map((n) => String(n || '').trim()).filter(Boolean));
  if (state.userOwned?.symbols) {
    return { symbols: cloneSymbols(state.symbols), removedSymbols: [...removed], editedSymbols: [...edited] };
  }
  const baseByName = new Map();
  for (const b of baseSymbols) {
    const name = String(b?.name || '').trim();
    if (name) baseByName.set(name, Array.isArray(b.assumptions) ? b.assumptions : []);
  }
  const curNames = new Set((state.symbols || []).map((s) => String(s?.name || '').trim()).filter(Boolean));
  for (const bName of baseByName.keys()) if (!curNames.has(bName)) removed.add(bName);
  const incomingByName = new Map();
  for (const inc of incoming) {
    const name = String(inc?.name || '').trim();
    if (name && !incomingByName.has(name)) incomingByName.set(name, inc);
  }
  const merged = [];
  const mergedNames = new Set();
  for (const cur of Array.isArray(state.symbols) ? state.symbols : []) {
    const name = String(cur?.name || '').trim();
    const curAssumps = Array.isArray(cur?.assumptions) ? [...cur.assumptions] : [];
    if (!name) { merged.push({ name: cur?.name || '', assumptions: curAssumps }); continue; }
    const baseAssumps = baseByName.get(name);
    if (!baseAssumps || edited.has(name) || !sameStringList(curAssumps, baseAssumps)) {
      edited.add(name);
      merged.push({ name, assumptions: curAssumps });
      mergedNames.add(name);
    } else if (incomingByName.has(name)) {
      merged.push({ name, assumptions: [...incomingByName.get(name).assumptions] });
      mergedNames.add(name);
    }
  }
  for (const inc of incoming) {
    const name = String(inc?.name || '').trim();
    if (!name || mergedNames.has(name) || removed.has(name)) continue;
    merged.push({ name, assumptions: [...inc.assumptions] });
    mergedNames.add(name);
  }
  return { symbols: merged, removedSymbols: [...removed], editedSymbols: [...edited] };
}

export function applyPrefillToState(state, resp) {
  if (!resp || typeof resp !== 'object') return state;
  const p = resp.prefill || resp;
  const owned = { ...makeUserOwned(false), ...(state.userOwned || {}) };
  const base = state.prefillBase ? { ...state.prefillBase } : snapshotPrefillBase(state);
  const pickField = (key, cur, hasIncoming, incomingVal, cloneFn = (v) => v) => {
    const isOwned = owned[key] || !sameJson(cur, base[key]);
    if (isOwned) owned[key] = true;
    if (!isOwned && hasIncoming) {
      base[key] = cloneFn(incomingVal);
      return incomingVal;
    }
    return cur;
  };

  const taskKind = pickField('taskKind', state.taskKind, Boolean(p.task_kind), p.task_kind);
  const kindMatches = !p.task_kind || p.task_kind === taskKind;
  const target = pickField('target', state.target, Boolean(kindMatches && p.target), p.target ? { ...p.target } : null, cloneTarget);
  const conventions = pickField('conventions', state.conventions, typeof p.conventions === 'string', p.conventions);
  const incomingDims = p.dimensions ? dimensionsObjectToRows(p.dimensions) : null;
  const dimensions = pickField('dimensions', state.dimensions, Boolean(incomingDims), incomingDims, cloneDimensions);
  const kindBudgets = defaultBudgetsForKind(taskKind);
  const budgets = pickField('budgets', state.budgets, Boolean(p.budgets || p.task_kind), p.budgets ? { ...kindBudgets, ...p.budgets } : kindBudgets, (b) => ({ ...b }));
  const review = pickField('review', state.review, Boolean(p.review || p.task_kind), p.review || defaultReviewForKind(taskKind));

  let symbols = state.symbols;
  let removedSymbols = [...(state.removedSymbols || [])];
  let editedSymbols = [...(state.editedSymbols || [])];
  if (Array.isArray(p.symbols)) {
    const incoming = cloneSymbols(p.symbols);
    const merged = mergePrefillSymbols(state, incoming, base.symbols || []);
    symbols = merged.symbols;
    removedSymbols = merged.removedSymbols;
    editedSymbols = merged.editedSymbols;
    base.symbols = incoming;
  }

  const doneEnabledById = { ...(state.doneEnabledById || {}) };
  for (const c of Array.isArray(state.done) ? state.done : []) {
    if (c?.id && c.enabled === false) doneEnabledById[c.id] = false;
  }
  const done = (!owned.done && kindMatches && Array.isArray(p.done))
    ? p.done.map((c) => ({ ...c, params: c.params ? { ...c.params } : {}, enabled: !(c?.id && doneEnabledById[c.id] === false) }))
    : state.done;

  const next = {
    ...state,
    taskKind, target, symbols, conventions, dimensions, done, budgets, review,
    userOwned: owned, prefillBase: base, removedSymbols, editedSymbols, doneEnabledById,
    proveNotice: taskKind === 'prove' ? (p.prove_notice || PROVE_PROSE_NOTICE) : null,
    toolbox: resp.toolbox || state.toolbox,
    approvalGrants: resp.approval_grants || state.approvalGrants,
    autoApproveTools: resolveAutoApproveFlag(resp, state.autoApproveTools),
    modelConnected: (typeof resp.model_connected === 'boolean' ? resp.model_connected : state.modelConnected)
      || (Array.isArray(state.connectedModels) && state.connectedModels.length > 0),
    error: '',
  };
  if (!state.solverTouched && isValidRole(resp.roles?.solver)) next.solver = { ...resp.roles.solver };
  if (!state.verifierTouched) {
    // F18: the server's verifier is a preference, re-derived against the solver and models.
    if (isValidRole(resp.roles?.verifier)) next.verifierPreferred = { ...resp.roles.verifier };
    const picked = defaultVerifierFor(next.solver, next.connectedModels, next.verifierPreferred);
    if (picked) next.verifier = picked;
  }
  next.sameModel = isSameModelSelection(next.solver, next.verifier, next.connectedModels);
  next.sameModelWarning = next.sameModel ? (p.same_model_warning || SAME_MODEL_WARNING) : null;
  return next;
}

export function applySolveViewToState(state, view) {
  if (!view || typeof view !== 'object') return state;
  const setup = view.setup !== undefined ? (view.setup || null) : state.setup;
  const connectedModels = Array.isArray(view.connected_models) ? view.connected_models : state.connectedModels;
  const next = {
    ...state, setup,
    steps: Array.isArray(view.steps) ? view.steps : state.steps,
    graph: view.graph || state.graph,
    handles: Array.isArray(view.handles) ? view.handles : state.handles,
    checks: Array.isArray(view.checks) ? view.checks : state.checks,
    receipts: Array.isArray(view.receipts) ? view.receipts : state.receipts,
    artifacts: Array.isArray(view.artifacts) ? view.artifacts : state.artifacts,
    doneResult: view.done !== undefined ? view.done : state.doneResult,
    hasSolverReply: view.solver_replies?.length > 0,
    plan: view.plan !== undefined ? view.plan : state.plan,
    runState: view.run_state || state.runState,
    toolbox: view.toolbox || state.toolbox,
    approvalGrants: view.approval_grants || state.approvalGrants,
    autoApproveTools: resolveAutoApproveFlag(view, state.autoApproveTools),
    modelConnected: (typeof view.model_connected === 'boolean' ? view.model_connected : state.modelConnected)
      || (Array.isArray(connectedModels) && connectedModels.length > 0),
    connectedModels,
    modelsLoaded: Boolean(state.modelsLoaded || Array.isArray(view.connected_models)),
  };
  if (!setup && !next.verifierTouched && Array.isArray(view.connected_models)) {
    const picked = defaultVerifierFor(next.solver, connectedModels, next.verifierPreferred);
    if (picked) next.verifier = picked;
  }
  if (!setup) {
    next.sameModel = isSameModelSelection(next.solver, next.verifier, connectedModels);
    next.sameModelWarning = next.sameModel ? SAME_MODEL_WARNING : null;
  }
  if (view.setup !== undefined && setup && state.phase !== 'revising') {
    next.phase = 'collapsed';
    next.statement = String(setup.statement || '');
    next.taskKind = setup.task_kind || 'calculate';
    next.target = setup.target ? { ...setup.target } : defaultTargetForKind(next.taskKind);
    next.conventions = String(setup.conventions || '');
    next.symbols = cloneSymbols(setup.symbols);
    next.dimensions = dimensionsObjectToRows(setup.dimensions);
    next.assumptions = Array.isArray(setup.assumptions)
      ? setup.assumptions.map((a) => ({ id: String(a.id || ''), text: String(a.text || '') })) : [];
    next.done = Array.isArray(setup.done)
      ? setup.done.map((c) => ({ ...c, params: c.params ? { ...c.params } : {}, enabled: true })) : [];
    if (setup.roles?.solver) {
      next.solver = { provider: String(setup.roles.solver.provider || ''), model: String(setup.roles.solver.model || '') };
      if (next.solver.provider || next.solver.model) next.solverTouched = true;
    }
    if (setup.roles?.verifier) {
      next.verifier = { provider: String(setup.roles.verifier.provider || ''), model: String(setup.roles.verifier.model || '') };
      if (next.verifier.provider || next.verifier.model) next.verifierTouched = true;
    }
    next.solverEffort = typeof setup.reasoning_effort === 'string' ? setup.reasoning_effort : '';
    next.sameModel = isSameModelSelection(next.solver, next.verifier, connectedModels);
    next.sameModelWarning = next.sameModel ? SAME_MODEL_WARNING : null;
    next.budgets = setup.budgets ? { ...defaultBudgetsForKind(next.taskKind), ...setup.budgets } : next.budgets;
    next.review = setup.review || next.review || defaultReviewForKind(next.taskKind);
    next.askBeforeRunning = Boolean(setup.ask_before_running);
    next.workTogether = Boolean(setup.work_together);
    next.allowNumericTarget = next.done.some(
      (c) => (c.id === 'final_result_tier' || c.id === 'closure_checked') && c.params?.tier === 'checked_numerically',
    );
    next.everyStepVerified = next.done.some((c) => c.id === 'every_step_verified');
    next.acceptSameModel = next.sameModel && next.done.some(
      (c) => (c.kind === 'final_tier_at_least' || c.kind === 'closure_tier_at_least')
        && c.params?.tier === 'model_agreed_same_model',
    );
    next.proveNotice = next.taskKind === 'prove' ? PROVE_PROSE_NOTICE : null;
    next.userOwned = makeUserOwned(true);
    next.prefillBase = snapshotPrefillBase(next);
    next.removedSymbols = [];
    next.editedSymbols = [];
    next.doneEnabledById = {};
  }
  return next;
}

export function buildSetupSubmission(state) {
  let enabledDone = (Array.isArray(state.done) ? state.done : [])
    .filter((c) => c && c.enabled !== false)
    .map(({ id, kind, params }) => ({
      id: String(id || ''), kind: String(kind || ''),
      params: params && typeof params === 'object' ? { ...params } : {},
    }));
  if (state.everyStepVerified) {
    if (!enabledDone.some((c) => c.id === 'every_step_verified')) {
      enabledDone.push({ id: 'every_step_verified', kind: 'closure_tier_at_least', params: { tier: 'verified' } });
    }
  } else {
    enabledDone = enabledDone.filter((c) => c.id !== 'every_step_verified');
  }
  if (state.sameModel && state.acceptSameModel) {
    for (const c of enabledDone) {
      if (c.id === 'final_different_model_review') c.id = 'final_model_review';
      if (c.params?.require_different_model) c.params.require_different_model = false;
      if ((c.kind === 'final_tier_at_least' || c.kind === 'closure_tier_at_least') && c.params?.tier === 'model_agreed') {
        c.params.tier = 'model_agreed_same_model';
      }
    }
  }
  const fallbackTarget = defaultTargetForKind(state.taskKind);
  const rawDesc = String(state.target?.description || fallbackTarget.description);
  const desc = state.sameModel && state.acceptSameModel && rawDesc === 'Structured proof reviewed by an independent model'
    ? 'Structured proof with model review' : rawDesc;
  const target = { description: desc, form: state.target?.form || fallbackTarget.form };
  if (state.target?.order != null && String(state.target.order).trim() !== '') target.order = String(state.target.order);
  if (state.target?.digits != null) target.digits = Number(state.target.digits);
  return {
    statement: String(state.statement || '').trim(),
    task_kind: state.taskKind || 'calculate',
    target, done: enabledDone,
    conventions: String(state.conventions || '').trim(),
    symbols: (Array.isArray(state.symbols) ? state.symbols : []).filter((s) => String(s?.name || '').trim()).map((s) => ({
      name: String(s.name).trim(),
      assumptions: (Array.isArray(s.assumptions) ? s.assumptions : []).map((a) => String(a).trim()).filter(Boolean),
    })),
    dimensions: dimensionRowsToObject(state.dimensions),
    assumptions: (Array.isArray(state.assumptions) ? state.assumptions : [])
      .filter((a) => String(a?.text || '').trim())
      .map((a, i) => ({ id: String(a.id || `a-${i + 1}`).trim(), text: String(a.text).trim() })),
    roles: {
      solver: { provider: String(state.solver?.provider || ''), model: String(state.solver?.model || '') },
      verifier: { provider: String(state.verifier?.provider || ''), model: String(state.verifier?.model || '') },
    },
    budgets: { ...defaultBudgetsForKind(state.taskKind), ...(state.budgets || {}) },
    review: state.review || defaultReviewForKind(state.taskKind), tool_profile: 'solve/1',
    ask_before_running: Boolean(state.askBeforeRunning),
    work_together: Boolean(state.workTogether),
    expected_revision: state.phase === 'revising' ? (state.editRevision ?? state.setup?.revision ?? 0) : (state.setup?.revision || 0),
    reasoning_effort: state.solverEffort || null,
  };
}

function clipBalancedMath(stmt, maxChars = 95) {
  if (stmt.length <= maxChars + 1) return stmt;
  let cut = stmt.slice(0, maxChars);
  let inMath = false;
  let delimLen = 0;
  let lastOpenIdx = -1;
  for (let i = 0; i < cut.length; i += 1) {
    if (cut[i] === '\\') { i += 1; continue; }
    if (cut[i] !== '$') continue;
    const isDouble = cut[i + 1] === '$';
    const tokLen = isDouble ? 2 : 1;
    if (!inMath) {
      inMath = true;
      delimLen = tokLen;
      lastOpenIdx = i;
      i += tokLen - 1;
    } else if (delimLen === 2 && isDouble) {
      inMath = false;
      delimLen = 0;
      lastOpenIdx = -1;
      i += 1;
    } else if (delimLen === 1) {
      inMath = false;
      delimLen = 0;
      lastOpenIdx = -1;
    }
  }
  if (inMath && lastOpenIdx >= 0) {
    cut = cut.slice(0, lastOpenIdx).replace(/\s+$/, '');
  } else if (cut.endsWith('\\') && !cut.endsWith('\\\\')) {
    cut = cut.slice(0, -1);
  }
  return cut ? `${cut}…` : '…';
}

export function summarizeCollapsedSetup(setup) {
  if (!setup) return 'No setup recorded yet.';
  const kindMeta = TASK_KINDS.find((k) => k.id === setup.task_kind);
  const kindLabel = kindMeta ? kindMeta.label : String(setup.task_kind || 'Solve');
  const rev = setup.revision ? `rev ${setup.revision}` : 'draft';
  const stmt = String(setup.statement || '').replace(/\s+/g, ' ').trim();
  const clipped = clipBalancedMath(stmt, 95);
  const symCount = Array.isArray(setup.symbols) ? setup.symbols.length : 0;
  return `${kindLabel} (${rev}, ${symCount} symbol${symCount === 1 ? '' : 's'}): ${clipped}`;
}

export function buildLocalGivenPreviewSteps(payload) {
  const out = [];
  const pushGiven = (summary, details) => out.push({
    entry_id: `e-${out.length + 1}`, entry_type: 'assumption', summary, details, origin: 'setup',
    badge: { label: TIER_GIVEN_WORD, provenance_tag: 'you', grade: 'user_statement', border: 'plain', flags: [] },
  });
  if (payload.conventions) pushGiven('Setup conventions', payload.conventions);
  if (payload.symbols?.length) pushGiven('Symbol assumptions', payload.symbols.map((s) => `${s.name}: ${s.assumptions.join(', ')}`).join('; '));
  for (const a of payload.assumptions || []) pushGiven(`Assumption (${a.id})`, a.text);
  return out;
}

export function isGivenSetupStep(s) {
  if (!s || s.superseded_by) return false;
  const origin = String(s.origin || '').trim().toLowerCase();
  if (origin === 'setup' || origin === 'given' || origin === 'user' || origin === 'handoff' || origin === 'inherited') return true;
  if (origin === 'solver' || origin === 'worker') return false;
  return s.badge?.own === 'given' || s.badge?.label === 'Given';
}

export function isCitedReferenceStep(step) {
  if (!step || typeof step !== 'object') return false;
  if (step.entry_type === 'reference_lookup' && step.source_ref) return true;
  const own = String(step.badge?.own || '').trim().toLowerCase();
  const label = String(step.badge?.label || '').trim().toLowerCase();
  return own === 'cited' || label === 'found' || label === 'cited';
}
