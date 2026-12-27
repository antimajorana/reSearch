// Link checked [Lstart–end] paper citations inside Answer card prose.

const CITE_GROUP_RE = /\[L(\d+)(?:[–-]L?(\d+))?(?:,\s*L(\d+)(?:[–-]L?(\d+))?)*\]/g;
const CITE_PART_RE = /L(\d+)(?:[–-]L?(\d+))?/g;
const SKIP_TAGS = new Set(['CODE', 'PRE', 'BUTTON', 'A', 'SCRIPT', 'STYLE']);
const SKIP_CLASSES = new Set(['katex', 'katex-display', 'math-source-fallback', 'math-pending']);
const CITE_TITLE = 'Opens these lines with context. The model chose this citation; the app has not checked that it supports the sentence.';
const UNCONFIRMED_CITE_TITLE = 'Opens these lines. The app could not confirm the model read them in this turn.';

function shouldSkip(node) {
  if (!node || node.nodeType === 3) return false;
  if (SKIP_TAGS.has(String(node.tagName || '').toUpperCase())) return true;
  for (const cls of SKIP_CLASSES) {
    if (node.classList?.contains?.(cls)) return true;
  }
  return String(node.className || '').split(/\s+/).some((cls) => SKIP_CLASSES.has(cls));
}

function buildCiteMap(cites) {
  const citeMap = new Map();
  for (const item of Array.isArray(cites) ? cites : []) {
    if (!item) continue;
    const start = Number(item.start);
    const end = Number(item.end);
    if (Number.isInteger(start) && Number.isInteger(end) && start >= 1 && start <= end) {
      const key = `${start}:${end}`;
      const isRead = item.read === true;
      citeMap.set(key, citeMap.get(key) === true || isRead);
    }
  }
  return citeMap;
}

export function extractTextLineCites(text) {
  const cites = [];
  const seen = new Set();
  const raw = String(text ?? '');
  CITE_GROUP_RE.lastIndex = 0;
  for (const match of raw.matchAll(CITE_GROUP_RE)) {
    const inner = match[0].slice(1, -1);
    CITE_PART_RE.lastIndex = 0;
    for (const part of inner.matchAll(CITE_PART_RE)) {
      const start = Number(part[1]);
      const end = part[2] !== undefined ? Number(part[2]) : start;
      const key = `${start}:${end}`;
      if (Number.isInteger(start) && Number.isInteger(end) && start >= 1 && start <= end && !seen.has(key)) {
        seen.add(key);
        cites.push({ start, end, read: false });
      }
    }
  }
  return cites;
}

function replaceTextWithCites(text, citeMap, open) {
  CITE_GROUP_RE.lastIndex = 0;
  const nodes = [];
  let last = 0;
  let changed = false;

  for (const match of text.matchAll(CITE_GROUP_RE)) {
    const group = match[0];
    const inner = group.slice(1, -1);
    const pieces = [];
    let partLast = 0;
    let groupChanged = false;

    CITE_PART_RE.lastIndex = 0;
    for (const part of inner.matchAll(CITE_PART_RE)) {
      if (part.index > partLast) pieces.push(document.createTextNode(inner.slice(partLast, part.index)));
      const start = Number(part[1]);
      const end = part[2] !== undefined ? Number(part[2]) : start;
      const key = `${start}:${end}`;
      if (Number.isInteger(start) && Number.isInteger(end) && start >= 1 && start <= end && citeMap.has(key)) {
        const isRead = citeMap.get(key) === true;
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = isRead ? 'line-cite' : 'line-cite line-cite--unconfirmed';
        btn.textContent = part[0];
        btn.title = isRead ? CITE_TITLE : UNCONFIRMED_CITE_TITLE;
        if (btn.dataset) {
          btn.dataset.start = String(start);
          btn.dataset.end = String(end);
          btn.dataset.read = String(isRead);
        }
        btn.addEventListener('click', () => open?.(start, end));
        pieces.push(btn);
        groupChanged = true;
      } else {
        pieces.push(document.createTextNode(part[0]));
      }
      partLast = part.index + part[0].length;
    }
    if (partLast < inner.length) pieces.push(document.createTextNode(inner.slice(partLast)));

    if (!groupChanged) continue;
    if (match.index > last) nodes.push(document.createTextNode(text.slice(last, match.index)));
    nodes.push(document.createTextNode('['), ...pieces, document.createTextNode(']'));
    last = match.index + group.length;
    changed = true;
  }

  if (!changed) return null;
  if (last < text.length) nodes.push(document.createTextNode(text.slice(last)));
  return nodes;
}

function walk(node, citeMap, open) {
  if (!node || shouldSkip(node)) return;
  const list = [...(node.childNodes || node.children || [])];
  for (const child of list) {
    if (child.nodeType === 3) {
      const value = child.nodeValue ?? child.textContent ?? '';
      if (!value.includes('[L')) continue;
      const replacement = replaceTextWithCites(value, citeMap, open);
      if (!replacement) continue;
      if (typeof child.replaceWith === 'function') {
        child.replaceWith(...replacement);
      } else if (typeof node.insertBefore === 'function' && typeof node.removeChild === 'function') {
        for (const item of replacement) node.insertBefore(item, child);
        node.removeChild(child);
      }
    } else {
      walk(child, citeMap, open);
    }
  }
}

export function linkLineCitations(container, cites, open) {
  if (!container) return;
  const citeMap = buildCiteMap(cites);
  if (!citeMap.size) return;
  walk(container, citeMap, open);
}

export function openPaperLineCite(sid, sourceRef, start, end, openSource, notify) {
  if (!sid || !sourceRef?.source_id || !sourceRef?.path) return;
  const clampedEnd = Math.min(end, start + 512);
  openSource(sid, sourceRef.source_id, sourceRef.path, {
    source_id: sourceRef.source_id, path: sourceRef.path, start_line: start, end_line: clampedEnd,
  });
  if (clampedEnd < end) notify?.(`Showing lines ${start}–${clampedEnd} of ${start}–${end} (513-line viewer limit).`);
}
