// Pure formatting, partitioning, handle-provenance, and triviality helpers extracted
// from `solve_why.js` to keep modules concise (<= 600 lines) with zero `innerHTML`.

export const SOLVE_CHECK_NAMES = Object.freeze([
  'identity_symbolic', 'identity_numeric', 'series_match', 'vanishes_to_order',
  'counterexample_search', 'dimensions', 'limit_case', 'symmetry',
  'conservation', 'convergence', 'matrix_property',
]);

export const EVIDENCE_KEYS = Object.freeze([
  'residual', 'residual_latex', 'guard_points', 'points', 'seed', 'digits',
  'precision', 'tolerance', 'order', 'counterexample', 'dimensions',
  'reason', 'comparison',
]);

export const CHECK_OUTCOMES = Object.freeze({
  pass: Object.freeze({ text: 'Pass', icon: 'check', tone: 'ok' }),
  fail: Object.freeze({ text: 'Fail', icon: 'error', tone: 'err' }),
  inconclusive: Object.freeze({ text: 'Inconclusive', icon: 'warn', tone: 'warn' }),
  not_run: Object.freeze({ text: 'Not run', icon: 'info', tone: 'muted' }),
  trivial: Object.freeze({ text: 'Identical sides (nothing checked)', icon: 'warn', tone: 'warn' }),
});

const CHECK_NAME_LABELS = Object.freeze({
  identity_symbolic: 'Symbolic identity',
  identity_numeric: 'Numeric identity',
  series_match: 'Series match',
  vanishes_to_order: 'Vanishes to order',
  counterexample_search: 'Counterexample search',
  dimensions: 'Dimensional analysis',
  limit_case: 'Limit case',
  symmetry: 'Symmetry',
  conservation: 'Conservation',
  convergence: 'Convergence',
  matrix_property: 'Matrix property',
});

export function formatCheckNameLabel(raw) {
  const clean = String(raw || '').trim();
  if (!clean) return 'Check';
  return CHECK_NAME_LABELS[clean] || clean.replace(/_/g, ' ');
}

export function formatEntryTypeLabel(raw) {
  const clean = String(raw || '').trim();
  if (!clean) return 'step';
  return clean.replace(/_/g, ' ');
}

export function formatMetricValue(val) {
  if (val == null) return '';
  if (typeof val !== 'object') return String(val);
  try { return JSON.stringify(val); } catch { return String(val); }
}

export function partitionStepChecks(step, allChecks = [], currentMathSha = null) {
  const stepEntryId = step?.entry_id ? String(step.entry_id) : null;
  const stepClaimSha = step?.claim_sha256 ? String(step.claim_sha256) : null;
  const mathSha = currentMathSha ? String(currentMathSha) : null;
  const current = [];
  const stale = [];
  for (const check of Array.isArray(allChecks) ? allChecks : []) {
    if (!check || typeof check !== 'object') continue;
    const isCurrent = Boolean(stepClaimSha)
      && check.claim_sha256 === stepClaimSha
      && (!mathSha || check.math_sha256 === mathSha);
    if (isCurrent) {
      current.push(check);
    } else if ((stepEntryId && check.entry_id === stepEntryId)
      || (stepClaimSha && check.claim_sha256 === stepClaimSha)) {
      stale.push(check);
    }
  }
  return { current, stale };
}

export function formatEvidenceSummary(evidence) {
  if (!evidence || typeof evidence !== 'object' || Array.isArray(evidence)) return [];
  const rows = [];
  for (const key of EVIDENCE_KEYS) {
    if (!Object.prototype.hasOwnProperty.call(evidence, key)) continue;
    const raw = evidence[key];
    if (raw == null || raw === '') continue;
    const value = formatMetricValue(raw).trim();
    if (value) rows.push({ key, value });
  }
  return rows;
}

export function collectProducingCodeEntries(step, view, receiptMap) {
  const handlesByKey = new Map();
  for (const h of Array.isArray(view?.handles) ? view.handles : []) {
    if (!h || typeof h !== 'object') continue;
    if (h.handle) handlesByKey.set(String(h.handle), h);
    if (h.name && h.version != null) handlesByKey.set(`${h.name}@${h.version}`, h);
  }
  const callIds = [];
  const pushCall = (cid) => {
    const s = String(cid || '').trim();
    if (s && !callIds.includes(s)) callIds.push(s);
  };
  for (const rr of Array.isArray(step?.receipt_refs) ? step.receipt_refs : []) pushCall(rr?.call_id);
  for (const claim of Array.isArray(step?.claims) ? step.claims : []) {
    pushCall(handlesByKey.get(String(claim?.lhs || ''))?.produced_by?.call_id);
    pushCall(handlesByKey.get(String(claim?.rhs || ''))?.produced_by?.call_id);
  }
  const entries = [];
  for (const cid of callIds) {
    const rec = receiptMap.get(cid);
    const code = typeof rec?.code === 'string' && rec.code.trim() ? rec.code : '';
    if (code) entries.push({ call_id: cid, code });
  }
  return entries;
}

export function resolveCheckClaim(step, check) {
  if (check?.claim_sha256 && step?.claim_sha256 && String(check.claim_sha256) !== String(step.claim_sha256)) {
    return null;
  }
  const claims = Array.isArray(step?.claims) ? step.claims : [];
  const rawIdx = check?.claim_index;
  if (rawIdx == null || rawIdx === '') return null;
  const idx = Number(rawIdx);
  if (!Number.isInteger(idx) || idx < 0 || idx >= claims.length) return null;
  const claim = claims[idx];
  return claim && typeof claim === 'object' ? claim : null;
}

export function getClaimHandleProvenance(claim, handleMap) {
  if (!claim || typeof claim !== 'object') {
    return { lhsKey: '', rhsKey: '', lhsExpr: null, rhsExpr: null, lhsCallId: null, rhsCallId: null };
  }
  const lhsKey = typeof claim.lhs === 'string' ? claim.lhs.trim() : '';
  const rhsKey = typeof claim.rhs === 'string' ? claim.rhs.trim() : '';
  const map = handleMap instanceof Map ? handleMap : null;
  const lhsExpr = lhsKey && map ? map.get(lhsKey) || null : null;
  const rhsExpr = rhsKey && map ? map.get(rhsKey) || null : null;
  const lhsCallId = lhsExpr?.produced_by?.call_id ? String(lhsExpr.produced_by.call_id) : null;
  const rhsCallId = rhsExpr?.produced_by?.call_id ? String(rhsExpr.produced_by.call_id) : null;
  return { lhsKey, rhsKey, lhsExpr, rhsExpr, lhsCallId, rhsCallId };
}

export function formatHandleProvenance(lhsKey, lhsCallId, rhsKey, rhsCallId) {
  const lhsName = lhsKey || '?';
  const rhsName = rhsKey || '?';
  if (lhsCallId && lhsCallId === rhsCallId) {
    return ` (${lhsName} vs ${rhsName}; both from calculation ${lhsCallId.slice(0, 8)})`;
  }
  const lhsDesc = lhsCallId ? `${lhsName} from calculation ${lhsCallId.slice(0, 8)}` : lhsName;
  const rhsDesc = rhsCallId ? `${rhsName} from calculation ${rhsCallId.slice(0, 8)}` : rhsName;
  return ` (${lhsDesc} vs ${rhsDesc})`;
}

function normStr(v) {
  return typeof v === 'string' ? v.trim() : '';
}

function normTex(v) {
  return typeof v === 'string' ? v.trim().replace(/\s+/g, '') : '';
}

export function detectIdenticalSides(check, claim, handleMap) {
  const outcomeKey = String(check?.outcome || '').trim().toLowerCase();
  if (outcomeKey === 'trivial') {
    return { isIdentical: true, reason: 'check reported trivial identical sides' };
  }
  if (!claim || typeof claim !== 'object') return { isIdentical: false, reason: null };
  const { lhsKey, rhsKey, lhsExpr, rhsExpr } = getClaimHandleProvenance(claim, handleMap);
  if (lhsKey && rhsKey && lhsKey === rhsKey) {
    return { isIdentical: true, reason: `both sides reference ${lhsKey}` };
  }
  if (lhsExpr && rhsExpr) {
    const ls = normStr(lhsExpr.unevaluated_srepr_sha256) || normStr(lhsExpr.srepr_sha256);
    const rs = normStr(rhsExpr.unevaluated_srepr_sha256) || normStr(rhsExpr.srepr_sha256);
    if (ls && rs) {
      if (ls === rs) {
        return { isIdentical: true, reason: 'both handles have identical structural SHA-256' };
      }
      return { isIdentical: false, reason: null };
    }
    const lr = normStr(lhsExpr.srepr);
    const rr = normStr(rhsExpr.srepr);
    if (lr && rr && lr === rr) {
      return { isIdentical: true, reason: 'both handles have identical structural representation' };
    }
    const lexpr = normStr(lhsExpr.source_expr);
    const rexpr = normStr(rhsExpr.source_expr);
    if (lexpr && rexpr && lexpr !== rexpr) {
      return { isIdentical: false, reason: null };
    }
    const lt = normTex(lhsExpr.latex);
    const rt = normTex(rhsExpr.latex);
    if (lt && rt && lt === rt) {
      return { isIdentical: true, reason: 'both handles have identical LaTeX' };
    }
    const lp = normStr(lhsExpr.str_preview);
    const rp = normStr(rhsExpr.str_preview);
    if (lp && rp && lp === rp) {
      return { isIdentical: true, reason: 'both handles have identical value preview' };
    }
  }
  return { isIdentical: false, reason: null };
}
