import { afterEach, expect, it } from 'vitest';
import { flushSync } from 'svelte';
import ReadOnlyRecovery from '../../src/renderer/src/components/files/ReadOnlyRecovery.svelte';
import type { ArchivedQueue, RecoveryEntry } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(cleanup);

it('shows archived entries and results without offering any file actions', () => {
  const entries: RecoveryEntry[] = Array.from({ length: 60 }, (_, index) => ({ id: `item-${index}`, path: `C:\\image-${index}.png`, state: 'pending', disposition: 'identityUnverified', reviewIssue: null }));
  const archive: ArchivedQueue = { path: 'C:\\data\\archived.json', files: entries.map(({path}) => ({path, state:'pending'})), recoveryEntries: entries, results: [{ name:'done.png', status:'success', outputPath:'C:\\done.jxl' }] };
  const root = render(ReadOnlyRecovery, { entries: [], originals: [], results: [], archives: [archive] });
  const open = (text: string) => {
    const trigger = [...root.querySelectorAll<HTMLElement>('[role="button"]')].find((node) => node.textContent?.includes(text));
    expect(trigger).toBeDefined();
    flushSync(() => trigger!.click());
  };
  open('Archived batch records');
  open('archived.json');
  open('Recovery details');
  expect(root.textContent).toContain('image-0.png');
  expect(root.textContent).not.toContain('image-50.png');
  expect(root.textContent).toContain('done.png');
  expect(root.textContent).toContain('done.jxl');
  expect(root.textContent).not.toContain('Recover not-started');
  expect(root.textContent).not.toContain('Delete original');
  const next = [...root.querySelectorAll('button')].find((node) => node.textContent?.trim() === 'Next');
  expect(next).toBeDefined();
  flushSync(() => next!.click());
  expect(root.textContent).toContain('image-50.png');
});
