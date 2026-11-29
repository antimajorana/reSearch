// Link [e-N] proof-step citations inside rendered assistant prose (`#24`).
// Builds pure DOM buttons; zero innerHTML writes.

const STEP_GROUP_RE = /\[(e-\d+(?:\s*,\s*e-\d+)*)\]/g;
const STEP_PART_RE = /e-\d+/g;
const SKIP_TAGS = new Set(['CODE', 'PRE', 'BUTTON', 'A', 'SCRIPT', 'STYLE']);
const SKIP_CLASSES = new Set(['katex', 'katex-display', 'math-source-fallback', 'math-pending']);
const STEP_CITE_TITLE = 'Opens this proof step; the app has not checked that it supports the sentence';

function shouldSkip(node) {
  if (!node || node.nodeType === 3) return false;
  if (SKIP_TAGS.has(String(node.tagName || '').toUpperCase())) return true;
  for (const cls of SKIP_CLASSES) {
    if (node.classList?.contains?.(cls)) return true;
  }
  return String(node.className || '').split(/\s+/).some((cls) => SKIP_CLASSES.has(cls));
}

function replaceTextWithStepCites(doc, text, onInspect) {
  STEP_GROUP_RE.lastIndex = 0;
  const nodes = [];
  let last = 0;
  let changed = false;

  for (const match of text.matchAll(STEP_GROUP_RE)) {
    const group = match[0];
    const inner = match[1];
    const ids = inner.match(STEP_PART_RE);
    if (!ids || ids.length === 0) continue;

    if (match.index > last) nodes.push(doc.createTextNode(text.slice(last, match.index)));
    ids.forEach((entryId, idx) => {
      if (idx > 0) nodes.push(doc.createTextNode(', '));
      const btn = doc.createElement('button');
      btn.type = 'button';
      btn.className = 'step-cite';
      btn.textContent = `[${entryId}]`;
      btn.title = STEP_CITE_TITLE;
      if (typeof btn.setAttribute === 'function') btn.setAttribute('data-entry-id', entryId);
      if (btn.dataset) btn.dataset.entryId = entryId;
      btn.addEventListener('click', () => onInspect?.(entryId));
      nodes.push(btn);
    });
    last = match.index + group.length;
    changed = true;
  }

  if (!changed) return null;
  if (last < text.length) nodes.push(doc.createTextNode(text.slice(last)));
  return nodes;
}

function walk(doc, node, onInspect) {
  if (!node || shouldSkip(node)) return;
  const list = [...(node.childNodes || node.children || [])];
  for (const child of list) {
    if (child.nodeType === 3) {
      const value = child.nodeValue ?? child.textContent ?? '';
      if (!value.includes('[e-')) continue;
      const replacement = replaceTextWithStepCites(doc, value, onInspect);
      if (!replacement) continue;
      if (typeof child.replaceWith === 'function') {
        child.replaceWith(...replacement);
      } else if (typeof node.insertBefore === 'function' && typeof node.removeChild === 'function') {
        for (const item of replacement) node.insertBefore(item, child);
        node.removeChild(child);
      }
    } else {
      walk(doc, child, onInspect);
    }
  }
}

export function linkStepCitations(container, onInspect) {
  if (!container) return;
  const doc = container.ownerDocument || (typeof document !== 'undefined' ? document : null);
  if (!doc) return;
  walk(doc, container, onInspect);
}
