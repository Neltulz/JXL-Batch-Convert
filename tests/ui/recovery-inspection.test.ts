import { afterEach, expect, it, vi } from 'vitest';
import { flushSync, tick } from 'svelte';
import RecoveryEntries from '../../src/renderer/src/components/files/RecoveryEntries.svelte';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});

it('verifies only the chosen recovery record without starting or restoring a batch', async () => {
  const entry = {
    id: 'entry', path: 'C:\\fixture.png', state: 'pending' as const,
    disposition: 'identityUnverified' as const, reviewIssue: null
  };
  const inspectRecoveryEntry = vi.fn(async () => ({ ...entry, disposition: 'pendingNeedsApproval' as const }));
  const startBatch = vi.fn();
  const recoverQueue = vi.fn();
  Object.defineProperty(window, 'desktop', {
    configurable: true, value: { inspectRecoveryEntry, startBatch, recoverQueue }
  });
  const root = render(RecoveryEntries, { entries: [entry], inspectable: true });
  const disclosure = root.querySelector<HTMLElement>('[role="button"]')!;
  flushSync(() => disclosure.click());
  const verify = [...root.querySelectorAll('button')].find((button) => button.textContent?.includes('Verify source'))!;
  expect(verify).toBeDefined();
  flushSync(() => verify.click());
  await tick();
  await tick();
  expect(inspectRecoveryEntry).toHaveBeenCalledWith(entry.id);
  expect(root.textContent).toContain('Not started · review required');
  expect(startBatch).not.toHaveBeenCalled();
  expect(recoverQueue).not.toHaveBeenCalled();
});
