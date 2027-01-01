// Mode-specific center-stage mounter for Solve (`solve_setup.js` + `solve_steps.js` + `solve_transcribe.js`
// + `solve_artifacts.js`) and Explore (`idea_setup.js` + `idea.js`, X3/X4). Keeps `app.js` isolated;
// zero `innerHTML` writes; race-guarded by syncSeq.
import * as api from './api.js';
import {
  detectModelConnected, dismissProjectsOverlay, maybeRestoreHomeExplore, ensureIdeaStylesheet,
  fileAndRefreshSession, mapPendingApprovalGrants, navigateLessonOrigin, normalizeConnectedModels,
  normalizeMode, openSolveSessionSource, resolveStageConnectedModels, resolveStageGrant,
  solveDagSig, submitSolveStepCorrection,
} from './mode_stages_helpers.js';
import { createApprovalCard } from './approval_card.js';
import { createExploreSessionController } from './idea.js';
import { renderIdeaSetupCard } from './idea_setup.js';
import { mountUsedLessonsDisclosure } from './lesson_remember.js';
import { SOLVE_ARTIFACTS_TAB, registerSolveTab, renderSolveArtifacts } from './solve_artifacts.js';
import { createSolveSetupView } from './solve_setup.js';
import { snapshotSolveDraft } from './solve_state.js';
import { clearDraft, loadDraft, loadExploreDraft, saveDraft, saveExploreDraft } from './solve_state_roles.js';
import { defaultFetchJson, renderSessionTitleSafe, syncSessionTitleInUi, renderSolveLoadingPlaceholder, resolveAuthToken, solveInitialFromHandoff } from './solve_handoff_seed.js';
import { createSolveWorkspace } from './solve_steps.js';
import { SOLVE_TRANSCRIBE_TAB } from './solve_transcribe.js';

export { normalizeConnectedModels };

export function createModeStagesController(deps = {}) {
  const apiMod = deps.api || api;
  const customFetch = typeof deps.fetchJson === 'function';
  const fetchJson = customFetch
    ? deps.fetchJson
    : (method, path, body) => defaultFetchJson(apiMod, method, path, body);
  const modeBySession = new Map(), conversationDrafts = new Map();
  const solveDrafts = new Map(), followUpDrafts = new Map(), guidanceDrafts = new Map();
  let exploreDraft = loadExploreDraft(), exploreSetup = null;
  const solveTabs = new Map();
  registerSolveTab(solveTabs, SOLVE_ARTIFACTS_TAB);
  registerSolveTab(solveTabs, SOLVE_TRANSCRIBE_TAB);
  let syncSeq = 0;
  let mountedSessionId = null;
  let mountedMode = null;
  let activeSolveView = null;
  let activeSolveWorkspace = null;
  let activeSolveArtifacts = null;
  let activeLessonsWidget = null;
  let activeExploreCtrl = null;
  let activeModelsCleanup = null;
  let solvePollTimer = null;
  let creatingSolve = false, desiredSessionId = null;
  let inFlightMount = null;

  const getEl = (id) => (typeof deps.getElementById === 'function'
    ? deps.getElementById(id)
    : (typeof document !== 'undefined' && typeof document.getElementById === 'function' ? document.getElementById(id) : null));

  function setShellStageAttr(stage) {
    const shell = getEl('app-shell');
    if (!shell) return;
    if (stage) shell.setAttribute('data-mode-stage', stage);
    else if (typeof shell.removeAttribute === 'function') shell.removeAttribute('data-mode-stage');
  }

  function clearStage(el) {
    if (!el) return;
    el.hidden = true;
    if (typeof el.replaceChildren === 'function') el.replaceChildren();
  }

  const resolveGrant = (sessionId, grant, approved) =>
    resolveStageGrant({ sessionId, grant, approved, customFetch, apiMod, fetchJson });
  const resolveConnectedModels = () => resolveStageConnectedModels(deps, { customFetch, apiMod });

  function leaveStage() {
    if (activeSolveView && mountedSessionId) {
      const draft = snapshotSolveDraft(activeSolveView.getState());
      if (draft) { solveDrafts.set(mountedSessionId, draft); saveDraft(`solve.${mountedSessionId}`, draft); }
      activeSolveView.destroy();
    }
    activeSolveView = null;
    if (exploreSetup) {
      exploreDraft = exploreSetup.getDraft();
      saveExploreDraft(exploreDraft);
      exploreSetup.destroy();
      exploreSetup = null;
    }
    activeExploreCtrl?.destroy?.();
    activeExploreCtrl = null;
    if (solvePollTimer) { clearTimeout(solvePollTimer); solvePollTimer = null; }
    if (activeModelsCleanup) { try { activeModelsCleanup(); } finally { activeModelsCleanup = null; } }
    if (activeSolveWorkspace) { try { activeSolveWorkspace.destroy(); } finally { activeSolveWorkspace = null; } }
    if (activeSolveArtifacts) { try { activeSolveArtifacts.destroy(); } finally { activeSolveArtifacts = null; } }
    if (activeLessonsWidget) { try { activeLessonsWidget.destroy(); } finally { activeLessonsWidget = null; } }
  }

  function resetStages(nextSessionId = null, nextMode = null) {
    leaveStage();
    mountedSessionId = nextSessionId;
    mountedMode = nextMode;
    setShellStageAttr(null);
    clearStage(getEl('solve-session-stage'));
    clearStage(getEl('explore-session-stage'));
    maybeRestoreHomeExplore(getEl, nextSessionId);
  }

  function mountSolveStage(sessionId, seq) {
    const promise = (async () => {
      const solveHost = getEl('solve-session-stage');
      if (!solveHost) return null;
      leaveStage();
      clearStage(getEl('explore-session-stage'));
      const homeCard = getEl('home-explore-card');
      if (homeCard) homeCard.hidden = true;
      setShellStageAttr('solve');
      solveHost.hidden = false;

      const doc = solveHost.ownerDocument || (typeof document !== 'undefined' ? document : null);
      renderSolveLoadingPlaceholder(doc, solveHost);

      const encSid = encodeURIComponent(sessionId);
      let connectedModels = [];
      let modelsLoaded = false;
      const modelsP = resolveConnectedModels().then((list) => {
        modelsLoaded = true;
        connectedModels = list;
        if (seq === syncSeq) {
          if (activeSolveView) {
            activeSolveView.applyView({
              connected_models: connectedModels,
              model_connected: connectedModels.length > 0 || detectModelConnected(deps),
            });
          }
          if (activeSolveWorkspace) {
            currentView = { ...(currentView || {}), connected_models: connectedModels };
            activeSolveWorkspace.setConnectedModels(connectedModels);
          }
        }
        return list;
      });
      const handoffsP = ((!customFetch || typeof deps.api?.getHandoffs === 'function')
        && typeof apiMod?.getHandoffs === 'function'
        ? apiMod.getHandoffs(sessionId)
        : fetchJson('GET', `/api/sessions/${encSid}/handoffs`)).catch(() => null);
      const [viewData, handoffs] = await Promise.all([
        fetchJson('GET', `/api/sessions/${encSid}/solve/view`),
        handoffsP,
      ]);
      await Promise.resolve();
      if (seq !== syncSeq) return null;

      const makeSlot = (cls) => { const div = doc.createElement('div'); div.className = cls; return div; };
      const lessonsSlot = makeSlot('solve-stage-lessons-slot');
      const setupSlot = makeSlot('solve-stage-setup-slot');
      const bannerSlot = makeSlot('solve-stage-banner-slot');
      const pendingSlot = makeSlot('solve-stage-pending-slot');
      const workspaceSlot = makeSlot('solve-stage-workspace-slot');
      solveHost.replaceChildren(lessonsSlot, setupSlot, bannerSlot, pendingSlot, workspaceSlot);

      let currentView = viewData && typeof viewData === 'object' ? { ...viewData } : {};
      if (connectedModels.length > 0) currentView.connected_models = connectedModels;
      let pendingCardApi = null;
      const lessonDeps = { ...deps, onNavigateOrigin: (origin) => navigateLessonOrigin(origin, deps, doc) };
      const showStageBanner = (msg, tone = 'err', action = null) => {
        bannerSlot.replaceChildren();
        if (!msg) return;
        const box = doc.createElement('div');
        box.className = tone === 'warn' ? 'solve-warning-banner' : 'solve-error-banner';
        box.setAttribute('data-testid', 'solve-stage-banner');
        box.setAttribute('role', 'alert');
        if (!action) box.textContent = String(msg);
        else {
          const text = doc.createElement('span'), btn = doc.createElement('button');
          text.textContent = `${msg} `; btn.type = 'button'; btn.className = 'pill-btn sm'; btn.textContent = action.label;
          btn.setAttribute('data-action', action.id); btn.addEventListener('click', action.run);
          box.append(text, btn);
        }
        bannerSlot.appendChild(box);
      };
      const syncPendingApprovals = (v) => {
        const grants = mapPendingApprovalGrants(v);
        if (grants.length === 0) { pendingCardApi = null; pendingSlot.replaceChildren(); return; }
        const answer = async (g, ok) => {
          const r = await resolveGrant(sessionId, g, ok);
          try { applyUpdatedView(await fetchJson('GET', `/api/sessions/${encSid}/solve/view`)); } catch { /* ignore */ }
          return r;
        };
        if (pendingCardApi) pendingCardApi.update(grants, { preTurnSupported: true });
        else pendingCardApi = createApprovalCard(pendingSlot, {
          title: 'Waiting for your approval', grants, preTurnSupported: true,
          onAllowGrant: (g) => answer(g, true), onDenyGrant: (g) => answer(g, false),
        });
      };
      const artifactOpts = {
        sessionId,
        fetchFn: deps.fetchArtifact || deps.fetch || (typeof fetch === 'function' ? fetch : null),
        getToken: () => (typeof deps.getToken === 'function' ? deps.getToken() : resolveAuthToken(apiMod)),
        urlApi: deps.urlApi,
        scheduleRevoke: deps.scheduleRevoke,
      };

      const scheduleRunningPoll = () => {
        if (solvePollTimer) { clearTimeout(solvePollTimer); solvePollTimer = null; }
        if (seq !== syncSeq || (customFetch && deps.pollIntervalMs == null)) return;
        const isRunning = Boolean(currentView?.run_state?.running || currentView?.run_state?.state === 'running');
        if (!isRunning) return;
        solvePollTimer = setTimeout(async () => {
          solvePollTimer = null;
          if (seq !== syncSeq) return;
          try {
            applyUpdatedView(await fetchJson('GET', `/api/sessions/${encSid}/solve/view`));
          } catch { scheduleRunningPoll(); }
        }, deps.pollIntervalMs ?? 1000);
      };

      let lastDagSig = solveDagSig(currentView);
      const notifyDagIfChanged = (v) => {
        const nextSig = solveDagSig(v);
        if (nextSig === lastDagSig) return;
        lastDagSig = nextSig;
        if (typeof deps.refreshDag === 'function') { try { deps.refreshDag(sessionId); } catch { /* ignore */ } }
        else if (typeof document !== 'undefined') import('./canvas_dag.js').then((m) => m.refreshDag?.(sessionId)).catch(() => {});
      };

      const applyUpdatedView = (nextView, { updateSetup = true } = {}) => {
        if (!nextView || typeof nextView !== 'object' || seq !== syncSeq) return currentView;
        currentView = { ...(currentView || {}), ...nextView };
        if (updateSetup && activeSolveView) activeSolveView.applyView(currentView);
        syncPendingApprovals(currentView);
        if (activeSolveWorkspace) activeSolveWorkspace.update(currentView);
        if (currentView?.lessons_supplied?.count > 0) {
          if (activeLessonsWidget) activeLessonsWidget.update(currentView.lessons_supplied);
          else activeLessonsWidget = mountUsedLessonsDisclosure(lessonsSlot, currentView.lessons_supplied, lessonDeps);
        }
        notifyDagIfChanged(currentView);
        // F22: Continue/Retry/auto-continue and repair rounds never pass the composer; tell the rail.
        globalThis.__reSearchSessionRail?.setRunning?.(sessionId, Boolean(currentView?.run_state?.running || currentView?.run_state?.state === 'running'));
        scheduleRunningPoll();
        return currentView;
      };

      const postAndRefresh = async (path, body = {}) => {
        const res = await fetchJson('POST', path, body);
        showStageBanner('');
        const nextView = res?.view || await fetchJson('GET', `/api/sessions/${encSid}/solve/view`);
        applyUpdatedView(nextView);
        if (res && typeof res === 'object') return res.view ? res : { ...res, view: currentView };
        return { ok: true, view: currentView };
      };
      // A Continue refused at the run budget offers Edit setup, where the full budget cap is raised.
      const raiseBudget = { id: 'raise-budget', label: 'Edit setup', run: () => setupSlot.querySelector('[data-action="edit-setup"]')?.click() };
      const safePost = (path, body = {}) => postAndRefresh(path, body).catch((err) => {
        showStageBanner(err?.message || 'Solve action failed.', 'err', err?.status === 409 && /^Run budget reached/.test(err?.message || '') ? raiseBudget : null);
        return { ok: false, error: err?.message || 'Solve action failed.' };
      });

      const handoffSeed = !viewData?.setup ? solveInitialFromHandoff(handoffs) : null;
      const rawDraft = solveDrafts.get(sessionId) ?? loadDraft(`solve.${sessionId}`);
      solveDrafts.delete(sessionId);
      const draft = rawDraft && typeof rawDraft === 'object' && rawDraft.fields && typeof rawDraft.fields === 'object' && rawDraft.revision === (viewData?.setup?.revision ?? null) ? rawDraft : null;
      if (rawDraft && !draft) clearDraft(`solve.${sessionId}`);
      const view = createSolveSetupView(setupSlot, {
        sessionId,
        initial: {
          modelConnected: connectedModels.length > 0 || detectModelConnected(deps),
          connectedModels, modelsLoaded,
          ...(handoffSeed || {}),
          draft,
        },
        onPrefill: (body) => (seq === syncSeq ? fetchJson('POST', `/api/sessions/${encSid}/solve/prefill`, body) : Promise.resolve(null)),
        onSubmitSetup: async (body) => {
          showStageBanner('');
          const hadSetup = Boolean(currentView?.setup);
          const canRun = view.getState().modelConnected;
          const res = await fetchJson('POST', `/api/sessions/${encSid}/solve/setup`, body);
          if (res?.title && seq === syncSeq) syncSessionTitleInUi(getEl('active-session-title'), sessionId, res.title);
          if (res?.view || res?.artifacts) applyUpdatedView(res.view || res, { updateSetup: false });
          const hasModel = Boolean(
            connectedModels.length > 0 || body?.roles?.solver?.provider
            || res?.view?.model_connected || currentView?.model_connected || detectModelConnected(deps),
          );
          if (canRun && !hadSetup && !body?.ask_before_running && seq === syncSeq && hasModel) {
            try {
              const contBody = body?.reasoning_effort ? { reasoning_effort: body.reasoning_effort } : {};
              const cont = await postAndRefresh(`/api/sessions/${encSid}/solve/continue`, contBody);
              if (currentView?.cli_review?.on_cli_route && currentView?.cli_review?.notice) {
                showStageBanner(currentView.cli_review.notice, 'warn');
              }
              return { ...(res && typeof res === 'object' ? res : {}), view: cont?.view || currentView, started: true };
            } catch (err) {
              showStageBanner(err?.message || 'Setup saved, but automatic Solve run could not start.');
            }
          } else if (currentView?.cli_review?.on_cli_route && currentView?.cli_review?.notice) {
            showStageBanner(currentView.cli_review.notice, 'warn');
          }
          return res;
        },
        onAllowGrant: (grant) => resolveGrant(sessionId, grant, true),
        onDenyGrant: (grant) => resolveGrant(sessionId, grant, false),
        onRecheck: () => safePost(`/api/sessions/${encSid}/solve/recheck`, {}),
        ...(deps.solveOpts || {}),
      });
      if (viewData) {
        view.applyView({ ...viewData, model_connected: Boolean(viewData.model_connected || connectedModels.length > 0) });
      }
      if (!viewData?.setup) void view.triggerPrefill();
      if (typeof doc?.addEventListener === 'function') {
        const onModelsUpdated = (ev) => {
          if (seq !== syncSeq || !activeSolveView) return;
          connectedModels = normalizeConnectedModels(ev?.detail);
          activeSolveView.applyView({
            connected_models: connectedModels,
            model_connected: connectedModels.length > 0 || detectModelConnected(deps),
          });
          if (activeSolveWorkspace) {
            currentView = { ...(currentView || {}), connected_models: connectedModels };
            activeSolveWorkspace.setConnectedModels(connectedModels);
          }
        };
        doc.addEventListener('research:models-updated', onModelsUpdated);
        activeModelsCleanup = () => doc.removeEventListener?.('research:models-updated', onModelsUpdated);
      }
      syncPendingApprovals(currentView);
      scheduleRunningPoll();
      if (currentView?.lessons_supplied?.count > 0) {
        activeLessonsWidget = mountUsedLessonsDisclosure(lessonsSlot, currentView.lessons_supplied, lessonDeps);
      }

      const artifactsTab = {
        id: SOLVE_ARTIFACTS_TAB.id,
        label: SOLVE_ARTIFACTS_TAB.label,
        mount(panel, ctx) {
          const sec = (ctx.document || doc).createElement('section');
          sec.className = 'solve-artifacts-section';
          panel.appendChild(sec);
          const apiRef = renderSolveArtifacts(sec, ctx.view, { ...artifactOpts, hideWhenEmpty: false, document: ctx.document });
          activeSolveArtifacts = apiRef;
          return {
            update: (v) => apiRef.update(v),
            destroy: () => { if (activeSolveArtifacts === apiRef) activeSolveArtifacts = null; apiRef.destroy(); sec.remove?.(); },
          };
        },
      };
      const katexImpl = deps.katex ?? (typeof globalThis !== 'undefined' ? (globalThis.window?.katex ?? globalThis.katex ?? null) : null);
      activeSolveWorkspace = createSolveWorkspace(workspaceSlot, currentView, {
        document: doc,
        sessionId, followUpDrafts, guidanceDrafts,
        onNotebook: body => safePost(`/api/sessions/${encSid}/solve/notebook`, body),
        token: resolveAuthToken(apiMod),
        getToken: artifactOpts.getToken,
        fetch: artifactOpts.fetchFn,
        urlApi: artifactOpts.urlApi,
        scheduleRevoke: artifactOpts.scheduleRevoke,
        katex: katexImpl,
        extraTabs: [SOLVE_TRANSCRIBE_TAB, artifactsTab],
        reviewEnabled: true,
        onReviewModel: (step, reviewOpts) => safePost(`/api/sessions/${encSid}/solve/review`, {
          ...(step?.entry_id ? { entry_id: step.entry_id } : {}),
          ...(reviewOpts?.verifier ? { verifier: reviewOpts.verifier } : {}),
        }),
        onAck: (_step, payload) => postAndRefresh(`/api/sessions/${encSid}/solve/ack`, payload),
        onAttachSource: (_step, payload) => postAndRefresh(`/api/sessions/${encSid}/solve/attach-source`, payload),
        onAddCheck: (_step, payload) => postAndRefresh(`/api/sessions/${encSid}/solve/check`, payload),
        onRerunChecks: (payload) => postAndRefresh(`/api/sessions/${encSid}/solve/recheck`, payload || {}),
        onTranscribe: (payload) => postAndRefresh(`/api/sessions/${encSid}/solve/transcribe`, payload),
        onOpenSource: (target) => openSolveSessionSource(sessionId, target, deps),
        onContinue: (note) => {
          const isDomEv = note && typeof note === 'object' && (typeof note.preventDefault === 'function' || 'isTrusted' in note || 'target' in note);
          const payload = typeof note === 'string' && note ? { note } : (note && typeof note === 'object' && !isDomEv ? note : {});
          return safePost(`/api/sessions/${encSid}/solve/continue`, payload);
        },
        onRetry: () => safePost(`/api/sessions/${encSid}/solve/continue`, {}),
        onStop: () => safePost(`/api/sessions/${encSid}/stop`, {}),
        onFork: async (step) => {
          const atSeq = Number.isFinite(Number(step?.seq)) ? { at_seq: Number(step.seq) } : {};
          const res = await fetchJson('POST', `/api/sessions/${encSid}/fork`, atSeq);
          const forkId = res?.new_session || res?.id || res?.session?.id;
          if (forkId) {
            modeBySession.set(forkId, 'solve');
            const titleEl = getEl('active-session-title');
            const forkTitle = `Fork of ${titleEl?.dataset?.rawTitle || titleEl?.textContent || sessionId}`;
            if (titleEl) renderSessionTitleSafe(titleEl, forkTitle);
            const rail = typeof globalThis !== 'undefined' ? globalThis.__reSearchSessionRail : null;
            const handled = rail ? await rail.upsertSession?.({ id: forkId, title: forkTitle, mode: 'solve', archived: false }, { select: true }) : false;
            if (!handled && mountedSessionId !== forkId) {
              await mountSolveStage(forkId, ++syncSeq);
            }
          }
          return res;
        },
        onStepCorrected: (payload) => submitSolveStepCorrection({ payload, currentView, deps, postAndRefresh, encSid }),
        ...(deps.solveWorkspaceOpts || {}),
      });

      activeSolveView = view;
      mountedSessionId = sessionId;
      mountedMode = 'solve';
      return view;
    })();
    inFlightMount = { sessionId, seq, promise };
    return promise.finally(() => {
      if (inFlightMount?.promise === promise) inFlightMount = null;
    });
  }

  async function mountExploreStage(sessionId, seq, preloadedIdea = null, initialModelChoice = null) {
    const exploreHost = getEl('explore-session-stage');
    if (!exploreHost) return null;
    ensureIdeaStylesheet();
    leaveStage();
    clearStage(getEl('solve-session-stage'));
    const homeCard = getEl('home-explore-card');
    if (homeCard) homeCard.hidden = true;
    setShellStageAttr('explore');
    exploreHost.hidden = false;

    const ctrl = createExploreSessionController(exploreHost, {
      conversationDrafts,
      hasModel: detectModelConnected(deps),
      ...(initialModelChoice ? { modelChoice: initialModelChoice } : {}),
      ...(deps.exploreDeps || {}),
    });
    activeExploreCtrl = ctrl;
    mountedSessionId = sessionId;
    mountedMode = 'explore';
    if (preloadedIdea) {
      ctrl.setSessionView(sessionId, preloadedIdea, detectModelConnected(deps));
      return ctrl;
    }
    await ctrl.loadSession(sessionId, detectModelConnected(deps));
    return seq === syncSeq ? ctrl : null;
  }

  async function syncFromRail(activeSessionId, sessions = []) {
    desiredSessionId = activeSessionId || null;
    if (Array.isArray(sessions)) {
      for (const s of sessions) if (s?.id && s?.mode) modeBySession.set(s.id, normalizeMode(s.mode));
    }
    if (!activeSessionId) {
      if (mountedMode === 'explore-setup' && getEl('app-shell')?.getAttribute?.('data-session-mode') === 'explore') {
        return null;
      }
      syncSeq += 1;
      resetStages(null, null);
      return null;
    }
    const cachedMode = modeBySession.get(activeSessionId) || null;
    if (!inFlightMount && activeSessionId === mountedSessionId && mountedMode && (!cachedMode || cachedMode === mountedMode)) {
      return mountedMode === 'solve' ? activeSolveView : mountedMode === 'explore' ? activeExploreCtrl : null;
    }
    if (inFlightMount?.sessionId === activeSessionId && inFlightMount.seq === syncSeq && (!cachedMode || cachedMode === 'solve')) {
      try { return await inFlightMount.promise; } catch { return null; }
    }
    const seq = ++syncSeq;
    let mode = cachedMode;
    if (!mode) {
      try {
        const sess = (!customFetch && typeof apiMod.getSession === 'function')
          ? await apiMod.getSession(activeSessionId)
          : await fetchJson('GET', `/api/sessions/${encodeURIComponent(activeSessionId)}`);
        if (seq !== syncSeq) return null;
        mode = normalizeMode(sess?.mode);
        modeBySession.set(activeSessionId, mode);
      } catch {
        if (seq !== syncSeq) return null;
        mode = 'research';
      }
    }
    if (!inFlightMount && mode === mountedMode && activeSessionId === mountedSessionId && (mode === 'solve' || mode === 'explore')) {
      return mode === 'solve' ? activeSolveView : activeExploreCtrl;
    }
    if (mode === 'solve') {
      if (inFlightMount?.sessionId === activeSessionId && inFlightMount.seq === syncSeq) {
        try { return await inFlightMount.promise; } catch { return null; }
      }
      try { return await mountSolveStage(activeSessionId, seq); } catch { return null; }
    }
    if (mode === 'explore') { try { return await mountExploreStage(activeSessionId, seq); } catch { return null; } }
    resetStages(activeSessionId, mode);
    return null;
  }

  async function openNewSolveSession(createOpts = {}) {
    if (creatingSolve) return null;
    creatingSolve = true;
    dismissProjectsOverlay(getEl);
    const nav = typeof globalThis !== 'undefined' ? globalThis.__reSearchNav : null;
    const nav0 = nav?.claim?.(), seq0 = ++syncSeq, prevId = desiredSessionId;
    try {
      const payload = { mode: 'solve', ...(createOpts && typeof createOpts === 'object' ? createOpts : {}) };
      const res = (!customFetch && typeof apiMod.createSession === 'function')
        ? await apiMod.createSession(payload)
        : await fetchJson('POST', '/api/sessions', payload);
      const id = res?.id || res?.session?.id || res?.session_id;
      if (id) modeBySession.set(id, 'solve');
      if (!id || (nav0 != null ? nav.current() !== nav0 : (syncSeq !== seq0 && desiredSessionId !== prevId))) return id ? res : null;
      const title = String(res?.title || res?.session?.title || 'Solve');
      const titleEl = getEl('active-session-title');
      if (titleEl) renderSessionTitleSafe(titleEl, title);
      const rail = typeof globalThis !== 'undefined' ? globalThis.__reSearchSessionRail : null;
      const seq1 = syncSeq;
      const handled = rail ? await rail.upsertSession?.({ id, title, mode: 'solve', archived: false }, { select: true }) : false;
      if (handled ? (desiredSessionId !== id || (nav0 != null && nav.current() !== nav0 + 1)) : syncSeq !== seq1) return res;
      if (inFlightMount?.sessionId === id && inFlightMount.seq === syncSeq) await inFlightMount.promise;
      else if (!handled || mountedSessionId !== id || mountedMode !== 'solve') await mountSolveStage(id, ++syncSeq);
      await fileAndRefreshSession(rail, id);
      return res;
    } finally {
      creatingSolve = false;
    }
  }

  function openNewExploreSetup(opts = {}) {
    const exploreHost = getEl('explore-session-stage');
    if (!exploreHost) return null;
    dismissProjectsOverlay(getEl);
    if (exploreSetup) { getEl('idea-setup-text')?.focus?.(); return exploreSetup; }
    leaveStage();
    syncSeq += 1;
    desiredSessionId = null;
    mountedSessionId = null;
    mountedMode = 'explore-setup';
    clearStage(getEl('solve-session-stage'));
    const homeCard = getEl('home-explore-card');
    if (homeCard) homeCard.hidden = true;
    ensureIdeaStylesheet();
    setShellStageAttr('explore');
    const shell = getEl('app-shell');
    if (shell && typeof shell.setAttribute === 'function') shell.setAttribute('data-session-mode', 'explore');
    exploreHost.hidden = false;
    const form = renderIdeaSetupCard(exploreHost, {
      hasModel: detectModelConnected(deps),
      draft: exploreDraft,
      onInvestigate: (id) => globalThis.__reSearchSessionRail?.investigatePaper?.(id),
      ...opts,
      onCreated: (res) => {
        exploreDraft = null; clearDraft('explore');
        if (form !== exploreSetup) return fileAndRefreshSession(globalThis.__reSearchSessionRail, res?.id);
        return openExploreCreated(res);
      },
    });
    const saveExp = () => { if (form === exploreSetup) { exploreDraft = form.getDraft(); saveExploreDraft(exploreDraft); } };
    form?.element?.addEventListener?.('input', saveExp);
    form?.element?.addEventListener?.('change', saveExp);
    exploreSetup = form;
    getEl('idea-setup-text')?.focus?.();
    return form;
  }

  async function openExploreCreated(res) {
    const id = res?.id || res?.session?.id || res?.session_id;
    if (!id) return null;
    const nav = typeof globalThis !== 'undefined' ? globalThis.__reSearchNav : null;
    const nav0 = nav?.claim?.();
    modeBySession.set(id, 'explore');
    const title = String(res?.title || res?.session?.title || 'Explore');
    const titleEl = getEl('active-session-title');
    if (titleEl && (res?.title || res?.session?.title)) renderSessionTitleSafe(titleEl, title);
    const rail = typeof globalThis !== 'undefined' ? globalThis.__reSearchSessionRail : null;
    await rail?.upsertSession?.({ id, title, mode: 'explore', archived: false }, { select: false });
    const initialChoice = res?.default_provider && res?.default_model
      ? { provider: res.default_provider, model: res.default_model, effort: res.reasoning_effort || '' }
      : null;
    const seq0 = ++syncSeq;
    const ctrl = await mountExploreStage(id, seq0, res?.idea || null, initialChoice);
    if (seq0 === syncSeq && (nav0 == null || nav.current() === nav0)
      && typeof CustomEvent === 'function' && typeof document !== 'undefined' && typeof document.dispatchEvent === 'function') {
      document.dispatchEvent(new CustomEvent('re-search:session-activated', {
        detail: { id, mode: 'explore', session: res?.session || res },
      }));
    }
    await fileAndRefreshSession(rail, id);
    return ctrl;
  }

  return {
    syncFromRail, openNewSolveSession, openNewExploreSetup, openExploreCreated,
    discardDraft(id) {
      conversationDrafts.delete(id);
      solveDrafts.delete(id); clearDraft(`solve.${id}`);
      followUpDrafts.delete(id); guidanceDrafts.delete(id); clearDraft(`guidance.${id}`);
      if (mountedSessionId === id && activeSolveView) { activeSolveView.destroy(); activeSolveView = null; }
    },
    getActiveMode: () => mountedMode, getActiveSessionId: () => mountedSessionId,
    getSolveView: () => activeSolveView, getSolveWorkspace: () => activeSolveWorkspace,
    getExploreController: () => activeExploreCtrl,
    getSolveArtifacts: () => activeSolveArtifacts,
    getSolveTabs: () => Array.from(solveTabs.values()),
  };
}

if (typeof globalThis !== 'undefined') {
  globalThis.__reSearchModeStages = createModeStagesController();
}
