export function makeFakeDom() {
  const byId = new Map();
  const docListeners = new Map();

  const makeEl = (tag = 'div', id = '') => {
    let text = '';
    const attrs = new Map();
    const classes = new Set();
    const listeners = new Map();
    const node = {
      tagName: String(tag).toUpperCase(),
      id,
      parentElement: null,
      children: [],
      options: [],
      dataset: {},
      style: {},
      hidden: false,
      disabled: false,
      open: false,
      tabIndex: 0,
      title: '',
      value: '',
      classList: {
        add: (...cs) => cs.forEach((c) => classes.add(c)),
        remove: (...cs) => cs.forEach((c) => classes.delete(c)),
        contains: (c) => classes.has(c),
        toggle: (c, force) => {
          const next = force === undefined ? !classes.has(c) : Boolean(force);
          if (next) classes.add(c);
          else classes.delete(c);
          return next;
        },
      },
      get textContent() { return text; },
      set textContent(v) { text = String(v ?? ''); },
      setAttribute(k, v) { attrs.set(k, String(v)); },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      removeAttribute(k) { attrs.delete(k); },
      append(...nodes) {
        for (const n of nodes) {
          if (n && typeof n === 'object') n.parentElement = this;
          this.children.push(n);
        }
      },
      replaceChildren(...nodes) {
        this.children = [];
        text = '';
        this.append(...nodes);
      },
      contains(target) {
        if (target === this) return true;
        return this.children.some((c) => c.contains?.(target));
      },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      dispatch(type, ev = {}) {
        const event = {
          prevented: false,
          stopped: false,
          preventDefault() { this.prevented = true; },
          stopPropagation() { this.stopped = true; },
          target: this,
          ...ev,
        };
        for (const fn of listeners.get(type) || []) fn(event);
        return event;
      },
      focus() { doc.activeElement = this; },
    };
    if (id) byId.set(id, node);
    return node;
  };

  const doc = {
    activeElement: null,
    getElementById: (id) => byId.get(id) || null,
    querySelectorAll: () => [],
    addEventListener(type, fn) {
      if (!docListeners.has(type)) docListeners.set(type, []);
      docListeners.get(type).push(fn);
    },
    dispatchDoc(type, ev = {}) {
      for (const fn of docListeners.get(type) || []) fn(ev);
    },
  };

  return { doc, makeEl, byId };
}
