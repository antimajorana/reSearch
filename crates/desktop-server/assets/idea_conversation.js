// Explore conversation state lives independently of the workflow controls.
import { openExploreSseBridge, postExploreMessage } from './idea_actions.js';

export function createExploreConversation(deps, { render, onEvent, reload, fetchSession, modelPayload }) {
  const drafts = deps.conversationDrafts || new Map();
  const post = deps.postExploreMessage || postExploreMessage;
  let sid, ui, source, timer, destroyed = false;
  let messages = [], citations = [], streamingText = '', error = null;
  let draft = { text: '', view: 'explore' };
  let busy = false, posting = false, generation = 0;

  function close() {
    clearTimeout(timer);
    source?.close?.();
    source = null;
    ui?.citeCtrl?.destroy?.();
    ui = null;
  }

  function fail(message) {
    clearTimeout(timer);
    const pending = draft.pending;
    if (pending) {
      messages = messages.filter(m => m !== pending);
      if (!draft.text.trim()) draft.text = pending.text;
      delete draft.pending;
    }
    busy = false;
    streamingText = '';
    error = message || 'Could not send message';
    render();
  }

  // SSE can miss a fast response before it opens, or when the user changes views.
  // Reconcile against the saved session without issuing another model request.
  function reconcile() {
    clearTimeout(timer);
    if (!busy || posting || destroyed) return;
    const seq = generation;
    timer = setTimeout(async () => {
      try {
        const data = await fetchSession(sid);
        if (destroyed || seq !== generation || !busy) return;
        if (data?.running === false) {
          await reload(sid, undefined, data);
          return;
        }
        for (const payload of data?.pending_approvals || []) {
          onEvent({ kind: 'approval_requested', payload });
        }
      } catch { /* Leave the live stream and the user's draft intact. */ }
      if (seq === generation) reconcile();
    }, 3500);
    timer.unref?.();
  }

  function connect() {
    if (destroyed || !sid || (draft.view !== 'conversation' && !busy)) {
      close();
      return;
    }
    if (source) return;
    const id = sid;
    const current = () => !destroyed && sid === id;
    source = openExploreSseBridge(id, deps, {
      onSessionEvent: d => { if (current()) onEvent(d); },
      onTextDelta: delta => {
        if (!current()) return;
        streamingText += delta;
        if (draft.view === 'conversation') ui?.updateStreaming?.(streamingText);
      },
      onTurnComplete: () => {
        if (!current()) return;
        clearTimeout(timer);
        streamingText = '';
        busy = false;
        delete draft.pending;
        void reload(id);
      },
      onTurnError: message => { if (current()) fail(message); },
    });
  }

  function sync(id, data, view) {
    if (id !== sid) {
      close();
      generation++;
      sid = id;
      draft = drafts.get(id) || { text: '', view: 'explore' };
      drafts.set(id, draft);
      messages = []; citations = []; streamingText = ''; error = null;
      busy = false; posting = false;
    }
    if (view?.conversation?.length) messages = [...view.conversation];
    else if (Array.isArray(data?.messages)) messages = [...data.messages];
    if (Array.isArray(view?.chat_citations)) citations = [...view.chat_citations];
    if (typeof data?.running === 'boolean' && !posting) {
      busy = data.running;
      if (!busy) {
        streamingText = '';
        if (draft.pending && messages.at(-1)?.role !== 'assistant') {
          if (!draft.text.trim()) draft.text = draft.pending.text;
          error = 'No answer was saved. You can edit and resend your question.';
        }
        delete draft.pending;
      }
    }
    connect();
    reconcile();
  }

  async function send(text) {
    if (!sid || busy || !text || destroyed) return;
    const seq = ++generation;
    const sent = { role: 'user', text };
    const saved = draft;
    draft.pending = sent;
    draft.text = '';
    messages = [...messages, sent];
    busy = true; posting = true; error = null;
    connect();
    render();
    try {
      const res = await post(sid, { prompt: text, ...modelPayload() }, deps.fetchFn);
      if (destroyed || seq !== generation) return;
      if (res?.reply) {
        delete draft.pending;
        messages.push({ role: 'assistant', text: String(res.reply) });
        busy = false;
        render();
      }
    } catch (err) {
      if (!destroyed && seq === generation) fail(err?.message);
      else if (saved.pending === sent && !saved.text.trim()) saved.text = text;
    } finally {
      if (!destroyed && seq === generation) { posting = false; reconcile(); }
    }
  }

  function switchView(next, prompt) {
    draft.view = next === 'conversation' ? 'conversation' : 'explore';
    if (prompt && !draft.text.trim()) draft.text = prompt;
    connect();
    render();
    if (prompt) ui?.inputEl?.focus?.();
  }

  return {
    sync,
    addCitations(record) {
      if (record.turn_seq) citations = citations.filter(c => c.turn_seq !== record.turn_seq);
      citations.push(record);
      if (draft.view === 'conversation') render();
    },
    props: () => ({
      activeView: draft.view, onSwitchView: switchView,
      messages, chatCitations: citations, streamingText, chatBusy: busy, chatError: error,
      draftText: draft.text, onDraftChange: text => { draft.text = text; },
      onSendMessage: send,
      onChatMount: next => { ui?.citeCtrl?.destroy?.(); ui = next; },
    }),
    destroy() { destroyed = true; generation++; close(); },
  };
}
