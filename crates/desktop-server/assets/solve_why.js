// Solve "Why?" step provenance & actions popover (package S13b).
// Plain ES module; DOM construction uses createElement and textContent only.

import {
  OWN_CHECK_EQUATIONS_VERIFIED_LINE,
  OWN_CHECK_VERIFIED_LINE,
  SOLVE_TIER_LABELS,
  createSolveBadgeGroup,
  normalizeSolveTier,
} from './solve_badges.js';
import { BORDER_DASHED, BORDER_SOLID, createBadge } from './ui_badge.js';
import { createQuoteChip } from './quote_chip.js';
import { createRememberThisCard } from './lesson_remember.js';
import { classifyCheckReason, formatReceiptEnv, parseSourceIdentifier } from './solve_state_roles.js';
import { buildHandleLookup, renderClaimFormula } from './solve_exprs.js';
import {
  CHECK_OUTCOMES,
  SOLVE_CHECK_NAMES,
  collectProducingCodeEntries,
  detectIdenticalSides,
  formatCheckNameLabel,
  formatEntryTypeLabel,
  formatEvidenceSummary,
  formatMetricValue,
  getClaimHandleProvenance,
  partitionStepChecks,
  resolveCheckClaim,
} from './solve_why_helpers.js';

export { SOLVE_CHECK_NAMES, partitionStepChecks, formatEvidenceSummary };
export const REVIEW_DISABLED_NOTICE =
  'Review with another model is available once verifier review (S14) lands.';
export const RECHECK_CHANGED_WARNING = 'result changed on re-run';

function el(doc, tag, className, text, attrs) {
  const node = doc.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = String(text);
  if (attrs) {
    for (const [k, v] of Object.entries(attrs)) {
      if (v != null) node.setAttribute(k, String(v));
    }
  }
  return node;
}

function fieldEl(doc, tag, className, props = {}, attrs = null) {
  const node = el(doc, tag, className, null, attrs);
  for (const [k, v] of Object.entries(props)) {
    if (v != null) {
      node[k] = v;
      if (k === 'name' || k === 'type') node.setAttribute(k, String(v));
    }
  }
  return node;
}

function clearNode(node) {
  if (typeof node.replaceChildren === 'function') { node.replaceChildren(); return; }
  while (node.firstChild) node.removeChild(node.firstChild);
}

function formatSafeTierLabel(rawTier) {
  const raw = String(rawTier || '').trim();
  if (!raw) return SOLVE_TIER_LABELS.unchecked;
  const key = raw.toLowerCase();
  if (Object.prototype.hasOwnProperty.call(SOLVE_TIER_LABELS, key)) return SOLVE_TIER_LABELS[key];
  if (/\b(verified|proved|new|novel)\b/i.test(raw)) return SOLVE_TIER_LABELS.unchecked;
  return raw;
}

function renderLoweringSection(doc, step, onSelectStep) {
  const badge = step?.badge || {};
  const own = normalizeSolveTier(badge.own);
  const effective = normalizeSolveTier(badge.effective);
  if (own === effective) return null;

  const box = el(doc, 'div', 'solve-why-lowering', null, { 'data-testid': 'solve-why-lowering' });
  const hasProseDetails = String(step?.details || '').trim().length > 0;
  const ownText = own === 'verified' && !badge.stale
    ? (hasProseDetails ? OWN_CHECK_EQUATIONS_VERIFIED_LINE : OWN_CHECK_VERIFIED_LINE)
    : `Own: ${SOLVE_TIER_LABELS[own]}`;
  box.appendChild(el(doc, 'div', 'solve-why-tier-diff', `${ownText} · Effective: ${SOLVE_TIER_LABELS[effective]}`));
  const groups = [
    ['lowered_by', 'Lowered by', badge.lowered_by],
    ['broken_by', 'Broken by', badge.broken_by],
    ['weakest', 'Weakest ancestor', step?.rests_on?.weakest],
    ['assumed_by_model', 'Assumed by model', step?.rests_on?.assumed_by_model],
  ];
  for (const [kind, label, rawItems] of groups) {
    const list = Array.isArray(rawItems) ? rawItems : [];
    if (!list.length) continue;
    const row = el(doc, 'div', 'solve-why-ancestor-row', null, { 'data-ancestor-group': kind });
    row.appendChild(el(doc, 'span', 'solve-why-ancestor-label', `${label}: `));
    for (const item of list) {
      const id = typeof item === 'string' ? item : String(item?.entry_id || '');
      if (!id) continue;
      const suffix = typeof item === 'object' && item?.tier ? ` (${formatSafeTierLabel(item.tier)})` : '';
      const btn = el(doc, 'button', 'solve-step-link', `${id}${suffix}`, {
        type: 'button', 'data-jump-step': id, 'data-ancestor-kind': kind,
      });
      if (typeof onSelectStep === 'function') btn.addEventListener('click', () => onSelectStep(id));
      else btn.disabled = true;
      row.appendChild(btn);
    }
    box.appendChild(row);
  }
  return box;
}

function buildQuoteSpec(step) {
  const sr = step.source_ref;
  const badge = step.badge || {};
  const isOcr = sr.ocr !== undefined
    ? Boolean(sr.ocr)
    : (badge.provenance_tag === 'OCR' || (Array.isArray(badge.flags) && badge.flags.includes('OCR source')));
  return {
    source_id: sr.source_id, path: sr.path, start_line: sr.start_line, end_line: sr.end_line,
    page: sr.page, ocr: isOcr, basis: sr.basis || (isOcr ? 'ocr' : undefined),
    abstract_only: sr.abstract_only, quote: sr.quote ?? sr.excerpt ?? '',
    paper: sr.paper || sr.source_id || sr.path || '',
    evidence_id: sr.evidence_id || (sr.evidence_seq != null ? `xe-${sr.evidence_seq}` : undefined),
    evidence_seq: sr.evidence_seq,
  };
}

export function createSolveWhyPopover(host, props = {}) {
  let currentProps = { ...props };
  const doc = currentProps.document || host?.ownerDocument || document;
  const root = el(doc, 'section', 'solve-why-popover', null, { role: 'dialog', 'data-testid': 'solve-why-popover' });
  let activeForm = null, recheckWarning = null, errorMessage = null, rememberContext = null, correctionDraft = '', lastEntryId = currentProps.step?.entry_id ?? null;
  const expandedCodes = new Set();
  if (host && typeof host.appendChild === 'function') host.appendChild(root);

  function invokeCallback(fn, onDone) {
    if (typeof fn !== 'function') return;
    errorMessage = null;
    try {
      const res = fn();
      if (res && typeof res.then === 'function') {
        res.then((v) => onDone?.(v), (err) => { errorMessage = String(err?.message || err || 'Action failed'); render(); });
      } else onDone?.(res);
    } catch (err) { errorMessage = String(err?.message || err || 'Action failed'); render(); }
  }

  function handleRecheckResult(res) {
    if (res && res.changed === true) {
      const base = String(res.warning || RECHECK_CHANGED_WARNING).trim();
      const prevSha = res.original_evidence_sha256 || res.results?.find?.((r) => r?.changed)?.original_evidence_sha256;
      const nextSha = res.new_evidence_sha256 || res.results?.find?.((r) => r?.changed)?.new_evidence_sha256;
      recheckWarning = prevSha && nextSha
        ? `${base} (${String(prevSha).slice(0, 8)} → ${String(nextSha).slice(0, 8)})`
        : base;
      render();
    } else if (recheckWarning && res && res.changed === false) {
      recheckWarning = null;
      render();
    }
  }

  function renderCheckCard(check, isStale, idx, receiptMap, producingCodes, handleMap, stepArg) {
    const step = stepArg || currentProps.step;
    const card = el(doc, 'article', `solve-why-check${isStale ? ' solve-why-check--stale' : ''}`, null, {
      'data-check-id': String(check.check_id || idx), 'data-check-name': String(check.name || ''),
      ...(isStale ? { 'data-stale': 'true' } : {}),
    });
    const claim = resolveCheckClaim(step, check);
    const { lhsKey, rhsKey, lhsCallId, rhsCallId } = getClaimHandleProvenance(claim, handleMap);
    const trivialInfo = detectIdenticalSides(check, claim, handleMap);

    const head = el(doc, 'div', 'solve-why-check-head');
    head.appendChild(el(doc, 'span', 'solve-why-check-name', formatCheckNameLabel(check.name || 'check')));

    const outcomeKey = String(check.outcome || 'not_run').trim().toLowerCase();
    const outcomeBadge = createBadge({ ...(CHECK_OUTCOMES[outcomeKey] || CHECK_OUTCOMES.not_run), border: isStale ? BORDER_DASHED : BORDER_SOLID });
    outcomeBadge.setAttribute('data-check-outcome', outcomeKey);
    head.appendChild(outcomeBadge);
    if (trivialInfo.isIdentical) {
      const trivWarn = createBadge({
        text: 'Trivial (identical sides)', icon: 'warn', tone: 'warn', border: BORDER_DASHED,
      });
      trivWarn.setAttribute('data-testid', 'solve-why-trivial-warning');
      head.appendChild(trivWarn);
    }
    if (isStale) {
      const staleBadge = createBadge({ text: 'Stale', icon: 'warn', tone: 'muted', border: BORDER_DASHED });
      staleBadge.setAttribute('data-check-stale', 'true');
      head.appendChild(staleBadge);
    }
    if (check.asked_by) head.appendChild(el(doc, 'span', 'solve-why-asked-by', `Asked by: ${String(check.asked_by)}`));
    card.appendChild(head);

    if (claim) {
      const claimRow = el(doc, 'div', 'solve-why-check-claim', null, { 'data-testid': 'solve-why-check-claim' });
      claimRow.appendChild(el(doc, 'span', 'solve-why-claim-label', 'Compared: '));
      const formulaEl = el(doc, 'span', 'solve-why-claim-formula');
      renderClaimFormula(formulaEl, claim, handleMap, currentProps.katex, { display: false, document: doc });
      claimRow.appendChild(formulaEl);
      const lhsDesc = lhsCallId ? `${lhsKey} [${lhsCallId}]` : (lhsKey || '?');
      const rhsDesc = rhsCallId ? `${rhsKey} [${rhsCallId}]` : (rhsKey || '?');
      claimRow.appendChild(el(doc, 'span', 'solve-why-claim-handles', ` (${lhsDesc} vs ${rhsDesc})`));
      card.appendChild(claimRow);
    }

    const reason = classifyCheckReason(check.evidence, formatMetricValue);
    if (reason) {
      card.appendChild(el(doc, 'div', `solve-why-check-reason solve-why-reason--${reason.kind}`,
        `${reason.label}: ${reason.text}`, { 'data-reason-kind': reason.kind }));
    }
    const metrics = formatEvidenceSummary(check.evidence);
    if (metrics.length) {
      const dl = el(doc, 'dl', 'solve-why-evidence-list');
      for (const p of metrics) dl.append(el(doc, 'dt', 'solve-why-evidence-key', p.key), el(doc, 'dd', 'solve-why-evidence-val', p.value));
      card.appendChild(dl);
    }

    const callId = check.receipt?.call_id || check.call_id || null;
    const receipt = callId ? receiptMap.get(String(callId)) || null : null;
    const envLine = formatReceiptEnv(receipt?.env);
    if (envLine) card.appendChild(el(doc, 'div', 'solve-why-check-env', `Engine: ${envLine}`));

    const codeKey = String(check.check_id || `${isStale ? 's' : 'c'}-${idx}`);
    const expanded = expandedCodes.has(codeKey);
    const controls = el(doc, 'div', 'solve-why-check-controls');
    const codeBtn = el(doc, 'button', 'pill-btn sm solve-why-btn', expanded ? 'Hide check record' : 'Show check record', {
      type: 'button', 'data-action': 'toggle-code', 'aria-expanded': expanded ? 'true' : 'false',
    });
    codeBtn.addEventListener('click', () => {
      if (expandedCodes.has(codeKey)) expandedCodes.delete(codeKey); else expandedCodes.add(codeKey);
      render();
    });
    const rerunBtn = el(doc, 'button', 'pill-btn sm solve-why-btn', 'Re-run', { type: 'button', 'data-action': 'recheck-one' });
    rerunBtn.addEventListener('click', () => invokeCallback(
      () => currentProps.onRerunChecks?.({ entry_id: step.entry_id, check_id: check.check_id }), handleRecheckResult,
    ));
    controls.append(codeBtn, rerunBtn);
    card.appendChild(controls);

    if (expanded) {
      card.appendChild(el(doc, 'pre', 'solve-why-code', JSON.stringify({
        call_id: receipt?.call_id ?? callId ?? null, code_sha256: receipt?.code_sha256 ?? null,
        wall_ms: receipt?.wall_ms ?? null, process: receipt?.process ?? null,
        env: receipt?.env ?? null,
        claim: claim ? { ...claim, lhs_produced_by: lhsCallId, rhs_produced_by: rhsCallId } : null,
        evidence: check.evidence ?? null,
      }, null, 2), { 'data-testid': 'solve-why-code' }));
      if (producingCodes.length > 0) {
        const prodWrap = el(doc, 'div', 'solve-why-producing-code', null, { 'data-testid': 'solve-why-producing-code' });
        for (const entry of producingCodes) {
          prodWrap.appendChild(el(doc, 'div', 'solve-why-producing-label', `Producing calculation (${entry.call_id})`));
          prodWrap.appendChild(el(doc, 'pre', 'solve-why-code', entry.code));
        }
        card.appendChild(prodWrap);
      }
    }
    return card;
  }

  function renderInlineForm(step) {
    if (activeForm === 'attach_source') {
      const form = el(doc, 'form', 'solve-why-form', null, { 'data-testid': 'solve-attach-source-form' });
      const srcIn = fieldEl(doc, 'input', 'text-input solve-why-input', { name: 'source', placeholder: 'Paper title, arXiv ID, or source key' }, { 'aria-label': 'Source identifier' });
      const pathIn = fieldEl(doc, 'input', 'text-input solve-why-input', { name: 'path', placeholder: 'Path (optional)' }, { 'aria-label': 'Source file path' });
      const startIn = fieldEl(doc, 'input', 'text-input solve-why-input', { name: 'start_line', type: 'number', min: '1', placeholder: 'Start line' }, { 'aria-label': 'Start line' });
      const endIn = fieldEl(doc, 'input', 'text-input solve-why-input', { name: 'end_line', type: 'number', min: '1', placeholder: 'End line' }, { 'aria-label': 'End line' });
      const quoteIn = fieldEl(doc, 'textarea', 'text-input solve-why-textarea', { name: 'quote', placeholder: 'Exact quote from source' }, { 'aria-label': 'Exact quote from source' });
      form.append(srcIn, pathIn, startIn, endIn, quoteIn, el(doc, 'button', 'pill-btn sm primary solve-why-btn solve-why-btn--primary', 'Attach', { type: 'submit' }));
      form.addEventListener('submit', (ev) => {
        ev.preventDefault();
        const source = srcIn.value.trim();
        const quote = quoteIn.value.trim();
        const startLine = Number.parseInt(startIn.value, 10);
        const endLine = endIn.value.trim() ? Number.parseInt(endIn.value, 10) : startLine;
        if (!source || !quote || !Number.isInteger(startLine) || startLine < 1) {
          errorMessage = 'Source, positive start line, and quote are required.'; render(); return;
        }
        const payload = {
          ...(step?.entry_id ? { entry_id: step.entry_id } : {}),
          ...parseSourceIdentifier(source), source, start_line: startLine,
          end_line: Number.isInteger(endLine) && endLine >= startLine ? endLine : startLine, quote,
          ...(pathIn.value.trim() ? { path: pathIn.value.trim() } : {}),
        };
        invokeCallback(() => currentProps.onAttachSource?.(step, payload), () => { activeForm = null; render(); });
      });
      return form;
    }

    if (activeForm === 'add_check') {
      const form = el(doc, 'form', 'solve-why-form', null, { 'data-testid': 'solve-add-check-form' });
      const select = fieldEl(doc, 'select', 'compact-select solve-why-select', { name: 'name' }, { 'aria-label': 'Check type' });
      for (const name of SOLVE_CHECK_NAMES) select.appendChild(fieldEl(doc, 'option', '', { value: name, textContent: formatCheckNameLabel(name) }));
      const idxIn = fieldEl(doc, 'input', 'text-input solve-why-input', { name: 'claim_index', type: 'number', min: '0', value: '0' }, { 'aria-label': 'Claim index' });
      const paramsIn = fieldEl(doc, 'textarea', 'text-input solve-why-textarea', { name: 'params', placeholder: 'Optional JSON params (e.g. {"digits": 50})' }, { 'aria-label': 'Check JSON parameters' });
      form.append(select, idxIn, paramsIn, el(doc, 'button', 'pill-btn sm primary solve-why-btn solve-why-btn--primary', 'Run check', { type: 'submit' }));
      form.addEventListener('submit', (ev) => {
        ev.preventDefault();
        let params = {};
        if (paramsIn.value.trim()) {
          try { params = JSON.parse(paramsIn.value.trim()); }
          catch { errorMessage = 'Check params must be valid JSON.'; render(); return; }
          if (!params || typeof params !== 'object' || Array.isArray(params)) {
            errorMessage = 'Check params must be a JSON object.'; render(); return;
          }
        }
        const idx = Number.parseInt(idxIn.value, 10);
        const payload = { entry_id: step.entry_id, check: select.value, claim_index: Number.isInteger(idx) && idx >= 0 ? idx : 0, params };
        invokeCallback(() => currentProps.onAddCheck?.(step, payload), () => { activeForm = null; render(); });
      });
      return form;
    }

    if (activeForm === 'correct_step') {
      const form = el(doc, 'form', 'solve-why-form', null, { 'data-testid': 'solve-correct-form' });
      const input = fieldEl(doc, 'textarea', 'text-input solve-why-textarea', {
        name: 'correction', value: correctionDraft, placeholder: 'Describe what is wrong or how this step should be corrected',
      }, { 'data-testid': 'solve-correct-input', 'aria-label': 'Step correction' });
      input.addEventListener('input', () => { correctionDraft = input.value; });
      form.append(input, el(doc, 'button', 'pill-btn sm primary solve-why-btn solve-why-btn--primary', 'Submit correction', {
        type: 'submit', 'data-action': 'submit-correction',
      }));
      form.addEventListener('submit', (ev) => {
        ev.preventDefault();
        correctionDraft = input.value;
        const correctionText = correctionDraft.trim();
        if (!correctionText) { errorMessage = 'Please enter a correction before submitting.'; render(); return; }
        invokeCallback(() => currentProps.onStepCorrected?.({
          sessionId: currentProps.sessionId, session: currentProps.sessionId,
          entryId: step.entry_id, entrySha256: step.entry_sha256,
          step, correctionText, text: correctionText, originalSummary: step.summary,
        }), (res) => {
          if (res && typeof res === 'object' && ('ok' in res ? !res.ok : Boolean(res.error))) {
            activeForm = 'correct_step';
            errorMessage = String(res.error || 'Could not submit correction.');
            render();
            return;
          }
          correctionDraft = '';
          activeForm = null;
          rememberContext = {
            from: {
              session: String(currentProps.sessionId || 'session'),
              mode: String(currentProps.mode || 'solve'),
              id: String(step.entry_id || 'step'),
            },
            mode: String(currentProps.mode || 'solve'),
            field: currentProps.field || currentProps.view?.setup?.field || '',
            paperKey: step.source_ref?.paper_key || '',
            userWords: correctionText,
            targetSummary: step.summary || '',
            sourceKind: 'step_correction',
          };
          render();
        });
      });
      return form;
    }

    if (activeForm === 'review_model') {
      const models = Array.isArray(currentProps.connectedModels) ? currentProps.connectedModels : [];
      const form = el(doc, 'form', 'solve-why-form', null, { 'data-testid': 'solve-review-model-form' });
      const select = fieldEl(doc, 'select', 'compact-select solve-why-select', { name: 'verifier' }, {
        'data-testid': 'solve-review-verifier-select',
        'aria-label': 'Reviewer model',
      });
      const cfgV = currentProps.view?.setup?.roles?.verifier;
      const cfgLabel = cfgV?.provider && cfgV?.model
        ? `Configured verifier (${cfgV.provider} / ${cfgV.model})`
        : 'Configured verifier';
      select.appendChild(fieldEl(doc, 'option', '', { value: '', textContent: cfgLabel }));
      for (const m of models) {
        if (!m?.provider || !m?.model) continue;
        const val = JSON.stringify({ provider: String(m.provider), model: String(m.model) });
        const label = m.label ? String(m.label) : `${m.provider} / ${m.model}`;
        select.appendChild(fieldEl(doc, 'option', '', { value: val, textContent: label }));
      }
      form.append(select, el(doc, 'button', 'pill-btn sm primary solve-why-btn solve-why-btn--primary', 'Run review', {
        type: 'submit', 'data-action': 'submit-review-model',
      }));
      form.addEventListener('submit', (ev) => {
        ev.preventDefault();
        let verifier = null;
        if (select.value) {
          try { verifier = JSON.parse(select.value); } catch { verifier = null; }
        }
        invokeCallback(
          () => currentProps.onReviewModel?.(step, verifier ? { verifier } : undefined),
          () => { activeForm = null; render(); },
        );
      });
      return form;
    }
    return null;
  }

  function render() {
    clearNode(root);
    const step = currentProps.step || null;
    root.setAttribute('data-entry-id', step?.entry_id ? String(step.entry_id) : '');

    // 1. Header
    const header = el(doc, 'header', 'solve-why-header');
    const titleWrap = el(doc, 'div', 'solve-why-title-wrap');
    titleWrap.appendChild(el(doc, 'code', 'solve-step-id', step?.entry_id ? String(step.entry_id) : '—'));
    if (step?.entry_type) {
      titleWrap.appendChild(el(doc, 'span', 'solve-why-title-sep', ' · ', { 'aria-hidden': 'true' }));
      titleWrap.appendChild(el(doc, 'span', 'solve-why-entry-type', formatEntryTypeLabel(step.entry_type)));
    }
    const closeBtn = el(doc, 'button', 'pill-btn sm solve-why-close', 'Close', { type: 'button', 'data-action': 'close-why' });
    closeBtn.addEventListener('click', () => currentProps.onClose?.());
    header.append(titleWrap, closeBtn);
    root.appendChild(header);

    if (!step) { root.appendChild(el(doc, 'p', 'solve-muted', 'No step selected.')); return; }

    if (recheckWarning) {
      root.appendChild(el(doc, 'div', 'solve-warning-banner', recheckWarning, {
        role: 'alert', 'data-testid': 'solve-recheck-warning',
      }));
    }
    if (errorMessage) root.appendChild(el(doc, 'div', 'solve-error-banner', errorMessage, { role: 'alert' }));

    // 2. Badge summary & lowering ancestors
    const badgeSection = el(doc, 'div', 'solve-why-section');
    const rawBadge = step.badge || {};
    const hasProseDetails = String(step.details || '').trim().length > 0;
    const displayBadge = rawBadge.own_check_line && hasProseDetails
      && rawBadge.own === 'verified' && rawBadge.effective !== 'verified' && !rawBadge.stale
      ? { ...rawBadge, own_check_line: OWN_CHECK_EQUATIONS_VERIFIED_LINE }
      : rawBadge;
    badgeSection.appendChild(createSolveBadgeGroup(displayBadge, { document: doc, onSelectStep: currentProps.onSelectStep }));
    const loweringEl = renderLoweringSection(doc, step, currentProps.onSelectStep);
    if (loweringEl) badgeSection.appendChild(loweringEl);
    root.appendChild(badgeSection);

    // 3. Source quote chip
    if (step.source_ref) {
      const srcSection = el(doc, 'div', 'solve-why-section');
      srcSection.appendChild(createQuoteChip(buildQuoteSpec(step), {
        onOpen: currentProps.onOpenSource,
        onOpenPageImage: currentProps.onOpenPageImage || currentProps.onOpenSource,
      }));
      root.appendChild(srcSection);
    }

    // 4. Checks list (current & stale)
    const view = currentProps.view || {};
    const { current, stale } = partitionStepChecks(step, view.checks || [], view?.setup?.math_sha256 || null);
    const receiptMap = new Map();
    for (const r of Array.isArray(view.receipts) ? view.receipts : []) {
      if (r && r.call_id) receiptMap.set(String(r.call_id), r);
    }
    const handleMap = buildHandleLookup(view.handles);
    const producingCodes = collectProducingCodeEntries(step, view, receiptMap);
    const checksSection = el(doc, 'div', 'solve-why-section solve-why-checks');
    checksSection.appendChild(el(doc, 'h4', 'solve-section-title', 'Checks'));
    if (!current.length && !stale.length) {
      checksSection.appendChild(el(doc, 'p', 'solve-muted', 'No checks recorded for this step.'));
    } else {
      if (current.length) {
        const curBox = el(doc, 'div', 'solve-why-checks-group', null, { 'data-checks-group': 'current' });
        current.forEach((chk, i) => curBox.appendChild(renderCheckCard(chk, false, i, receiptMap, producingCodes, handleMap, step)));
        checksSection.appendChild(curBox);
      }
      if (stale.length) {
        const staleBox = el(doc, 'div', 'solve-why-checks-group solve-why-checks-group--stale', null, { 'data-checks-group': 'stale' });
        staleBox.appendChild(el(doc, 'h5', 'solve-why-subheading', 'Stale checks'));
        stale.forEach((chk, i) => staleBox.appendChild(renderCheckCard(chk, true, i, receiptMap, producingCodes, handleMap, step)));
        checksSection.appendChild(staleBox);
      }
    }
    root.appendChild(checksSection);

    // 5. Actions
    const actionsBar = el(doc, 'div', 'solve-why-actions');
    const addBtn = (action, label, onClick, extraAttrs) => {
      const btn = el(doc, 'button', 'pill-btn sm solve-why-btn', label, { type: 'button', 'data-why-action': action, ...extraAttrs });
      if (onClick) btn.addEventListener('click', onClick);
      actionsBar.appendChild(btn);
      return btn;
    };
    const toggleForm = (name) => () => {
      activeForm = activeForm === name ? null : name;
      if (activeForm !== 'correct_step') correctionDraft = '';
      errorMessage = null;
      render();
    };
    const emitAck = (kind) => () => invokeCallback(() => currentProps.onAck?.(step, {
      entry_id: step.entry_id, kind, entry_sha256: step.entry_sha256,
    }));

    addBtn('fork', 'Fork from here', () => invokeCallback(() => currentProps.onFork?.(step)));
    addBtn('attach_source', 'Attach source', toggleForm('attach_source'));
    const originLower = String(step.origin || '').toLowerCase();
    if (step.entry_type === 'assumption'
      && (step.badge?.own === 'assumed_by_model' || !['setup', 'given', 'user'].includes(originLower))) {
      addBtn('ack', 'Acknowledge assumption', emitAck('assumption'), { 'data-ack-kind': 'assumption' });
    }
    const flags = Array.isArray(step.badge?.flags) ? step.badge.flags : null;
    if (step.transcription && (!flags || flags.includes('transcription unconfirmed'))) {
      addBtn('ack', 'Confirm transcription', emitAck('transcription'), { 'data-ack-kind': 'transcription' });
    }
    addBtn('ack', 'Mark checked by you', emitAck('hand_checked'), { 'data-ack-kind': 'hand_checked' });
    addBtn('add_check', 'Add check', toggleForm('add_check'));
    const hasChecks = current.length + stale.length > 0;
    const rerunAllBtn = addBtn('rerun_checks', 'Re-run checks', hasChecks ? () => invokeCallback(
      () => currentProps.onRerunChecks?.({ entry_id: step.entry_id }), handleRecheckResult,
    ) : null);
    if (!hasChecks) {
      rerunAllBtn.disabled = true;
      rerunAllBtn.setAttribute('aria-disabled', 'true');
    }
    addBtn('correct_step', 'Correct this step', toggleForm('correct_step'));
    const saveFindingHandler = currentProps.onSaveFinding
      || currentProps.onPromoteStep
      || (currentProps.sessionId && typeof globalThis.__reSearchPromoteStep === 'function'
        ? (s) => globalThis.__reSearchPromoteStep(currentProps.sessionId, s, currentProps.projectId || null)
        : null);
    const saveFindingBtn = addBtn(
      'save_finding',
      'Save Finding',
      saveFindingHandler ? () => invokeCallback(() => saveFindingHandler(step)) : null,
    );
    if (!saveFindingHandler && !currentProps.sessionId) {
      saveFindingBtn.disabled = true;
      saveFindingBtn.setAttribute('aria-disabled', 'true');
    }

    const canReview = currentProps.reviewEnabled === true && typeof currentProps.onReviewModel === 'function';
    const hasReviewChoices = Array.isArray(currentProps.connectedModels) && currentProps.connectedModels.length > 0;
    const reviewBtn = addBtn('review_model', 'Review with another model', canReview
      ? (hasReviewChoices ? toggleForm('review_model') : () => invokeCallback(() => currentProps.onReviewModel(step)))
      : null);
    if (!canReview) {
      reviewBtn.disabled = true;
      reviewBtn.setAttribute('aria-disabled', 'true');
      reviewBtn.title = REVIEW_DISABLED_NOTICE;
    }

    root.appendChild(actionsBar);
    const formEl = renderInlineForm(step);
    if (formEl) root.appendChild(formEl);
    if (rememberContext) {
      const remCard = createRememberThisCard(doc, rememberContext, {
        fetchJson: currentProps.fetchJson,
        onSave: currentProps.onSaveLesson,
        onDraftSummary: currentProps.onDraftLessonSummary,
        onSaved: (res) => { rememberContext = null; currentProps.onLessonSaved?.(res); render(); },
        onDismiss: () => { rememberContext = null; currentProps.onLessonDismissed?.(); render(); },
      });
      root.appendChild(remCard.element);
    }
  }

  render();

  return {
    element: root,
    update(nextProps = {}) {
      currentProps = { ...currentProps, ...nextProps };
      const nextId = currentProps.step?.entry_id ?? null;
      if (nextId !== lastEntryId) {
        lastEntryId = nextId; activeForm = null; recheckWarning = null; errorMessage = null; rememberContext = null; correctionDraft = ''; expandedCodes.clear();
      }
      render();
    },
    destroy() {
      clearNode(root);
      if (root.parentNode) root.parentNode.removeChild(root);
    },
  };
}
