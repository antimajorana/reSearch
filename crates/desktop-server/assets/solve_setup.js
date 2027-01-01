// Centre-stage Solve setup card & first screen (package S5b; `solve.md` 2, 3, D2, D4, D5, D15, D20, D21;
// `00-overview.md` 5.1, 8.3 #9). Zero modal dialogs; works with zero model connected; zero `innerHTML` writes.

import { benchmarkChooser } from './solve_benchmarks.js';
import { createApprovalCard } from './approval_card.js';
import { createSolvePrefill } from './solve_prefill.js';
import { keepFocus } from './dom_focus.js';
import { getPickerSettings } from './model_catalog_client.js';
import { renderRichBlock, renderRichInline } from './rich_render.js';
import {
  checkboxRow, el, formatOptionsHint, hasPendingApprovalAttention, renderChecklistSection,
  renderConventionsSection, renderDimensionsSection, renderModelsSection, renderSafeMathPreview, renderSymbolsSection,
} from './solve_setup_fields.js';
import {
  ASK_BEFORE_RUNNING_LABEL, NO_MODEL_BANNER, PROVE_PROSE_NOTICE, SAME_MODEL_WARNING, TASK_KINDS,
  applyPrefillToState, applySolveViewToState, buildLocalGivenPreviewSteps, buildSetupSubmission,
  createInitialSolveState, defaultVerifierFor, formatRecheckSummary, isCitedReferenceStep, isGivenSetupStep,
  isSameModelSelection, prefillTaskKindOverride, setupCardSig, setupCardSigWithoutModels,
  snapshotSolveDraft, summarizeCollapsedSetup, switchTaskKind,
} from './solve_state.js';
import { clearDraft, loadDraft, saveDraft } from './solve_state_roles.js';
import { BORDER_SOLID, createBadge } from './ui_badge.js';

export { renderSafeMathPreview };

function formatSourceProvenance(rec) {
  if (!rec || typeof rec !== 'object') return '';
  const ref = rec.source_ref && typeof rec.source_ref === 'object' ? rec.source_ref : rec;
  const pathStr = String(ref.path || rec.path || ref.source_id || rec.source_id || '').trim();
  const sLine = Number(ref.start_line ?? rec.start_line);
  const eLine = Number(ref.end_line ?? rec.end_line ?? sLine);
  const hasLines = Number.isInteger(sLine) && sLine >= 1 && Number.isInteger(eLine) && eLine >= 1;
  const linePart = hasLines ? (sLine === eLine ? `L${sLine}` : `L${sLine}-L${eLine}`) : '';
  const loc = pathStr && linePart ? `${pathStr}:${linePart}` : (pathStr || linePart);
  const paperKey = String(ref.paper_key || rec.paper_key || '').trim();
  if (loc && paperKey && !loc.includes(paperKey)) return `${loc} · ${paperKey}`;
  return loc || paperKey;
}

function resolveInheritedPremises(src, fallback = null) {
  if (src && typeof src === 'object') {
    if (src.inherited_premises !== undefined) return src.inherited_premises;
    if (src.inheritedPremises !== undefined) return src.inheritedPremises;
  }
  return fallback ?? null;
}

function renderInheritedPremisesSection(card, inherited) {
  const premises = Array.isArray(inherited?.premises) ? inherited.premises : [];
  if (premises.length === 0) return;

  const box = el('section', 'solve-inherited-premises');
  box.setAttribute('data-testid', 'solve-inherited-premises');
  box.setAttribute('aria-label', 'Inherited premises');

  const head = el('div', 'solve-inherited-head');
  const sourceMode = String(inherited?.source_mode || '').trim().toLowerCase();
  const defaultHeading = sourceMode === 'investigate'
    ? 'Premises from Investigate'
    : (sourceMode === 'explore' ? 'Premises from Explore' : 'Inherited premises');
  head.append(el('h3', 'solve-inherited-title', String(inherited?.heading || defaultHeading).trim() || defaultHeading));

  const dropped = Number(inherited?.quotes_dropped || 0);
  if (dropped > 0) {
    const warn = el(
      'span',
      'mini-pill solve-inherited-dropped',
      `${dropped} quote(s) not matched — downgraded to Given`,
    );
    warn.setAttribute('data-testid', 'solve-inherited-dropped');
    head.append(warn);
  }
  box.append(head);

  const list = el('ul', 'solve-inherited-list');
  for (const p of premises) {
    if (!p || typeof p !== 'object') continue;
    const isCited = String(p.status || '').trim().toLowerCase() === 'cited';
    const item = el('li', 'solve-inherited-item');
    item.setAttribute('data-premise-status', isCited ? 'cited' : 'given');

    const row = el('div', 'solve-inherited-row');
    const badgeText = String(p.badge_label || '').trim() || (isCited ? 'Found' : 'Given');
    row.append(createBadge(
      isCited
        ? { text: badgeText, icon: 'quote', tone: 'ok', border: BORDER_SOLID }
        : { text: badgeText, icon: 'user', tone: 'neutral', border: BORDER_SOLID },
    ));
    const labelText = String(p.label || p.text || p.summary || p.id || 'Premise').trim();
    row.append(el('span', 'solve-inherited-label', labelText));
    item.append(row);
    const bodyText = p.label && p.text && String(p.text).trim() !== labelText ? String(p.text).trim() : '';
    if (bodyText) item.append(el('p', 'solve-inherited-text', bodyText));

    if (isCited) {
      const prov = formatSourceProvenance(p);
      if (prov) {
        const provEl = el('div', 'solve-inherited-provenance', prov);
        provEl.setAttribute('data-testid', 'solve-inherited-provenance');
        item.append(provEl);
      }
      const rawQuote = String(p.quote || p.excerpt || p.source_ref?.quote || '').trim();
      if (rawQuote) {
        const clipped = rawQuote.length > 220 ? `${rawQuote.slice(0, 219).trimEnd()}…` : rawQuote;
        const quoteEl = el('blockquote', 'solve-inherited-quote', clipped);
        quoteEl.setAttribute('data-testid', 'solve-inherited-quote');
        item.append(quoteEl);
      }
    }
    list.append(item);
  }
  box.append(list);
  card.append(box);
}

export function createSolveSetupView(host, options = {}) {
  if (!host) throw new Error('createSolveSetupView requires a host element');

  const draftName = options.sessionId ? `solve.${options.sessionId}` : null;
  const rawDraft = options.initial?.draft === undefined && draftName ? loadDraft(draftName) : options.initial?.draft;
  const initRev = options.initial?.setup?.revision ?? null;
  const initDraft = rawDraft && typeof rawDraft === 'object' && rawDraft.fields && typeof rawDraft.fields === 'object' && rawDraft.revision === initRev ? rawDraft : null;
  if (rawDraft && !initDraft && draftName) clearDraft(draftName);
  let state = createInitialSolveState({ ...(options.initial || {}), draft: initDraft }), givenOpen = false, dirty = Boolean(initDraft);
  state.inheritedPremises = resolveInheritedPremises(options.initial, null);
  const persistDraft = () => {
    if (!draftName || state.phase === 'collapsed' || !dirty) return;
    const snap = snapshotSolveDraft(state);
    if (snap) saveDraft(draftName, snap);
  };
  const clearSavedDraft = () => { dirty = false; if (draftName) clearDraft(draftName); };
  const markDirty = () => { dirty = true; persistDraft(); };
  const onPrefill = typeof options.onPrefill === 'function' ? options.onPrefill : null;
  const onSubmitSetup = typeof options.onSubmitSetup === 'function' ? options.onSubmitSetup : null;
  const onAllowGrant = typeof options.onAllowGrant === 'function' ? options.onAllowGrant : null;
  const onDenyGrant = typeof options.onDenyGrant === 'function' ? options.onDenyGrant : null;
  const onRecheck = typeof options.onRecheck === 'function' ? options.onRecheck : null;
  const getKatex = () => options.katex ?? globalThis.window?.katex ?? null;
  const renderStepRich = (node, text, block = false) => {
    const kx = getKatex();
    if (typeof kx?.renderToString === 'function') (block ? renderRichBlock : renderRichInline)(node, text, { katex: kx });
    else node.textContent = String(text ?? '');
  };

  let approvalCardApi = null, activeRunBtn = null, submitting = false;
  let activeOptionsDetails = null, optionsManualOpen = null, lastRenderedOptionsOpen = false, lastAutoExpand = false;
  let lastPickerSig = '', rechecking = false, modelsInPlace = null, noModelBanner = null, benchmarkPanel = null;
  const root = el('section', 'solve-stage');
  root.setAttribute('data-component', 'solve-setup-stage');
  root.addEventListener('input', () => { if (state.phase !== 'collapsed') markDirty(); });
  root.addEventListener('change', () => { if (state.phase !== 'collapsed') markDirty(); });

  function updateSameModelFlags() {
    if (!state.verifierTouched) { // F18: re-derive an untouched verifier whenever the solver changes.
      const picked = defaultVerifierFor(state.solver, state.connectedModels, state.verifierPreferred);
      if (picked) state.verifier = picked;
    }
    state.sameModel = isSameModelSelection(state.solver, state.verifier, state.connectedModels);
    state.sameModelWarning = state.sameModel ? SAME_MODEL_WARNING : null;
  }

  function applyPrefill(resp) {
    const nextInherited = resolveInheritedPremises(resp, state.inheritedPremises);
    state = applyPrefillToState(state, resp);
    state.inheritedPremises = nextInherited;
    render();
  }

  const prefill = createSolvePrefill(onPrefill, () => ({
    statement: state.statement,
    conventions: state.conventions,
    task_kind: prefillTaskKindOverride(state),
    solver: state.solver,
    // Send only a user-picked verifier so the reply carries the Agents-tab default.
    verifier: state.verifierTouched ? state.verifier : { provider: '', model: '' },
    allow_numeric_target: state.allowNumericTarget,
  }), applyPrefill, (err) => {
    state.error = String(err?.message || err || 'Prefill failed');
    render();
  }, options.debounceMs);

  async function submitSetup() {
    if (submitting) return null;
    const pending = prefill.flush();
    if (pending) {
      submitting = true;
      if (activeRunBtn) activeRunBtn.disabled = true;
      const current = await pending;
      submitting = false;
      if (!current || state.phase === 'collapsed') {
        if (activeRunBtn) activeRunBtn.disabled = false;
        return null;
      }
    }
    const payload = buildSetupSubmission(state);
    if (!payload.statement) {
      state.error = 'Enter a problem statement before running.';
      render();
      return null;
    }
    state.error = '';
    if (!onSubmitSetup) {
      state = applySolveViewToState(state, {
        setup: { ...payload, revision: (state.setup?.revision || 0) + 1 },
        steps: buildLocalGivenPreviewSteps(payload),
      });
      state.phase = 'collapsed'; clearSavedDraft();
      render();
      return payload;
    }
    submitting = true;
    if (activeRunBtn) activeRunBtn.disabled = true;
    try {
      const res = await onSubmitSetup(payload);
      const view = res?.view || {
        setup: res?.setup || { ...payload, revision: (state.setup?.revision || 0) + 1 },
        steps: res?.steps || buildLocalGivenPreviewSteps(payload),
      };
      const nextInherited = resolveInheritedPremises(view, resolveInheritedPremises(res, state.inheritedPremises));
      state.phase = 'collapsed'; clearSavedDraft();
      state = applySolveViewToState(state, view);
      state.inheritedPremises = nextInherited;
      return res;
    } catch (err) {
      state.error = String(err?.message || err || 'Setup submission failed');
      return null;
    } finally {
      submitting = false;
      render();
    }
  }

  function renderCollapsed() {
    const bar = el('div', 'solve-collapsed-bar');
    bar.setAttribute('data-testid', 'solve-collapsed-bar');
    const summaryEl = el('span', 'solve-collapsed-summary');
    renderStepRich(summaryEl, summarizeCollapsedSetup(state.setup), false);
    bar.append(summaryEl);

    const btns = el('div', 'solve-collapsed-actions');
    const editBtn = el('button', 'pill-btn sm', 'Edit setup');
    editBtn.type = 'button';
    editBtn.setAttribute('data-action', 'edit-setup');
    editBtn.addEventListener('click', () => {
      state.phase = 'revising'; optionsManualOpen = null; lastAutoExpand = false; state.limitsOpen = null;
      render();
    });
    btns.append(editBtn);

    // U1: busy state while the re-run is in flight (it survives view refreshes), then a one-line result.
    const recheckBtn = el('button', 'pill-btn sm', rechecking ? 'Re-running checks…' : 'Re-run checks');
    recheckBtn.type = 'button'; recheckBtn.disabled = rechecking;
    if (rechecking) recheckBtn.setAttribute('aria-busy', 'true');
    recheckBtn.setAttribute('data-action', 'recheck');
    recheckBtn.addEventListener('click', async () => {
      if (rechecking) return;
      if (!onRecheck) {
        state.recheckNotice = 'Re-running checks works without a model once checks exist.';
        return render();
      }
      rechecking = true; state.recheckNotice = '';
      render();
      let res = null;
      try { res = await onRecheck(state.setup); } catch (err) { res = { ok: false, error: String(err?.message || err) }; }
      rechecking = false; state.recheckNotice = formatRecheckSummary(res);
      render();
    });
    if (!state.workTogether) btns.append(recheckBtn);
    bar.append(btns);
    root.append(bar);

    const notice = el('div', 'solve-info-banner', state.recheckNotice || '');
    notice.setAttribute('data-testid', 'solve-recheck-result'); notice.setAttribute('role', 'status');
    if (state.recheckNotice) root.append(notice);

    const compact = state.hasSolverReply || state.doneResult || state.workTogether;
    const givenWrap = el(compact ? 'details' : 'div', 'solve-given-list');
    givenWrap.setAttribute('data-testid', 'solve-given-steps');
    const steps = state.steps.filter(isGivenSetupStep);
    givenWrap.append(el(compact ? 'summary' : 'h3', 'solve-section-title', 'Given steps'));
    givenWrap.open = givenOpen;
    givenWrap.addEventListener('toggle', () => { givenOpen = givenWrap.open; });
    if (steps.length === 0) {
      givenWrap.append(el('p', 'solve-muted', 'No setup conventions or assumptions recorded.'));
    } else {
      for (const step of steps) {
        const card = el('article', 'solve-given-card');
        card.setAttribute('data-entry-id', String(step.entry_id || ''));
        const head = el('div', 'solve-given-head');
        head.append(el('span', 'solve-step-id', String(step.entry_id || '')));
        const sumEl = el('strong', 'solve-step-summary');
        renderStepRich(sumEl, String(step.summary || ''), false);
        head.append(sumEl);
        const isCitedStep = isCitedReferenceStep(step);
        const badgeLabel = step.badge?.label || (isCitedStep ? 'Found' : 'Given');
        head.append(createBadge({
          text: badgeLabel,
          icon: isCitedStep ? 'quote' : (step.badge?.icon || 'user'),
          tone: isCitedStep ? 'ok' : (step.badge?.tone || 'neutral'),
          border: BORDER_SOLID,
        }));
        if (step.badge?.provenance_tag) {
          head.append(el('span', 'mini-pill solve-tag-you', String(step.badge.provenance_tag)));
        }
        card.append(head);
        const provText = formatSourceProvenance(step);
        if (provText) {
          const provEl = el('div', 'solve-step-source-ref', provText);
          provEl.setAttribute('data-testid', 'solve-step-source-ref');
          card.append(provEl);
        }
        if (step.details) {
          const detEl = el('div', 'solve-step-details rich-prose');
          renderStepRich(detEl, String(step.details), true);
          card.append(detEl);
        } else if (isCitedStep && step.source_ref?.quote) {
          const rawQ = String(step.source_ref.quote).trim();
          const clippedQ = rawQ.length > 220 ? `${rawQ.slice(0, 219).trimEnd()}…` : rawQ;
          card.append(el('blockquote', 'solve-inherited-quote', clippedQ));
        }
        givenWrap.append(card);
      }
    }
    root.append(givenWrap);
  }

  function runLabel() {
    if (state.phase === 'revising') return 'Save revision';
    return state.askBeforeRunning || !state.modelConnected ? 'Save setup' : state.workTogether ? 'Compare approaches' : 'Run';
  }

  function renderSetupCard() {
    const card = el('div', 'solve-setup-card');
    card.setAttribute('data-testid', 'solve-setup-card');

    const head = el('div', 'solve-setup-head');
    head.append(el('h2', 'solve-setup-title', state.phase === 'revising' ? 'Revise Solve setup' : 'Solve a problem'));
    const toolboxLine = el('span', 'solve-toolbox-line', state.toolbox?.line || 'Toolbox: unavailable');
    toolboxLine.setAttribute('data-testid', 'solve-toolbox-line');
    if (!state.workTogether) head.append(toolboxLine);
    card.append(head);
    const kindBar = el('div', 'solve-kind-switch');
    kindBar.setAttribute('role', 'group');
    kindBar.setAttribute('aria-label', 'Solve task kind');
    for (const kind of TASK_KINDS) {
      const btn = el('button', state.taskKind === kind.id ? 'seg-btn is-active' : 'seg-btn', kind.label);
      btn.type = 'button';
      btn.setAttribute('data-kind', kind.id);
      btn.setAttribute('aria-pressed', state.taskKind === kind.id ? 'true' : 'false');
      btn.addEventListener('click', () => {
        if (switchTaskKind(state, kind.id)) { markDirty(); render(); }
      });
      kindBar.append(btn);
    }
    card.append(kindBar);

    if (state.taskKind === 'prove') {
      const notice = el('div', 'solve-prove-notice', state.proveNotice || PROVE_PROSE_NOTICE);
      notice.setAttribute('data-testid', 'solve-prove-notice');
      card.append(notice);
    }
    const stmtField = el('div', 'solve-field');
    const stmtLabel = el('label', 'solve-label', 'Problem statement (TeX supported, max 16,000 chars)');
    stmtLabel.setAttribute('for', 'solve-statement-input');
    stmtField.append(stmtLabel);
    const stmtIn = el('textarea', 'text-input solve-statement-input');
    stmtIn.id = 'solve-statement-input';
    stmtIn.rows = 4;
    stmtIn.value = state.statement;
    stmtIn.placeholder = ({
      calculate: 'What should the solver calculate? Include any assumptions, units, and the form you need.',
      prove: 'State the claim to prove, the hypotheses, and which results the proof may use.',
      check_derivation: 'Paste the derivation, including the starting assumptions. Point out any step you want checked closely.',
    })[state.taskKind];
    stmtIn.setAttribute('maxlength', '16000');
    stmtIn.setAttribute('data-testid', 'solve-statement-input');
    const preview = el('div', 'solve-katex-preview rich-prose');
    preview.setAttribute('data-testid', 'solve-katex-preview');
    renderSafeMathPreview(preview, state.statement, getKatex());
    stmtIn.addEventListener('input', (ev) => {
      state.statement = ev.target.value; markDirty();
      renderSafeMathPreview(preview, state.statement, getKatex());
      prefill.schedule(ev);
    });
    stmtIn.addEventListener('compositionend', (ev) => {
      state.statement = ev.target.value; markDirty();
      renderSafeMathPreview(preview, state.statement, getKatex());
      prefill.schedule();
    });
    stmtField.append(stmtIn, preview);
    card.append(stmtField);
    const together = checkboxRow('Work together', state.workTogether, 'solve-work-together', checked => {
      state.workTogether = checked; markDirty();
      render();
    });
    together.className += ' solve-together-option';
    together.append(el('span', 'solve-muted', 'Compare approaches first. Then pause after each step for your direction.'));
    card.append(together);
    if (state.phase !== 'revising') card.append(benchmarkPanel ??= benchmarkChooser(el, () => state.statement, task => {
      switchTaskKind(state, task.kind);
      state.workTogether = true;
      state.statement = task.statement; markDirty();
      render();
      prefill.schedule();
    }));
    else if (state.workTogether) card.append(el('span', 'solve-muted', 'Changing the problem or its mathematical assumptions starts a new notebook. Model and budget edits keep your branches.'));
    renderInheritedPremisesSection(card, state.inheritedPremises);
    const modelsHost = el('div', 'solve-models-host');
    modelsHost.style.display = 'contents';
    const renderDirty = () => { markDirty(); render(); };
    const renderModels = () => {
      lastPickerSig = JSON.stringify(getPickerSettings());
      keepFocus(modelsHost, () => {
        modelsHost.replaceChildren();
        renderModelsSection(modelsHost, state, updateSameModelFlags, renderDirty, renderModels);
      });
    };
    card.append(modelsHost);
    renderModels();
    modelsInPlace = renderModels; // U2: a model-list load redraws only this block (see applyView).

    const autoExpand = state.phase === 'revising'
      || Boolean(state.error)
      || hasPendingApprovalAttention(state);
    if (autoExpand && !lastAutoExpand && optionsManualOpen === false) {
      optionsManualOpen = null;
    }
    lastAutoExpand = autoExpand;
    const isOptionsOpen = optionsManualOpen !== null ? optionsManualOpen : autoExpand;
    lastRenderedOptionsOpen = isOptionsOpen;

    const optionsDetails = el('details', 'solve-options-disclosure');
    optionsDetails.setAttribute('data-testid', 'solve-setup-options');
    optionsDetails.open = isOptionsOpen;
    if (isOptionsOpen) optionsDetails.setAttribute('open', '');
    else if (typeof optionsDetails.removeAttribute === 'function') optionsDetails.removeAttribute('open');
    optionsDetails.addEventListener('toggle', () => {
      if (optionsDetails !== activeOptionsDetails) return;
      const nextOpen = Boolean(optionsDetails.open);
      if (nextOpen !== lastRenderedOptionsOpen) {
        optionsManualOpen = nextOpen;
        lastRenderedOptionsOpen = nextOpen;
      }
    });
    activeOptionsDetails = optionsDetails;

    const summary = el('summary', 'solve-options-summary');
    summary.setAttribute('data-testid', 'solve-setup-options-summary');
    summary.append(el('span', 'solve-options-title', 'Options'));
    const hintMeta = state.workTogether ? { text: 'Conventions, symbols and dimensions' } : formatOptionsHint(state);
    const hintEl = el(
      'span',
      hintMeta.attention ? 'solve-options-hint solve-options-hint--attention' : 'solve-options-hint',
      hintMeta.text,
    );
    hintEl.setAttribute('data-testid', 'solve-setup-options-hint');
    summary.append(hintEl);
    optionsDetails.append(summary);

    const optionsBody = el('div', 'solve-options-body');
    renderConventionsSection(optionsBody, state);
    renderSymbolsSection(optionsBody, state, renderDirty);
    renderDimensionsSection(optionsBody, state, renderDirty);
    if (!state.workTogether) renderChecklistSection(optionsBody, state, renderDirty);

    // Shared approval card (S5a, D5).
    const approvalHost = el('div', 'solve-approval-host');
    approvalHost.setAttribute('data-testid', 'solve-approval-host');
    approvalCardApi = createApprovalCard(approvalHost, {
      title: 'Approvals for this Solve run',
      grants: state.approvalGrants?.grants || [],
      preTurnSupported: state.approvalGrants?.pre_turn_approver_supported !== false,
      autoApproveTools: Boolean(state.autoApproveTools),
      activeSessionGrants: state.approvalGrants?.active_session_grants || [],
      onAllowGrant,
      onDenyGrant,
      onChange: (nextGrants) => {
        state.approvalGrants = { ...(state.approvalGrants || {}), grants: nextGrants };
      },
    });
    if (!state.workTogether) optionsBody.append(approvalHost);
    optionsDetails.append(optionsBody);
    card.append(optionsDetails);

    // D20 opt-in switch + Run button.
    const footer = el('div', 'solve-setup-footer');
    footer.append(checkboxRow(ASK_BEFORE_RUNNING_LABEL, state.askBeforeRunning, 'solve-ask-before-running', (c) => {
      state.askBeforeRunning = c; markDirty();
      runBtn.textContent = runLabel();
    }));

    const actions = el('div', 'solve-setup-actions');
    if (state.phase === 'revising') {
      const cancelBtn = el('button', 'pill-btn', 'Cancel');
      cancelBtn.type = 'button';
      cancelBtn.setAttribute('data-action', 'cancel-revision');
      cancelBtn.addEventListener('click', () => { prefill.cancel(); state.phase = 'collapsed'; state.limitsOpen = null; clearSavedDraft(); render(); });
      actions.append(cancelBtn);
    }
    const runBtn = el('button', 'pill-btn primary solve-run-btn', runLabel());
    runBtn.type = 'button';
    runBtn.disabled = submitting;
    runBtn.setAttribute('data-testid', 'solve-run-btn');
    runBtn.addEventListener('click', () => { submitSetup(); });
    activeRunBtn = runBtn;
    actions.append(runBtn);
    footer.append(actions);
    card.append(footer);

    if (state.error) {
      const err = el('div', 'solve-error-banner', state.error);
      err.setAttribute('data-testid', 'solve-error-banner');
      card.append(err);
    }

    root.append(card);
  }

  // U2: add or drop the no-model banner in place (`top`: above the card); false if this DOM cannot.
  function syncNoModelBanner(top = false) {
    if (activeRunBtn) activeRunBtn.textContent = runLabel();
    if (state.modelConnected === !noModelBanner) return true; // already in sync
    if (noModelBanner) {
      if (typeof noModelBanner.remove !== 'function') return false;
      noModelBanner.remove(); noModelBanner = null;
      return true;
    }
    if (top && typeof root.prepend !== 'function') return false;
    noModelBanner = el('div', 'solve-no-model-banner');
    const connect = el('button', 'pill-btn sm', 'Connect model');
    connect.type = 'button';
    connect.addEventListener('click', () => document.getElementById('settings-btn')?.click());
    noModelBanner.append(el('span', '', NO_MODEL_BANNER), connect);
    noModelBanner.setAttribute('data-testid', 'solve-no-model-banner');
    if (top) root.prepend(noModelBanner); else root.append(noModelBanner);
    return true;
  }

  function render() {
    lastPickerSig = JSON.stringify(getPickerSettings());
    if (state.phase !== 'setup') benchmarkPanel = null;
    if (activeOptionsDetails && typeof activeOptionsDetails.open === 'boolean') {
      const liveOpen = Boolean(activeOptionsDetails.open);
      if (liveOpen !== lastRenderedOptionsOpen) {
        optionsManualOpen = liveOpen;
        lastRenderedOptionsOpen = liveOpen;
      }
    }
    keepFocus(root, () => {
      activeRunBtn = null;
      activeOptionsDetails = null;
      modelsInPlace = noModelBanner = null;
      root.replaceChildren();
      syncNoModelBanner();
      if (state.phase === 'collapsed' && state.setup) {
        lastAutoExpand = false;
        renderCollapsed();
      } else {
        renderSetupCard();
      }
    });
  }

  host.replaceChildren(root);
  render();

  return {
    element: root,
    destroy: prefill.cancel,
    getState: () => ({ ...state }),
    getApprovalCard: () => approvalCardApi,
    applyPrefill,
    applyView(view) {
      const prevPhase = state.phase;
      const prevSig = setupCardSig(state);
      const prevSigSansModels = setupCardSigWithoutModels(state), prevModelsLoaded = state.modelsLoaded;
      const prevInheritedSig = JSON.stringify(state.inheritedPremises ?? null);
      const prevPicker = lastPickerSig;
      const nextInherited = resolveInheritedPremises(view, state.inheritedPremises);
      const next = applySolveViewToState(state, view);
      next.inheritedPremises = nextInherited;
      const nextInheritedSig = JSON.stringify(next.inheritedPremises ?? null);
      const nextPicker = JSON.stringify(getPickerSettings());
      if (prevPhase !== 'collapsed' && next.phase !== 'collapsed' && nextInheritedSig === prevInheritedSig) {
        const sameCard = setupCardSig(next) === prevSig && nextPicker === prevPicker && next.modelsLoaded === prevModelsLoaded;
        if (sameCard) return void Object.assign(state, next);
        // U2: only model fields changed (e.g. the model lists loaded): keep the statement textarea mounted.
        if (modelsInPlace && setupCardSigWithoutModels(next) === prevSigSansModels) {
          Object.assign(state, next);
          if (syncNoModelBanner(true)) return void modelsInPlace();
        }
      }
      state = next;
      render();
    },
    submitSetup,
    triggerPrefill: prefill.trigger,
  };
}
