// WP6-Core tests for unified Markdown + LaTeX renderer (rich_render.js),
// stream.js/stream_turns.js & canvas_latex.js/canvas_latex_draft.js wiring,
// currency/escaped-dollar protection, nested delimiters, streaming fallback, and XSS safety.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const crateRoot = path.resolve(__dirname, '..');
const assetsDir = path.join(crateRoot, 'assets');
const katex = createRequire(import.meta.url)(path.join(crateRoot, 'vendor', 'katex', 'katex.min.js'));

const richMod = await import(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
const {
  renderLatexPreview, renderRichBlock, renderRichInline, renderRichStream,
  resetMathMacros, richBlockToHtml, richInlineToHtml, richStreamToHtml, splitStreamingTail,
} = richMod;

function makeHost() {
  return {
    innerHTML: '',
    textContent: '',
    style: {},
    listeners: [],
    addEventListener(type, fn) { this.listeners.push({ type, fn }); },
    querySelector() { return null; },
  };
}

const countInline = (h) => (h.match(/class="katex"/g) || []).length - (h.match(/class="katex-display"/g) || []).length;
const countDisplay = (h) => (h.match(/class="math-display(?:\s|")/g) || []).length;
const visibleText = (h) => h
  .replace(/<pre\b[^>]*>[\s\S]*?<\/pre>/gi, '')
  .replace(/<code\b[^>]*>[\s\S]*?<\/code>/gi, '')
  .replace(/<[^>]+>/g, '')
  .replaceAll('&lt;', '<').replaceAll('&gt;', '>').replaceAll('&quot;', '"')
  .replaceAll('&#39;', "'").replaceAll('&amp;', '&');

function assertNoXss(html) {
  assert.doesNotMatch(html, /<script\b/i, `Unescaped <script> found in:\n${html}`);
  assert.doesNotMatch(html, /<img\b/i, `Unescaped <img> found in:\n${html}`);
  for (const tag of html.match(/<[^>]+>/g) || []) {
    const withoutAttrs = tag.replace(/="[^"]*"/g, '').replace(/='[^']*'/g, '');
    assert.doesNotMatch(withoutAttrs, /\bon[a-z]+\s*=/i, `Event handler attribute found in tag ${tag}`);
    assert.doesNotMatch(tag, /href\s*=\s*["']\s*javascript:/i, `javascript: href found in tag ${tag}`);
  }
}

test('renderRichBlock renders all math delimiters and required environments cleanly via real KaTeX', () => {
  resetMathMacros();
  const samples = [
    ['inline $', 'Energy is $E = mc^2$ here.', 'inline'],
    ['inline \\(\\)', 'Momentum is \\(p = \\hbar k\\) here.', 'inline'],
    ['display $$', '$$\n\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}\n$$', 'display'],
    ['display \\[\\]', '\\[\n\\sum_{n=1}^{\\infty} \\frac{1}{n^2} = \\frac{\\pi^2}{6}\n\\]', 'display'],
    ['equation', '\\begin{equation}\nE = mc^2\n\\end{equation}', 'display'],
    ['equation*', '\\begin{equation*}\nF = ma\n\\end{equation*}', 'display'],
    ['align', '\\begin{align}\na &= b + c \\\\\nd &= e + f\n\\end{align}', 'display'],
    ['align*', '\\begin{align*}\nx_1 &= 1 \\\\\nx_2 &= 2\n\\end{align*}', 'display'],
    ['gather', '\\begin{gather}\na = b \\\\\nc = d\n\\end{gather}', 'display'],
    ['gather*', '\\begin{gather*}\n\\alpha = 0 \\\\\n\\beta = 1\n\\end{gather*}', 'display'],
    ['multline', '\\begin{multline}\na + b + c \\\\\n+ d + e\n\\end{multline}', 'display'],
    ['multline*', '\\begin{multline*}\na + b \\\\\n+ c + d\n\\end{multline*}', 'display'],
    ['aligned', '\\begin{aligned}\na &= b \\\\\nc &= d\n\\end{aligned}', 'display'],
    ['cases', '\\begin{cases}\nx & x > 0 \\\\\n-x & x \\le 0\n\\end{cases}', 'display'],
    ['pmatrix', '\\begin{pmatrix}\n1 & 0 \\\\\n0 & -1\n\\end{pmatrix}', 'display'],
    ['bmatrix', '\\begin{bmatrix}\na & b \\\\\nc & d\n\\end{bmatrix}', 'display'],
    ['vmatrix', '\\begin{vmatrix}\na & b \\\\\nc & d\n\\end{vmatrix}', 'display'],
    ['subequations', '\\begin{subequations}\n\\begin{align}\na &= b \\\\\nc &= d\n\\end{align}\n\\end{subequations}', 'display'],
  ];

  for (const [label, src, kind] of samples) {
    const el = makeHost();
    const html = renderRichBlock(el, src, { katex });
    assert.equal(el.innerHTML, html);
    assert.ok(!html.includes('katex-error'), `${label} produced katex-error:\n${html}`);
    assert.ok(!html.includes('math-source-fallback'), `${label} unexpectedly fell back:\n${html}`);
    assert.ok(html.includes('katex-base'), `${label} missing KaTeX output:\n${html}`);
    if (kind === 'inline') {
      assert.equal(countInline(html), 1, `${label} expected 1 inline formula`);
      assert.equal(countDisplay(html), 0, `${label} expected 0 display formulas`);
    } else {
      assert.equal(countDisplay(html), 1, `${label} expected 1 display formula`);
    }
  }
});

test('renderRichBlock handles nested delimiters inside \\text{...} cleanly', () => {
  resetMathMacros();
  const displayNested = '$$\\sum_{i=1}^n x_i \\text{ for $x_i > 0$}$$';
  const el = makeHost();
  const html = renderRichBlock(el, displayNested, { katex });
  assert.equal(countDisplay(html), 1);
  assert.ok(!html.includes('katex-error'), `Nested display failed: ${html}`);
  assert.ok(!html.includes('math-source-fallback'), `Nested display fell back: ${html}`);
  assert.ok(!visibleText(html).includes('$'), `Stray $ leaked in visible text: ${visibleText(html)}`);

  const inlineNested = 'Sum $\\sum_{i=1}^n x_i \\text{ for $x_i > 0$}$ converges.';
  const inlineHtml = richBlockToHtml(inlineNested, { katex });
  assert.equal(countInline(inlineHtml), 1);
  assert.ok(!inlineHtml.includes('katex-error') && !inlineHtml.includes('math-source-fallback'));
  assert.ok(!visibleText(inlineHtml).includes('$'));
});

test('currency and escaped dollars never swallow prose in block or inline renderers', () => {
  resetMathMacros();
  const sentence = 'The sensor costs $5 while $E = mc^2$ holds for \\$100 setups.';

  const blockEl = makeHost();
  const blockHtml = renderRichBlock(blockEl, sentence, { katex });
  assert.equal(countInline(blockHtml), 1, `Expected exactly 1 inline formula in block:\n${blockHtml}`);
  assert.ok(!blockHtml.includes('katex-error'));
  const blockText = visibleText(blockHtml);
  assert.ok(blockText.includes('The sensor costs $5 while '), `Currency $5 mangled: ${blockText}`);
  assert.ok(blockText.includes(' holds for $100 setups.'), `Escaped \\$100 mangled: ${blockText}`);

  const inlineEl = makeHost();
  const inlineHtml = renderRichInline(inlineEl, sentence, { katex });
  assert.equal(countInline(inlineHtml), 1, `Expected exactly 1 inline formula in inline:\n${inlineHtml}`);
  assert.ok(!inlineHtml.includes('<p>'), `renderRichInline must not wrap in <p>: ${inlineHtml}`);
  assert.ok(!inlineHtml.includes('katex-error'));
  const inlineText = visibleText(inlineHtml);
  assert.ok(inlineText.includes('The sensor costs $5 while '), `Inline currency $5 mangled: ${inlineText}`);
  assert.ok(inlineText.includes(' holds for $100 setups.'), `Inline escaped \\$100 mangled: ${inlineText}`);

  for (const plain of ['costs $5 and $10', 'price is \\$100']) {
    const h = richInlineToHtml(plain, { katex });
    assert.equal(countInline(h), 0, `Unexpected math in "${plain}": ${h}`);
    assert.ok(!h.includes('katex-error'));
  }
  assert.equal(richInlineToHtml('costs $5 and $10', { katex }), 'costs $5 and $10');
  assert.equal(richInlineToHtml('price is \\$100', { katex }), 'price is $100');
});

test('renderRichInline formats inline Markdown + math safely without block blowup', () => {
  resetMathMacros();
  const el = makeHost();
  const src = 'Step **1**: check *norm* of `code $not_math$` with $\\alpha + \\beta$ and [ref](https://example.com/p)';
  const html = renderRichInline(el, src, { katex });
  assert.ok(!html.includes('<p>'), 'Inline renderer must not emit <p>');
  assert.match(html, /<strong>1<\/strong>/);
  assert.match(html, /<em>norm<\/em>/);
  assert.match(html, /<code>code \$not_math\$<\/code>/);
  assert.match(html, /<a href="https:\/\/example\.com\/p" target="_blank" rel="noopener noreferrer">ref<\/a>/);
  assert.equal(countInline(html), 1);
  assert.equal(countDisplay(html), 0);

  // Display delimiters passed to compact inline renderer collapse cleanly to inline KaTeX.
  const compact = richInlineToHtml('Energy $$E = mc^2$$ summary', { katex });
  assert.equal(countInline(compact), 1);
  assert.equal(countDisplay(compact), 0);
});

test('Markdown table, fenced code block ($not_math$), headings, lists, and blockquotes adjacent to display math', () => {
  resetMathMacros();
  const md = [
    '## Summary',
    '',
    '| Quantity | Formula | Note |',
    '| :--- | :---: | ---: |',
    '| Energy | $E = mc^2$ | **exact** |',
    '| Code | `$not_math$` | literal |',
    '',
    '```python',
    'label = "$not_math$"',
    'block = "$$also_not_math$$"',
    '```',
    '',
    '$$',
    '\\nabla \\cdot \\mathbf{E} = \\frac{\\rho}{\\varepsilon_0}',
    '$$',
    '',
    '> Quote with $\\hbar$ and [docs](http://example.org/spec)',
    '',
    '- Item with `inline $x$`',
    '- Item with *emphasis* and $y^2$',
  ].join('\n');

  const el = makeHost();
  const html = renderRichBlock(el, md, { katex });
  assert.match(html, /<h2>Summary<\/h2>/);
  assert.match(html, /<div class="table-wrap"><table>/);
  assert.match(html, /<pre><code class="lang-python">label = &quot;\$not_math\$&quot;\nblock = &quot;\$\$also_not_math\$\$&quot;<\/code><\/pre>/);
  assert.match(html, /<code>\$not_math\$<\/code>/);
  assert.match(html, /<code>inline \$x\$<\/code>/);
  assert.match(html, /<blockquote>/);
  assert.match(html, /<ul>/);
  assert.match(html, /href="http:\/\/example\.org\/spec"/);
  assert.equal(countDisplay(html), 1);
  assert.equal(countInline(html), 3); // $E = mc^2$, $\hbar$, $y^2$
  assert.ok(!html.includes('katex-error'));
  assertNoXss(html);
});

test('malformed formula falls back cleanly to .math-source-fallback with zero .katex-error', () => {
  resetMathMacros();
  for (const [name, fn] of [
    ['block', (s) => richBlockToHtml(s, { katex })],
    ['inline', (s) => richInlineToHtml(s, { katex })],
    ['stream', (s) => richStreamToHtml(s, { katex })],
  ]) {
    const html = fn('Broken formula $\\frac{1}{$ end.');
    assert.ok(html.length > 0, `${name} returned empty output`);
    assert.ok(!html.includes('katex-error'), `${name} emitted .katex-error:\n${html}`);
    assert.match(html, /<code class="math-source-fallback">\\frac\{1\}\{<\/code>/, `${name} missing .math-source-fallback:\n${html}`);
    assertNoXss(html);
  }

  // Malformed display formula also uses .math-source-fallback with no .katex-error.
  const dispBroken = richBlockToHtml('$$\n\\frac{1}{\n$$', { katex });
  assert.ok(!dispBroken.includes('katex-error'));
  assert.match(dispBroken, /class="math-source-fallback"/);
  assert.ok(dispBroken.includes('\\frac{1}{'));
});

test('renderRichStream handles mid-stream split formulas cleanly and upgrades upon completion', () => {
  resetMathMacros();
  const el = makeHost();

  // Chunk 1: unclosed inline formula mid-stream
  const chunk1 = renderRichStream(el, 'Energy $E = m', { katex });
  assert.ok(chunk1.length > 0);
  assert.ok(!chunk1.includes('katex-error'), `Chunk 1 emitted katex-error: ${chunk1}`);
  assert.match(chunk1, /class="math-source-fallback math-streaming"/);
  assert.ok(chunk1.includes('Energy '), 'Prose prefix dropped in chunk 1');
  assert.ok(chunk1.includes('$E = m'), 'Unclosed formula source dropped in chunk 1');

  // Chunk 2: closing delimiter arrives -> smoothly upgrades to KaTeX
  const chunk2 = renderRichStream(el, 'Energy $E = mc^2$ done', { katex });
  assert.ok(!chunk2.includes('katex-error'), `Chunk 2 emitted katex-error: ${chunk2}`);
  assert.ok(!chunk2.includes('math-source-fallback'), `Chunk 2 still in fallback: ${chunk2}`);
  assert.equal(countInline(chunk2), 1);
  assert.ok(visibleText(chunk2).includes('Energy ') && visibleText(chunk2).includes(' done'));

  // Earlier closed formula stays rendered while trailing unclosed formula uses fallback
  const mixed = renderRichStream(el, 'First $a^2$, then $E = m', { katex });
  assert.equal(countInline(mixed), 1);
  assert.match(mixed, /class="math-source-fallback math-streaming">\$E = m<\/code>/);
  assert.ok(!mixed.includes('katex-error'));

  // Mid-stream unclosed display $$, \[, \begin{align}, and \(
  for (const partial of [
    'We derive:\n$$\n\\frac{1}{2',
    'We derive:\n\\[\n\\sum_{n=1}',
    'We derive:\n\\begin{align}\na &= b',
    'Inline \\(\\alpha +',
  ]) {
    const h = richStreamToHtml(partial, { katex });
    assert.ok(!h.includes('katex-error'), `Partial stream emitted katex-error: ${h}`);
    assert.match(h, /class="math-source-fallback math-streaming"/, `Partial stream missing fallback: ${h}`);
  }

  // Trailing currency is NOT treated as an unclosed formula, nor is an unclosed code fence.
  assert.equal(splitStreamingTail('The sensor costs $5'), null);
  assert.equal(splitStreamingTail('```python\nx = "$not_math"'), null);
  const currencyStream = richStreamToHtml('The sensor costs $5', { katex });
  assert.ok(!currencyStream.includes('math-source-fallback'));
  assert.match(currencyStream, /The sensor costs \$5/);
});

test('hostile XSS payloads remain strictly inert across block, inline, stream, and latex preview', () => {
  resetMathMacros();
  const payloads = [
    '<img src=x onerror=alert(1)>',
    '<script>alert(1)</script>',
    '[x](javascript:alert(1))',
    'Math broken $<img src=x onerror=alert(1)>\\frac{1}{$',
    'Unclosed stream $<script>alert(1)</script>',
  ];

  for (const payload of payloads) {
    const blockHtml = richBlockToHtml(payload, { katex });
    const inlineHtml = richInlineToHtml(payload, { katex });
    const streamHtml = richStreamToHtml(payload, { katex });
    for (const [mode, html] of [['block', blockHtml], ['inline', inlineHtml], ['stream', streamHtml]]) {
      assertNoXss(html);
      assert.ok(html.length > 0, `${mode} dropped content for payload: ${payload}`);
    }
    assert.ok(!blockHtml.includes('katex-error'));
    assert.ok(!inlineHtml.includes('katex-error'));
    assert.ok(!streamHtml.includes('katex-error'));
  }

  const previewEl = makeHost();
  const previewHtml = renderLatexPreview(
    previewEl,
    '\\begin{document}\n\\section{<script>alert(1)</script>}\nBroken $\\frac{1}{$\n\\end{document}',
    { katex, path: 'paper.tex' },
  );
  assertNoXss(previewHtml);
  assert.ok(!previewHtml.includes('katex-error'));
  assert.match(previewHtml, /class="math-source-fallback"/);

  // Markdown preview mode in canvas routes through renderRichBlock
  const mdPreview = renderLatexPreview(previewEl, '## Title\n\n$E = mc^2$', { katex, path: 'notes.md' });
  assert.match(mdPreview, /<h2>Title<\/h2>/);
  assert.equal(countInline(mdPreview), 1);
});

test('WP6-Core module wiring, static asset registration, CSS fallback, and 600-line ceiling', () => {
  const assetsRs = fs.readFileSync(path.join(crateRoot, 'src', 'assets.rs'), 'utf8');
  const componentsCss = fs.readFileSync(path.join(assetsDir, 'components.css'), 'utf8');
  const streamJs = fs.readFileSync(path.join(assetsDir, 'stream.js'), 'utf8');
  const streamTurnsJs = fs.readFileSync(path.join(assetsDir, 'stream_turns.js'), 'utf8');
  const canvasLatexJs = fs.readFileSync(path.join(assetsDir, 'canvas_latex.js'), 'utf8');
  const canvasDraftJs = fs.readFileSync(path.join(assetsDir, 'canvas_latex_draft.js'), 'utf8');

  for (const route of ['/assets/rich_render.js', '/assets/stream_turns.js', '/assets/canvas_latex_draft.js']) {
    assert.ok(assetsRs.includes(`"${route}"`), `Missing static asset route ${route} in assets.rs`);
  }
  assert.match(componentsCss, /\.math-source-fallback\s*\{/, 'components.css must style .math-source-fallback');
  assert.match(streamJs, /renderRichStream/, 'stream.js must use renderRichStream for live deltas');
  assert.match(streamJs, /renderRichBlock/, 'stream.js must use renderRichBlock for finalized messages');
  assert.match(streamTurnsJs, /renderRichBlock/, 'stream_turns.js must use renderRichBlock');
  assert.doesNotMatch(streamTurnsJs, /\.innerHTML\s*=/, 'stream_turns.js must not assign innerHTML');
  assert.match(canvasLatexJs, /renderLatexPreview/, 'canvas_latex.js must use renderLatexPreview');
  assert.doesNotMatch(canvasLatexJs, /\.innerHTML\s*=/, 'canvas_latex.js must not assign innerHTML');
  assert.doesNotMatch(canvasDraftJs, /\.innerHTML\s*=/, 'canvas_latex_draft.js must not assign innerHTML');

  const lineChecks = [
    ['assets/rich_render.js', 500],
    ['assets/stream.js', 530],
    ['assets/stream_turns.js', 530],
    ['assets/canvas_latex.js', 530],
    ['assets/canvas_latex_draft.js', 530],
    ['assets/components.css', 600],
    ['assets/markdown.js', 600],
    ['assets/math_katex.js', 600],
    ['assets/math_scan.js', 600],
    ['assets/tex_preview.js', 600],
    ['src/assets.rs', 600],
  ];
  for (const [rel, limit] of lineChecks) {
    const content = fs.readFileSync(path.join(crateRoot, rel), 'utf8');
    const lines = content.split(/\r?\n/).length - (content.endsWith('\n') ? 1 : 0);
    assert.ok(lines <= limit, `${rel} is ${lines} lines (limit ${limit})`);
  }
});

test('stream.js live handleTextDelta upgrades mid-stream split formula via renderRichStream -> renderRichBlock', async () => {
  const prevDoc = globalThis.document;
  const prevWin = globalThis.window;
  const makeNode = (tag = 'div') => {
    const node = {
      tagName: String(tag).toUpperCase(),
      className: '',
      dataset: {},
      style: {},
      children: [],
      attributes: {},
      textContent: '',
      innerHTML: '',
      scrollHeight: 0,
      clientHeight: 0,
      scrollTop: 0,
      setAttribute(k, v) { this.attributes[k] = String(v); },
      addEventListener() {},
      appendChild(c) { this.children.push(c); return c; },
      replaceChildren(...cs) { this.children = cs; },
      remove() { this.removed = true; },
      querySelector(sel) {
        const match = (el) => {
          if (!el || typeof el !== 'object') return false;
          if (sel === '.stream-inner') return el.className === 'stream-inner';
          if (sel === '.empty-hero') return el.className === 'empty-hero';
          if (sel === '.msg-row.assistant[data-live="true"]') return el.className === 'msg-row assistant' && el.dataset?.live === 'true';
          if (sel === '.msg-assistant-body') return el.className.includes('msg-assistant-body');
          return false;
        };
        for (const c of this.children) {
          if (match(c)) return c;
          const nested = c.querySelector?.(sel);
          if (nested) return nested;
        }
        return null;
      },
      querySelectorAll() { return []; },
    };
    return node;
  };

  try {
    const streamRoot = makeNode('div');
    globalThis.window = { katex };
    globalThis.document = {
      getElementById: (id) => (id === 'message-stream' ? streamRoot : null),
      createElement: makeNode,
      createTextNode: (s) => ({ textContent: String(s), appendData(d) { this.textContent += d; } }),
    };

    const mathUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'math.js')).href);
    const richUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'rich_render.js')).href);
    const stepCitesUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'step_cites.js')).href);
    const paperCitesUrl = JSON.stringify(pathToFileURL(path.join(assetsDir, 'paper_cites.js')).href);
    const traceStub = JSON.stringify(`data:text/javascript;base64,${Buffer.from('export const buildHonestyNoticeCard = () => null; export const buildStructuredTraceCard = () => document.createElement("div"); export const buildVerificationVerdictCard = () => null;').toString('base64')}`);
    const apiStub = JSON.stringify(`data:text/javascript;base64,${Buffer.from('export const respondApproval = async () => ({});').toString('base64')}`);
    const turnsSrc = fs.readFileSync(path.join(assetsDir, 'stream_turns.js'), 'utf8')
      .replaceAll("'/assets/math.js'", mathUrl)
      .replaceAll("'/assets/rich_render.js'", richUrl)
      .replaceAll("'/assets/step_cites.js'", stepCitesUrl)
      .replaceAll("'/assets/paper_cites.js'", paperCitesUrl)
      .replaceAll("'/assets/trace_cards.js'", traceStub);
    const turnsUrl = JSON.stringify(`data:text/javascript;base64,${Buffer.from(turnsSrc).toString('base64')}`);
    const streamSrc = fs.readFileSync(path.join(assetsDir, 'stream.js'), 'utf8')
      .replaceAll("'/assets/api.js'", apiStub)
      .replaceAll("'/assets/math.js'", mathUrl)
      .replaceAll("'/assets/rich_render.js'", richUrl)
      .replaceAll("'/assets/step_cites.js'", stepCitesUrl)
      .replaceAll("'/assets/paper_cites.js'", paperCitesUrl)
      .replaceAll("'/assets/trace_cards.js'", traceStub)
      .replaceAll("'/assets/stream_turns.js'", turnsUrl);
    const streamMod = await import(`data:text/javascript;base64,${Buffer.from(streamSrc).toString('base64')}`);

    streamMod.initStream();
    streamMod.handleTextDelta({ delta: 'Energy $E = m' });
    const body = streamRoot.querySelector('.msg-assistant-body');
    assert.ok(body, 'Live assistant body not created');
    assert.ok(!body.innerHTML.includes('katex-error'));
    assert.match(body.innerHTML, /math-source-fallback/);
    assert.ok(body.innerHTML.includes('$E = m'));

    streamMod.handleTextDelta({ delta: 'c^2$ done' });
    assert.ok(!body.innerHTML.includes('katex-error'));
    assert.ok(!body.innerHTML.includes('math-source-fallback'));
    assert.equal(countInline(body.innerHTML), 1);

    streamMod.finalizeLiveAssistant('Energy $E = mc^2$ done <script>alert(1)</script>');
    assert.equal(countInline(body.innerHTML), 1);
    assertNoXss(body.innerHTML);
  } finally {
    globalThis.document = prevDoc;
    globalThis.window = prevWin;
  }
});
