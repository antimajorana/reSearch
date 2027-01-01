// Extracted Solve role/model constants and helpers from `solve_state.js` so both
// `solve_state.js` and `solve_why.js` stay well below 600 lines. Zero DOM/HTML writes.

export const TASK_KINDS = Object.freeze([
  Object.freeze({ id: 'calculate', label: 'Calculate' }),
  Object.freeze({ id: 'prove', label: 'Prove' }),
  Object.freeze({ id: 'check_derivation', label: 'Check a derivation' }),
]);
// Owner decision `00-overview.md` 8.3 question 9 & `solve.md` D21.
export const PROVE_PROSE_NOTICE =
  'a proof in prose is reviewed by a model; only calculations are computed';
// `solve.md` section 2 & D2.
export const SAME_MODEL_WARNING = 'Same model: reviews will be labelled as weaker';
export const SAME_MODEL_DETAIL =
  'The same model will review its own work — prose reviews are labelled "Model agreed (same model)", not independent review. Pick or connect a second model for independent verification.';
export const SOLVE_PROVIDERS_HINT =
  'Solver and Verifier can each use any signed-in provider (including Claude Code, Codex CLI, and Antigravity), API keys, ChatGPT, or Ollama.';
// `00-overview.md` 5.1: works with zero model connected.
export const NO_MODEL_BANNER =
  'You can save a problem and rerun past checks offline. Connect a model to solve it.';
// Owner clarification 2026-11-26 (`00-overview.md` 2.10, S2 `solve_badge.rs`).
export const TIER_VERIFIED_WORD = 'Verified';
export const TIER_NUMERIC_WORD = 'Numerically checked';
export const TIER_MODEL_AGREED_WORD = 'Model agreed';
export const TIER_GIVEN_WORD = 'Given';
export const ASK_BEFORE_RUNNING_LABEL = 'Ask before running';
export const SOLVE_BUDGETS_BY_KIND = Object.freeze({
  calculate: Object.freeze({
    max_model_calls: 24, max_wall_minutes: 10, max_model_calls_per_leg: 16, max_review_loops: 2, max_gate_bounces: 2,
  }),
  prove: Object.freeze({
    max_model_calls: 60, max_wall_minutes: 30, max_model_calls_per_leg: 48, max_review_loops: 6, max_gate_bounces: 3,
  }),
  check_derivation: Object.freeze({
    max_model_calls: 60, max_wall_minutes: 30, max_model_calls_per_leg: 48, max_review_loops: 6, max_gate_bounces: 3,
  }),
});
export const DEFAULT_SOLVE_REVIEW_BY_KIND = Object.freeze({
  calculate: 'final_only',
  prove: 'prose_only',
  check_derivation: 'prose_only',
});
export const DEFAULT_SOLVE_BUDGETS = SOLVE_BUDGETS_BY_KIND.prove;

export function defaultBudgetsForKind(kind) {
  const key = String(kind || 'calculate');
  const src = SOLVE_BUDGETS_BY_KIND[key] || SOLVE_BUDGETS_BY_KIND.calculate;
  return { ...src };
}

export function defaultReviewForKind(kind) {
  const key = String(kind || 'calculate');
  return DEFAULT_SOLVE_REVIEW_BY_KIND[key] || 'final_only';
}
export const SYMBOL_ASSUMPTION_PRESETS = Object.freeze([
  'real', 'real, positive', 'positive', 'integer', 'complex', 'nonzero',
]);

export function canonicalProviderFamily(raw) {
  const norm = String(raw || '').trim().toLowerCase();
  if (['anthropic', 'anthropic-messages', 'claude-cli', 'claude'].includes(norm)) return 'anthropic';
  if (['openai', 'openai-chat', 'chatgpt', 'chatgpt-responses', 'codex-cli', 'codex'].includes(norm)) return 'openai';
  if (['gemini', 'gemini-generate-content', 'google', 'antigravity'].includes(norm)) return 'gemini';
  if (['ollama', 'ollama-chat'].includes(norm)) return 'ollama';
  return norm;
}

export function isValidRole(role) { return Boolean(String(role?.provider || '').trim()); }

export function isSameModelSelection(solver, verifier, connectedModels = null) {
  let sp = String(solver?.provider || '').trim().toLowerCase();
  let sm = String(solver?.model || '').trim().toLowerCase();
  const vp = String(verifier?.provider || '').trim().toLowerCase();
  const vm = String(verifier?.model || '').trim().toLowerCase();
  if ((!sp || !sm) && Array.isArray(connectedModels) && connectedModels.length === 1) {
    sp = String(connectedModels[0]?.provider || '').trim().toLowerCase();
    sm = String(connectedModels[0]?.model || '').trim().toLowerCase();
  }
  if (!sp || !sm) return false;
  if (!vp || !vm) return true;
  return canonicalProviderFamily(sp) === canonicalProviderFamily(vp) && sm === vm;
}

export function pickDistinctVerifierModel(solver, connectedModels) {
  const list = (Array.isArray(connectedModels) ? connectedModels : [])
    .filter((m) => isValidRole(m) && String(m?.model || '').trim());
  const sp = String(solver?.provider || '').trim();
  const sm = String(solver?.model || '').trim();
  if (list.length === 0 || ((!sp || !sm) && list.length <= 1)) return null;
  const eff = sp && sm ? { provider: sp, model: sm } : { provider: String(list[0].provider), model: String(list[0].model) };
  const fam = canonicalProviderFamily(eff.provider);
  const mod = eff.model.toLowerCase();
  const diffProv = list.find((m) => canonicalProviderFamily(m.provider) !== fam);
  if (diffProv) return { provider: String(diffProv.provider), model: String(diffProv.model) };
  const diffMod = list.find((m) => !(canonicalProviderFamily(m.provider) === fam && String(m.model).trim().toLowerCase() === mod));
  return diffMod ? { provider: String(diffMod.provider), model: String(diffMod.model) } : null;
}

/**
 * F18: the default (untouched) verifier as one order-independent function of the solver, the
 * connected models and the server's suggested verifier (Agents-tab setting). The suggestion is
 * honoured when it is from another provider family; otherwise the first connected model of
 * another family wins. Returns null when nothing better is known (callers keep what they have).
 */
export function defaultVerifierFor(solver, connectedModels, preferred = null) {
  const list = Array.isArray(connectedModels) ? connectedModels : [];
  const pref = isValidRole(preferred) && String(preferred?.model || '').trim()
    ? { provider: String(preferred.provider), model: String(preferred.model) } : null;
  const prefConnected = Boolean(pref) && (list.length === 0
    || list.some((m) => String(m?.provider) === pref.provider && String(m?.model) === pref.model));
  const solverKnown = Boolean(String(solver?.provider || '').trim());
  if (prefConnected && solverKnown && canonicalProviderFamily(pref.provider) !== canonicalProviderFamily(solver.provider)) return pref;
  return pickDistinctVerifierModel(solver, list) || (prefConnected ? pref : null);
}

export function resolveAutoApproveFlag(src, fallback) {
  if (typeof src?.auto_approve_tools === 'boolean') return src.auto_approve_tools;
  if (typeof src?.approval_grants?.auto_approve_tools === 'boolean') return src.approval_grants.auto_approve_tools;
  return Boolean(fallback);
}

export function defaultTargetForKind(taskKind) {
  if (taskKind === 'prove') return { description: 'Proof of the statement', form: 'proof' };
  if (taskKind === 'check_derivation') return { description: 'Per-step verdict for the supplied derivation', form: 'per_step_verdict' };
  return { description: 'Final calculated expression', form: 'closed_form' };
}

const TIER_NAMES = Object.freeze({
  verified: TIER_VERIFIED_WORD, checked_numerically: TIER_NUMERIC_WORD,
  model_agreed: TIER_MODEL_AGREED_WORD, checked_by_you: 'Checked by you',
  model_agreed_same_model: 'Model agreed (same model)',
});

export function defaultCriteriaForKind(taskKind, allowNumericTarget = false) {
  const tier = allowNumericTarget ? 'checked_numerically' : 'verified';
  if (taskKind === 'prove') return [
    { id: 'final_different_model_review', kind: 'final_tier_at_least', params: { tier: 'model_agreed', require_different_model: true }, enabled: true },
    { id: 'closure_model_agreed', kind: 'closure_tier_at_least', params: { tier: 'model_agreed', require_different_model: true }, enabled: true },
    { id: 'no_open_flags', kind: 'no_open_flags', params: {}, enabled: true },
  ];
  if (taskKind === 'check_derivation') return [
    { id: 'closure_checked', kind: 'closure_tier_at_least', params: { tier }, enabled: true },
    { id: 'no_open_flags', kind: 'no_open_flags', params: {}, enabled: true },
    { id: 'confirm_transcriptions', kind: 'user_confirms', params: { text: 'Confirm side-by-side TeX transcriptions' }, enabled: true },
  ];
  return [
    { id: 'final_result_tier', kind: 'final_tier_at_least', params: { tier }, enabled: true },
    { id: 'closure_model_agreed', kind: 'closure_tier_at_least', params: { tier: 'model_agreed' }, enabled: true },
    { id: 'no_open_flags', kind: 'no_open_flags', params: {}, enabled: true },
  ];
}

export function formatTierName(rawTier) {
  const key = String(rawTier || '').trim();
  return TIER_NAMES[key] || (key || 'Unchecked');
}

export function formatCriterionLabel(criterion) {
  if (!criterion || typeof criterion !== 'object') return '';
  const p = criterion.params || {};
  if (criterion.kind === 'final_tier_at_least') {
    if (p.require_different_model) return `Final result is ${formatTierName(p.tier)} by a different model`;
    return p.tier === 'checked_numerically' ? `Final result is ${TIER_VERIFIED_WORD} or ${TIER_NUMERIC_WORD}` : `Final result is ${formatTierName(p.tier)}`;
  }
  if (criterion.kind === 'closure_tier_at_least') {
    if (p.require_different_model) return `Everything it rests on is at least ${formatTierName(p.tier)} (different model)`;
    return p.tier === 'checked_numerically' ? `Every step it rests on is ${TIER_VERIFIED_WORD} or ${TIER_NUMERIC_WORD}` : `Everything it rests on is at least ${formatTierName(p.tier)}`;
  }
  if (criterion.kind === 'named_check_passed') {
    const extra = p.expression ? ` (${p.expression}${p.order_variable ? `, order ${p.order_variable}^${p.order_power ?? 1}` : ''})` : '';
    return `Named check \`${String(p.check || 'check')}\` passes${extra}`;
  }
  if (criterion.kind === 'no_open_flags') return 'No unacknowledged model assumptions or open flags';
  if (criterion.kind === 'user_confirms') return String(p.text || 'User confirmation required');
  return 'Check criterion';
}

export function classifyCheckReason(evidence, formatMetricValue) {
  if (!evidence || typeof evidence !== 'object') return null;
  if (evidence.counterexample != null && evidence.counterexample !== '') {
    return { kind: 'counterexample', label: 'Counterexample', text: formatMetricValue(evidence.counterexample) };
  }
  const text = String(evidence.reason ?? evidence.error ?? '').trim();
  if (evidence.timeout === true || /\b(time\s*out|timed\s*out|timeout)\b/i.test(text)) {
    return { kind: 'timeout', label: 'Timeout', text: text || 'check timed out' };
  }
  if (/\b(undecid\w*|cannot\s+decide|indeterminate)\b/i.test(text)) {
    return { kind: 'undecidable', label: 'Undecidable', text };
  }
  return text ? { kind: 'reason', label: 'Reason', text } : null;
}

export function formatReceiptEnv(env) {
  if (!env || typeof env !== 'object') return '';
  const keys = ['python', 'sympy', 'numpy', 'mpmath', 'scipy', ...Object.keys(env)];
  const seen = new Set();
  const parts = [];
  for (const k of keys) {
    if (seen.has(k)) continue;
    seen.add(k);
    const v = env[k];
    if (v != null && v !== '' && typeof v !== 'object') parts.push(`${k} ${String(v)}`);
  }
  return parts.join(' · ');
}

export function parseSourceIdentifier(rawSource) {
  const s = String(rawSource || '').trim();
  if (/^(arxiv:|doi:|inspire:|s2:|openalex:|file:|sha256:|local:|url:|key:)/i.test(s)) return { library_key: s };
  if (/^(\d{4}\.\d{4,5}(v\d+)?|[a-z-]+(\.[a-z]{2})?\/\d{7}(v\d+)?|https?:\/\/)/i.test(s)) {
    return { arxiv_id: s };
  }
  return { source_id: s };
}

const REVIEW_LABELS = Object.freeze({
  final_only: 'Final review', prose_only: 'Prose review', every_step: 'Step review', none: 'No review',
});

export function formatLimitsSummary(state, fullMaxCalls, reviewCount = 1) {
  const calls = Math.max(1, Math.floor(Number(fullMaxCalls) || 24));
  const callsPart = `${calls} call${calls === 1 ? '' : 's'}`;
  if (state?.workTogether) return `Limits · ${callsPart}`;
  const revBase = REVIEW_LABELS[String(state?.review || '')] || 'Final review';
  const count = Math.max(1, Math.floor(Number(reviewCount) || 1));
  return `Limits & review · ${callsPart} · ${count > 1 ? `${revBase} ×${count}` : revBase}`;
}

const DRAFT_PREFIX = 're-search.drafts.';
const DRAFT_MAX_BYTES = 16 * 1024;
const getDraftStorage = () => {
  try {
    return (typeof localStorage !== 'undefined' && localStorage)
      || (typeof globalThis !== 'undefined' && globalThis.localStorage) || null;
  } catch { return null; }
};
const overDraftLimit = (raw) => raw.length > DRAFT_MAX_BYTES
  || (typeof TextEncoder !== 'undefined' && new TextEncoder().encode(raw).length > DRAFT_MAX_BYTES);

export function loadDraft(name) {
  if (!name) return null;
  try {
    const raw = getDraftStorage()?.getItem?.(`${DRAFT_PREFIX}${name}`);
    if (!raw || overDraftLimit(raw)) return null;
    return JSON.parse(raw);
  } catch { return null; }
}

export function saveDraft(name, value) {
  if (!name) return false;
  try {
    const ls = getDraftStorage();
    if (!ls?.setItem) return false;
    if (value == null) { ls.removeItem?.(`${DRAFT_PREFIX}${name}`); return true; }
    const raw = JSON.stringify(value);
    if (!raw || overDraftLimit(raw)) return false;
    ls.setItem(`${DRAFT_PREFIX}${name}`, raw);
    return true;
  } catch { return false; }
}

export function clearDraft(name) {
  if (!name) return;
  try { getDraftStorage()?.removeItem?.(`${DRAFT_PREFIX}${name}`); } catch { /* optional */ }
}

export function loadExploreDraft() {
  const raw = loadDraft('explore');
  if (!raw || typeof raw !== 'object') return null;
  return { ...raw, queries: Array.isArray(raw.queries) ? new Set(raw.queries) : undefined };
}

export function saveExploreDraft(draft) {
  if (!draft || typeof draft !== 'object') return clearDraft('explore');
  const queries = draft.queries instanceof Set ? [...draft.queries] : Array.isArray(draft.queries) ? draft.queries : undefined;
  return saveDraft('explore', { ...draft, ...(queries ? { queries } : { queries: null }) });
}
