// Canvas drawer resizer, LaTeX view switcher, and tab count badges (extracted from `workbench.js`).

const CANVAS_WIDTH_KEY = 're-search-canvas-width';

export function wireCanvasResizerAndViews({ setDrawerOpen } = {}) {
  const shell = document.getElementById('app-shell');
  const resizer = document.getElementById('canvas-resizer');
  const wideBtn = document.getElementById('canvas-wide-btn');
  const latexPanel = document.getElementById('panel-latex');
  const viewBtns = document.querySelectorAll('[data-latex-mode]');

  const applyWidth = (px) => {
    if (!shell || !Number.isFinite(px)) return;
    const railOpen = shell.getAttribute('data-rail-open') !== 'false';
    const railPx = railOpen ? 264 : 0;
    const maxCanvas = Math.max(460, Math.min(window.innerWidth * 0.56, window.innerWidth - railPx - 460));
    const clamped = Math.round(Math.min(Math.max(px, 380), maxCanvas));
    shell.style.setProperty('--canvas-width', `${clamped}px`);
    try { window.localStorage.setItem(CANVAS_WIDTH_KEY, String(clamped)); } catch { /* ignore */ }
  };

  try {
    const saved = Number(window.localStorage.getItem(CANVAS_WIDTH_KEY));
    if (saved >= 360) applyWidth(saved);
  } catch { /* ignore */ }

  if (resizer && shell) {
    let dragging = false;
    resizer.addEventListener('pointerdown', (ev) => {
      if (shell.getAttribute('data-canvas-open') === 'false') return;
      dragging = true;
      shell.classList.add('is-resizing');
      resizer.setPointerCapture(ev.pointerId);
    });
    resizer.addEventListener('pointermove', (ev) => {
      if (!dragging) return;
      applyWidth(window.innerWidth - ev.clientX);
    });
    const stopDrag = () => {
      if (!dragging) return;
      dragging = false;
      shell.classList.remove('is-resizing');
    };
    resizer.addEventListener('pointerup', stopDrag);
    resizer.addEventListener('pointercancel', stopDrag);
    resizer.addEventListener('dblclick', () => applyWidth(480));
  }

  if (wideBtn && shell) {
    wideBtn.addEventListener('click', () => {
      const cur = parseInt(getComputedStyle(shell).getPropertyValue('--canvas-width'), 10) || 460;
      const target = cur > 520 ? 460 : 620;
      setDrawerOpen?.('canvas', true);
      applyWidth(target);
      const actual = parseInt(getComputedStyle(shell).getPropertyValue('--canvas-width'), 10) || target;
      wideBtn.setAttribute('aria-pressed', actual > 520 ? 'true' : 'false');
    });
  }

  for (const btn of viewBtns) {
    btn.addEventListener('click', () => {
      const mode = btn.getAttribute('data-latex-mode') || 'split';
      if (latexPanel) latexPanel.setAttribute('data-latex-view', mode);
      for (const b of viewBtns) {
        const on = b === btn;
        b.classList.toggle('is-active', on);
        b.setAttribute('aria-pressed', on ? 'true' : 'false');
      }
    });
  }
}

export function updateCanvasTabCounts(counts = {}) {
  const mapping = [
    ['tab-dag-count', counts.dag],
    ['tab-sources-count', counts.sources],
    ['tab-sidetalk-count', counts.sidetalk],
  ];
  for (const [id, val] of mapping) {
    const node = document.getElementById(id);
    if (!node) continue;
    const n = Number(val) || 0;
    node.hidden = n <= 0;
    node.textContent = String(n);
  }
}
