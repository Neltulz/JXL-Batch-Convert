import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import RecoveryPanel from '../../src/renderer/src/components/files/RecoveryPanel.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, keyboard, render } from './helpers';

afterEach(async () => { await cleanup(); vi.restoreAllMocks(); });

it('switches between accessible history tabs without discarding records', () => {
  const model = new AppController();
  model.recoveryEntries = [{ id: '1', path: 'pending.png', state: 'pending', disposition: 'identityUnverified', reviewIssue: null }];
  model.previousResults = [{ name: 'saved.png', status: 'error' }];
  model.archivedQueues = [{ path: 'archive.json', files: [] }];
  const root = render(RecoveryPanel, { model });
  const tabs = root.querySelector<HTMLElement>('[role="tablist"][aria-label="Recovery history"]')!;
  const details = root.querySelector<HTMLButtonElement>('#recovery-history-details-tab')!;
  const results = root.querySelector<HTMLButtonElement>('#recovery-history-results-tab')!;
  const archives = root.querySelector<HTMLButtonElement>('#recovery-history-archives-tab')!;
  expect(tabs.closest('.history-panel')).toBeNull();
  expect(root.querySelector('#recovery-history-details-panel')?.contains(tabs)).toBe(false);
  expect(tabs.textContent).toContain('Recovery details (1)');
  expect(details.getAttribute('aria-selected')).toBe('true');
  expect(root.querySelector('#recovery-history-details-panel')?.textContent).toContain('pending.png');
  keyboard(details, 'ArrowRight');
  expect(results.getAttribute('aria-selected')).toBe('true');
  expect(root.querySelector('#recovery-history-results-panel')?.textContent).toContain('saved.png');
  flushSync(() => archives.click());
  expect(archives.getAttribute('aria-selected')).toBe('true');
  expect(root.querySelector('#recovery-history-archives-panel')?.textContent).toContain('archive.json');
  expect(model.recoveryEntries).toHaveLength(1);
  expect(model.previousResults).toHaveLength(1);
  expect(model.archivedQueues).toHaveLength(1);
});
