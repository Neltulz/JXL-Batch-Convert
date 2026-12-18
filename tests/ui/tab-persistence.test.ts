import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ConverterWorkspace from '../../src/renderer/src/components/workspace/ConverterWorkspace.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { readActiveTab, saveActiveTab } from '../../src/renderer/src/lib/preferences/active-tabs';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it('restores the main tab and each sidebar independently after a remount', async () => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    }
  );
  const model = new AppController();
  model.ready = true;
  let root = render(ConverterWorkspace, { model });
  const click = (id: string) =>
    flushSync(() => root.querySelector<HTMLButtonElement>(`#${id}`)!.click());
  click('encoding-settings-advanced-tab');
  click('main-settings-output-tab');
  click('output-settings-protected-originals-tab');
  await cleanup();
  root = render(ConverterWorkspace, { model });
  expect(root.querySelector('#main-settings-output-tab')?.getAttribute('aria-selected')).toBe(
    'true'
  );
  expect(
    root.querySelector('#output-settings-protected-originals-tab')?.getAttribute('aria-selected')
  ).toBe('true');
  click('main-settings-encoding-tab');
  expect(root.querySelector('#encoding-settings-advanced-tab')?.getAttribute('aria-selected')).toBe(
    'true'
  );
});

it('ignores invalid saved tab values and handles unavailable storage', () => {
  localStorage.setItem('jxl-batch-convert.active-tab.main', 'invalid');
  expect(readActiveTab('main')).toBe('encoding');
  expect(readActiveTab('encoding')).toBe('quality');
  expect(readActiveTab('output')).toBe('output-filenames');
  vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
    throw new Error('blocked');
  });
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('blocked');
  });
  expect(readActiveTab('main')).toBe('encoding');
  expect(() => saveActiveTab('output', 'output-folder')).not.toThrow();
});

it('keeps batch history in a dedicated Recovery tab outside the input queue', () => {
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    disconnect() {}
  });
  const model = new AppController();
  model.ready = true;
  model.recoveryEntries = [{
    id: 'pending', path: 'waiting.png', state: 'pending',
    disposition: 'pendingNeedsApproval', reviewIssue: null
  }];
  model.archivedQueues = [{ path: 'archive.json', files: [] }];
  model.previousResults = [{ name: 'saved.png', status: 'error' }];
  const root = render(ConverterWorkspace, { model });
  const queue = root.querySelector('[aria-label="Input file queue"]');
  expect(queue).toBeTruthy();
  flushSync(() => root.querySelector<HTMLButtonElement>('#main-settings-recovery-tab')!.click());
  const panel = root.querySelector<HTMLElement>('#main-settings-recovery-panel')!;
  expect(panel.hidden).toBe(false);
  expect(readActiveTab('main')).toBe('recovery');
  for (const label of ['Recovery details', 'Archived batch records', 'Previous batch results']) {
    expect(panel.textContent).toContain(label);
    expect(queue!.textContent).not.toContain(label);
  }
});
