import assert from 'node:assert/strict';
import test from 'node:test';

import {
  formatSessionUsageLine,
  formatTokenSummary,
  formatTokenText,
} from '../assets/usage_tracker.js';

// F6 (v0.3.1 audit): a Claude Code run with ~154k cached prompt tokens rendered "24 in / 2.7k out".
const CLAUDE_RUN = {
  calls: 13,
  input_tokens: 24,
  output_tokens: 2708,
  cached_tokens: 153757,
  tokens_reported: true,
  unreported_calls: 0,
};

test('top bar shows cached tokens beside input', () => {
  assert.equal(formatSessionUsageLine(CLAUDE_RUN), '13 calls · 24 in · 153.8k cache / 2.7k out');
});

test('Settings > Usage rows show cached tokens', () => {
  assert.equal(formatTokenSummary(CLAUDE_RUN), '24 in · 153.8k cache / 2.7k out');
  assert.equal(
    formatTokenSummary({ ...CLAUDE_RUN, unreported_calls: 2 }),
    '24 in · 153.8k cache / 2.7k out (+2 unreported)',
  );
});

test('buckets without cached tokens keep the plain in / out text', () => {
  assert.equal(formatTokenText({ input_tokens: 36000, output_tokens: 2400 }), '36.0k in / 2.4k out');
  assert.equal(formatTokenText({ input_tokens: 36000, output_tokens: 2400, cached_tokens: 0 }), '36.0k in / 2.4k out');
});

test('a bucket with only cached tokens is not labelled unreported', () => {
  const bucket = { calls: 1, input_tokens: 0, output_tokens: 0, cached_tokens: 500, unreported_calls: 1 };
  assert.equal(formatTokenSummary(bucket), '0 in · 500 cache / 0 out (+1 unreported)');
});
