// Only the latest statement may supply task defaults. Run flushes a pending edit
// immediately and joins any in-flight request instead of saving the previous inputs.
export function createSolvePrefill(request, getBody, apply, onError, delay = 250) {
  let version = 0, timer = null, pending = null;
  function cancel() {
    version += 1;
    clearTimeout(timer);
    timer = pending = null;
  }
  async function load(seq) {
    try {
      const response = await request(getBody());
      if (seq === version && response) apply(response);
    } catch (error) {
      if (seq === version) onError(error);
      return false;
    }
    return seq === version;
  }
  function trigger() {
    if (!request) return;
    cancel();
    const seq = version;
    pending = load(seq).finally(() => { if (seq === version) pending = null; });
    return pending;
  }
  function schedule(event) {
    if (!request) return;
    cancel();
    if (!event?.isComposing) timer = setTimeout(trigger, delay);
  }
  return { trigger, schedule, cancel, flush: () => timer !== null ? trigger() : pending };
}
