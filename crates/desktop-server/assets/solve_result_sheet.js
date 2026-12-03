// Solve Result Sheet rendering, final-answer closure helpers, and parameter-based criterion descriptions.
// Extracted from `solve_steps.js` (keeping every source file <= 600 lines).
// Zero `innerHTML` writes; every untrusted string uses `textContent` only.

import { renderRichBlock, renderRichInline } from './rich_render.js';
import { SOLVE_TIER_LABELS, createSolveBadgeGroup, normalizeSolveTier } from './solve_badges.js';
import { renderClaimFormula } from './solve_exprs.js';
import { BORDER_SOLID, createBadge, formatModelText } from './ui_badge.js';

// Owner decisions (`00-overview.md` 3.3, `solve.md` 3 & 5.5, R15).
export const DONE_LABEL = 'Done';
export const DONE_OPEN_ITEMS_LABEL = 'Done with open items';
export const NOT_DONE_LABEL = 'Not done';

function makeText(doc, text) {
  if (typeof doc?.createTextNode === 'function') return doc.createTextNode(text);
  return el(doc, 'span', '', text);
}

function el(doc, tag, className, text) {
  const node = doc.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function renderRich(node, text, katex, block = false) {
  const kx = katex ?? globalThis.window?.katex;
  if (typeof kx?.renderToString === 'function') (block ? renderRichBlock : renderRichInline)(node, text, { katex: kx });
  else node.textContent = String(text ?? '');
}

function formatSafeWeakestTier(rawTier) {
  const raw = String(rawTier || '').trim();
  if (!raw) return SOLVE_TIER_LABELS.unchecked;
  const key = raw.toLowerCase();
  if (Object.prototype.hasOwnProperty.call(SOLVE_TIER_LABELS, key)) return SOLVE_TIER_LABELS[key];
  if (/\b(verified|proved|new|novel)\b/i.test(raw)) return SOLVE_TIER_LABELS.unchecked;
  return raw;
}

function formatSafeRequiredTier(rawTier) {
  const raw = String(rawTier || '').trim();
  if (!raw) return SOLVE_TIER_LABELS.unchecked;
  const key = raw.toLowerCase();
  if (Object.prototype.hasOwnProperty.call(SOLVE_TIER_LABELS, key)) return SOLVE_TIER_LABELS[key];
  if (/\b(verified|proved|new|novel)\b/i.test(raw)) return SOLVE_TIER_LABELS.unchecked;
  return raw;
}

/**
 * Compute all `entry_id`s reachable backwards from `finalEntryId` over `depends_on`
 * and `derived_depends_on` (including `finalEntryId` itself if present in `steps`).
 */
export function computeFinalClosureIds(steps = [], finalEntryId = null) {
  if (!finalEntryId) return new Set();
  const byId = new Map();
  for (const s of Array.isArray(steps) ? steps : []) {
    if (s && s.entry_id) byId.set(String(s.entry_id), s);
  }
  const visited = new Set();
  const stack = [String(finalEntryId)];
  while (stack.length > 0) {
    const id = stack.pop();
    if (!id || visited.has(id)) continue;
    const step = byId.get(id);
    if (!step) continue;
    visited.add(id);
    const deps = [
      ...(Array.isArray(step.depends_on) ? step.depends_on : []),
      ...(Array.isArray(step.derived_depends_on) ? step.derived_depends_on : []),
    ];
    for (const dep of deps) {
      const depId = String(dep || '');
      if (depId && !visited.has(depId)) stack.push(depId);
    }
  }
  return visited;
}

/**
 * Rule R15: "Done" without "with open items" is reachable ONLY when `done.status === 'finished'`
 * and every recorded criterion has `met === true`.
 */
export function resolveDoneHeading(done, resultSheet = null) {
  if (resultSheet && typeof resultSheet === 'object' && resultSheet.done === false) {
    return String(resultSheet.status_line || '').trim() || NOT_DONE_LABEL;
  }
  if (!done || typeof done !== 'object') return NOT_DONE_LABEL;
  const criteria = Array.isArray(resultSheet?.criteria)
    ? resultSheet.criteria
    : (Array.isArray(done.criteria) ? done.criteria : []);
  const allMet = criteria.every((c) => Boolean(c && c.met === true));
  const status = String(resultSheet?.status || done.status || '');
  return status === 'finished' && allMet ? DONE_LABEL : DONE_OPEN_ITEMS_LABEL;
}

/**
 * Format a criterion strictly from its `kind`, `params`, and `evidence` (never raw IDs).
 * Shows "Different model" ONLY when `require_different_model === true`.
 */
export function describeCriterion(crit, setupCriteria = []) {
  if (!crit || typeof crit !== 'object') return 'Criterion';
  const setupMatch = Array.isArray(setupCriteria)
    ? setupCriteria.find((sc) => sc && String(sc.id || '') === String(crit.id || ''))
    : null;
  const ev = crit.evidence && typeof crit.evidence === 'object' ? crit.evidence : {};
  const params = crit.params && typeof crit.params === 'object'
    ? crit.params
    : (setupMatch?.params && typeof setupMatch.params === 'object' ? setupMatch.params : {});
  const kind = String(crit.kind || ev.kind || setupMatch?.kind || '').trim();
  const reqDiff = (ev.require_different_model !== undefined
    ? ev.require_different_model
    : params.require_different_model) === true;
  const rawTier = ev.required ?? params.tier ?? '';
  const tierLabel = rawTier ? formatSafeRequiredTier(rawTier) : '';
  const reRooted = Array.isArray(ev.re_rooted_past_active_final) && ev.re_rooted_past_active_final.length > 0
    ? ` (re-rooted past active final: ${ev.re_rooted_past_active_final.join(', ')})`
    : '';
  const droppedSuffix = Array.isArray(ev.unverified_dropped_dependencies) && ev.unverified_dropped_dependencies.length > 0
    ? ` (unverified dropped dependencies: ${ev.unverified_dropped_dependencies.join(', ')})`
    : '';

  switch (kind) {
    case 'final_tier_at_least': {
      const targetDesc = reqDiff
        ? `Different model review (${tierLabel || SOLVE_TIER_LABELS.model_agreed})`
        : `at least ${tierLabel || SOLVE_TIER_LABELS.unchecked}`;
      return `Final answer: ${targetDesc}${reRooted}${droppedSuffix}`;
    }
    case 'closure_tier_at_least': {
      const targetDesc = reqDiff
        ? `Different model review (${tierLabel || SOLVE_TIER_LABELS.model_agreed})`
        : `at least ${tierLabel || SOLVE_TIER_LABELS.unchecked}`;
      return `All closure steps: ${targetDesc}${reRooted}${droppedSuffix}`;
    }
    case 'named_check_passed': {
      const checkName = String(ev.check || params.check || 'check').trim();
      const onScope = String(ev.on || params.on || 'final').trim();
      const scopeText = onScope === 'all_results' ? 'on all result steps' : 'on final answer';
      return `Check "${checkName}" passed (${scopeText})${reRooted}`;
    }
    case 'no_open_flags':
      return `No unacknowledged assumptions or open flags${reRooted}`;
    case 'user_confirms': {
      const text = String(ev.text || params.text || '').trim();
      return `${text || 'User confirmation required'}${reRooted}`;
    }
    default:
      return `Check criterion${reRooted}`;
  }
}

function countActiveTiers(steps) {
  const counts = new Map();
  for (const s of Array.isArray(steps) ? steps : []) {
    if (!s || s.superseded_by) continue;
    const tier = s.badge?.stale ? 'stale' : normalizeSolveTier(s.badge?.own || s.badge?.effective);
    counts.set(tier, (counts.get(tier) || 0) + 1);
  }
  return counts;
}

function collectOutsideFinalSummary(steps, closureIds, finalEntryId, doneHistory, finalSeq = NaN) {
  const activeOutside = (Array.isArray(steps) ? steps : []).filter(
    (s) => s && !s.superseded_by && !closureIds.has(String(s.entry_id)),
  );
  if (activeOutside.length === 0) return null;

  const historyFinals = new Set(
    (Array.isArray(doneHistory) ? doneHistory : [])
      .map((d) => String(d?.final_entry_id || ''))
      .filter((id) => id && id !== String(finalEntryId || '')),
  );
  const assumedOutside = [];
  const priorFinalsOutside = [];
  const newerFinalsOutside = [];
  for (const s of activeOutside) {
    const id = String(s.entry_id);
    const ownTier = normalizeSolveTier(s.badge?.own);
    if (ownTier === 'assumed_by_model') assumedOutside.push(id);
    if (s.entry_type !== 'final_answer' && !historyFinals.has(id)) continue;
    // F7: a final recorded after the evaluated final is newer, never "earlier".
    if (Number(s.seq) > finalSeq) newerFinalsOutside.push(id);
    else priorFinalsOutside.push(id);
  }
  return { activeOutside, assumedOutside, priorFinalsOutside, newerFinalsOutside };
}

export function renderSolveResultSheet(doc, view, handleMap, opts = {}) {
  const done = view?.done;
  if (!done || typeof done !== 'object') return null;

  const resultSheet = view?.result_sheet && typeof view.result_sheet === 'object' ? view.result_sheet : null;
  const effectiveStatus = String(resultSheet?.status || done.status || '');
  const sheet = el(doc, 'section', 'solve-result-sheet');
  sheet.setAttribute('data-testid', 'solve-result-sheet');
  sheet.setAttribute('data-done-status', effectiveStatus);

  const head = el(doc, 'div', 'solve-result-head');
  const liveStatusLine = String(resultSheet?.status_line || '').trim();
  const headingText = liveStatusLine || resolveDoneHeading(done, resultSheet);
  const title = el(doc, 'h3', 'solve-result-title', headingText);
  title.setAttribute('data-testid', 'solve-done-heading');
  head.append(title);

  const steps = Array.isArray(view.steps) ? view.steps : [];
  // F7: the live sheet evaluates the newest active final, which may be newer than `solve.done`.
  const liveFinalId = resultSheet && resultSheet.done !== false ? String(resultSheet.final_entry_id || '') : '';
  const finalEntryId = liveFinalId || (done.final_entry_id ? String(done.final_entry_id) : '');
  const finalStep = steps.find((s) => String(s?.entry_id) === finalEntryId) || null;
  if (finalStep?.badge) {
    head.append(createSolveBadgeGroup(finalStep.badge, {
      document: doc, onBadgeClick: () => opts.onOpenWhy?.(finalStep), onSelectStep: opts.onSelectStep,
    }));
  }
  const lockedTarget = resultSheet?.locked_target && typeof resultSheet.locked_target === 'object'
    ? resultSheet.locked_target
    : (view?.locked_target && typeof view.locked_target === 'object' ? view.locked_target : null);
  if (lockedTarget) {
    const origin = String(lockedTarget.origin || 'user_setup').trim();
    const label = origin === 'cited_source'
      ? 'Target locked from cited source'
      : 'Target locked from setup';
    const pill = el(doc, 'span', 'solve-locked-target-pill', label);
    pill.setAttribute('data-testid', 'solve-locked-target');
    pill.setAttribute('data-target-origin', origin);
    if (lockedTarget.extracted_target_expr) {
      pill.title = String(lockedTarget.extracted_target_expr);
    }
    head.append(pill);
  }
  sheet.append(head);

  // R5: render final answer formulas strictly from solve.expr handles, never step.latex.
  // Fall back to finalStep.summary when the final step has no claims.
  if (finalStep && Array.isArray(finalStep.claims) && finalStep.claims.length > 0) {
    const ansBox = el(doc, 'div', 'solve-result-answer');
    ansBox.setAttribute('data-testid', 'solve-result-answer');
    for (const claim of finalStep.claims) {
      const row = el(doc, 'div', 'solve-claim-formula');
      renderClaimFormula(row, claim, handleMap, opts.katex, { display: true });
      ansBox.append(row);
    }
    sheet.append(ansBox);
  } else if (finalStep && String(finalStep.summary || '').trim()) {
    const ansBox = el(doc, 'div', 'solve-result-answer');
    ansBox.setAttribute('data-testid', 'solve-result-answer');
    const ansSum = el(doc, 'p', 'solve-result-answer-summary');
    renderRich(ansSum, String(finalStep.summary).trim(), opts.katex);
    ansBox.append(ansSum);
    sheet.append(ansBox);
  }

  const isFinalStaleOrSuperseded = Boolean(finalStep?.badge?.stale || finalStep?.superseded_by);
  const isNotDoneSheet = resultSheet?.done === false || /^Not done\b/i.test(liveStatusLine);
  const criteria = Array.isArray(resultSheet?.criteria)
    ? resultSheet.criteria
    : (isNotDoneSheet || isFinalStaleOrSuperseded ? [] : (Array.isArray(done.criteria) ? done.criteria : []));
  const setupCriteria = Array.isArray(view?.setup?.done) ? view.setup.done : [];
  if (criteria.length > 0) {
    const list = el(doc, 'ul', 'solve-result-criteria');
    list.setAttribute('data-testid', 'solve-result-criteria');
    for (const crit of criteria) {
      const li = el(doc, 'li', 'solve-result-criterion');
      li.setAttribute('data-criterion-id', String(crit?.id || ''));
      li.setAttribute('data-met', String(Boolean(crit?.met)));
      const critName = el(doc, 'span', 'solve-criterion-name');
      renderRich(critName, describeCriterion(crit, setupCriteria), opts.katex);
      li.append(
        createBadge({ text: crit?.met ? 'Met' : 'Open', icon: crit?.met ? 'check' : 'warn', tone: crit?.met ? 'ok' : 'warn', border: BORDER_SOLID }),
        critName,
      );
      list.append(li);
    }
    sheet.append(list);
  }

  const rests = resultSheet?.rests_on || done.rests_on || {};
  const assumed = Array.isArray(rests.assumed_by_model) ? rests.assumed_by_model : [];
  const weakest = Array.isArray(rests.weakest) ? rests.weakest : [];
  if (assumed.length > 0 || weakest.length > 0) {
    const restsSec = el(doc, 'div', 'solve-result-rests');
    restsSec.setAttribute('data-testid', 'solve-result-rests');
    restsSec.append(el(doc, 'strong', 'solve-subhead', 'Rests on'), makeText(doc, ': '));
    const errBox = el(doc, 'div', 'solve-error-banner');
    errBox.hidden = true;
    errBox.setAttribute('role', 'alert');
    for (const eid of assumed) {
      const row = el(doc, 'div', 'solve-rests-item');
      const jump = el(doc, 'button', 'solve-step-link', `${eid} (assumed by model)`);
      jump.type = 'button';
      jump.addEventListener('click', () => opts.onSelectStep?.(String(eid)));
      row.append(jump);
      const targetStep = steps.find((s) => String(s?.entry_id) === String(eid));
      if (targetStep && typeof opts.onAck === 'function') {
        const ackBtn = el(doc, 'button', 'pill-btn sm', `Acknowledge ${eid}`);
        ackBtn.type = 'button';
        ackBtn.setAttribute('data-ack-assumption', String(eid));
        ackBtn.addEventListener('click', () => {
          errBox.hidden = true;
          try {
            const p = opts.onAck(targetStep, {
              entry_id: targetStep.entry_id, kind: 'assumption', entry_sha256: targetStep.entry_sha256,
            });
            if (p && typeof p.then === 'function') {
              p.catch((err) => { errBox.textContent = String(err?.message || err || 'Ack failed'); errBox.hidden = false; });
            }
          } catch (err) { errBox.textContent = String(err?.message || err || 'Ack failed'); errBox.hidden = false; }
        });
        row.append(ackBtn);
      }
      if (targetStep && typeof opts.onOpenWhy === 'function') {
        const srcBtn = el(doc, 'button', 'pill-btn sm', 'Attach source');
        srcBtn.type = 'button';
        srcBtn.setAttribute('data-attach-assumption', String(eid));
        srcBtn.addEventListener('click', () => opts.onOpenWhy(targetStep));
        row.append(srcBtn);
      }
      restsSec.append(row);
    }
    let weakestCount = 0;
    for (const w of weakest) {
      if (!w?.entry_id) continue;
      if (weakestCount > 0) restsSec.append(makeText(doc, ', '));
      const wStep = steps.find((s) => String(s?.entry_id) === String(w.entry_id));
      const tierText = wStep?.superseded_by
        ? 'superseded'
        : (wStep?.badge?.stale ? SOLVE_TIER_LABELS.stale : formatSafeWeakestTier(w.tier));
      const btn = el(doc, 'button', 'solve-step-link', `${w.entry_id} (${tierText})`);
      btn.type = 'button';
      btn.addEventListener('click', () => opts.onSelectStep?.(String(w.entry_id)));
      restsSec.append(btn);
      weakestCount += 1;
    }
    restsSec.append(errBox);
    sheet.append(restsSec);
  }

  // Restrict "Own checks" counts strictly to active steps inside the final closure when available.
  const hasFinalInSteps = Boolean(finalEntryId) && steps.some((s) => String(s?.entry_id) === finalEntryId);
  const closureIds = hasFinalInSteps ? computeFinalClosureIds(steps, finalEntryId) : new Set();
  const countedSteps = hasFinalInSteps
    ? steps.filter((s) => s && closureIds.has(String(s.entry_id)))
    : steps;

  // R22: only list tiers with count > 0 so "Verified" never appears when count === 0.
  const countParts = [];
  for (const [tier, count] of countActiveTiers(countedSteps).entries()) {
    if (count > 0 && SOLVE_TIER_LABELS[tier]) countParts.push(`${count} ${SOLVE_TIER_LABELS[tier]}`);
  }
  if (countParts.length > 0) sheet.append(el(doc, 'p', 'solve-result-counts', `Own checks: ${countParts.join(', ')}.`));

  if (hasFinalInSteps) {
    const outside = collectOutsideFinalSummary(steps, closureIds, finalEntryId, view?.done_history, Number(finalStep?.seq));
    if (outside) {
      const outsideIds = outside.activeOutside.map((s) => String(s.entry_id)).join(', ');
      const parts = [`${outside.activeOutside.length} active step${outside.activeOutside.length === 1 ? '' : 's'} not used by the final answer (${outsideIds})`];
      if (outside.assumedOutside.length > 0) {
        parts.push(`unacknowledged model assumption${outside.assumedOutside.length === 1 ? '' : 's'} outside closure: ${outside.assumedOutside.join(', ')}`);
      }
      if (outside.priorFinalsOutside.length > 0) {
        parts.push(`earlier final answer${outside.priorFinalsOutside.length === 1 ? '' : 's'} outside closure: ${outside.priorFinalsOutside.join(', ')}`);
      }
      if (outside.newerFinalsOutside.length > 0) {
        parts.push(`newer final answer${outside.newerFinalsOutside.length === 1 ? '' : 's'} not yet finished: ${outside.newerFinalsOutside.join(', ')}`);
      }
      const note = el(doc, 'p', 'solve-outside-final-note', parts.join('; '));
      note.setAttribute('data-testid', 'solve-outside-final-note');
      sheet.append(note);
    }
  }

  const droppedDeps = Array.isArray(resultSheet?.dropped_dependencies) && resultSheet.dropped_dependencies.length > 0
    ? resultSheet.dropped_dependencies
    : (Array.isArray(done.dropped_dependencies) ? done.dropped_dependencies : []);
  if (droppedDeps.length > 0) {
    const droppedSec = el(doc, 'div', 'solve-dropped-deps');
    droppedSec.setAttribute('data-testid', 'solve-dropped-deps');
    droppedSec.append(el(doc, 'strong', 'solve-subhead', 'Dropped dependencies from earlier answer'));
    const ul = el(doc, 'ul', 'solve-dropped-deps-list');
    for (const dep of droppedDeps) {
      if (!dep || !dep.entry_id) continue;
      const li = el(doc, 'li', 'solve-dropped-dep-item');
      li.setAttribute('data-entry-id', String(dep.entry_id));
      li.setAttribute('data-requires-verification', String(Boolean(dep.requires_verification)));
      const tierKey = normalizeSolveTier(dep.effective_tier);
      const tierLabel = SOLVE_TIER_LABELS[tierKey] || String(dep.effective_tier || SOLVE_TIER_LABELS.unchecked);
      const statusText = dep.replaced_in_new_closure
        ? 'replaced in new closure'
        : (dep.requires_verification ? 'dropped unverified' : 'dropped');
      const summaryText = String(dep.summary || '').trim();
      const idBtn = el(doc, 'button', 'solve-step-link', String(dep.entry_id));
      idBtn.type = 'button';
      idBtn.addEventListener('click', () => opts.onSelectStep?.(String(dep.entry_id)));
      li.append(
        idBtn,
        makeText(doc, summaryText ? `: ${summaryText} — ` : ' — '),
        el(doc, 'span', 'solve-dropped-dep-tier', tierLabel),
        makeText(doc, ' ('),
        el(doc, 'span', 'solve-dropped-dep-status', statusText),
        makeText(doc, ')'),
      );
      ul.append(li);
    }
    droppedSec.append(ul);
    sheet.append(droppedSec);
  }

  const rawSummary = String(done.summary_markdown || '').trim();
  const fallbackSummary = !rawSummary && finalStep && (!Array.isArray(finalStep.claims) || finalStep.claims.length === 0)
    ? String(finalStep.summary || '').trim()
    : '';
  const summaryText = rawSummary || fallbackSummary;
  const openItems = Array.isArray(done.open_items) ? done.open_items.filter((x) => String(x || '').trim()) : [];
  const narrativeStale = Boolean(done.narrative_stale);
  const narrativeTierLabel = SOLVE_TIER_LABELS[done.narrative_tier] || done.narrative_tier || 'earlier';
  // F7: a newer final may headline the sheet; name the final this narrative was written for.
  const narrativeFinal = done.narrative_final_entry_id ? ` for final ${done.narrative_final_entry_id}` : '';
  const narrativeHost = narrativeStale && (summaryText || openItems.length > 0)
    ? el(doc, 'div', 'solve-narrative-stale')
    : sheet;
  if (narrativeHost !== sheet) narrativeHost.setAttribute('data-testid', 'solve-narrative-stale');

  if (summaryText) {
    const sumWrap = el(
      doc,
      'div',
      narrativeStale ? 'solve-result-summary-wrap solve-narrative-stale' : 'solve-result-summary-wrap',
    );
    const sumSubhead = narrativeStale
      ? `Summary (written by model${narrativeFinal} when the result was ${narrativeTierLabel}; the result has changed since)`
      : 'Summary (written by model)';
    sumWrap.append(el(doc, 'strong', 'solve-subhead', sumSubhead));
    const sumEl = el(doc, 'div', 'solve-result-summary rich-prose');
    sumEl.setAttribute('data-testid', 'solve-result-summary');
    renderRich(sumEl, formatModelText(summaryText, { isVerdict: false }), opts.katex, true);
    sumWrap.append(sumEl);
    narrativeHost.append(sumWrap);
  }

  if (openItems.length > 0) {
    const openSec = el(
      doc,
      'div',
      narrativeStale ? 'solve-result-open-items solve-narrative-stale' : 'solve-result-open-items',
    );
    openSec.setAttribute('data-testid', 'solve-result-open-items');
    openSec.append(el(
      doc,
      'strong',
      'solve-subhead',
      narrativeStale ? `Open items at that time (written by model${narrativeFinal})` : 'Open items (written by model)',
    ));
    const ul = el(doc, 'ul', 'solve-result-open-items-list');
    for (const item of openItems) {
      const li = el(doc, 'li', 'solve-result-open-item');
      renderRich(li, String(item).trim(), opts.katex);
      ul.append(li);
    }
    openSec.append(ul);
    narrativeHost.append(openSec);
  }
  if (narrativeHost !== sheet) sheet.append(narrativeHost);
  return sheet;
}
