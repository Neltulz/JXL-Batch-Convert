import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import ConverterWorkspace from '../../src/renderer/src/components/workspace/ConverterWorkspace.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';
afterEach(async () => {
  await cleanup();
  vi.restoreAllMocks();
});
it('moves the queue above settings, then collapses both sidebars into revealable drawers', () => {
  let width = 1600;
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(() => width);
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(800);
  const model = new AppController();
  model.ready = true;
  const root = render(ConverterWorkspace, { model });
  expect(root.querySelector('[data-layout="wide"]')).not.toBeNull();
  expect(
    root.querySelector('[aria-label="Resize files to convert"]')!.getAttribute('aria-orientation')
  ).toBe('vertical');
  flushSync(() => {
    width = 1100;
    window.dispatchEvent(new Event('resize'));
  });
  expect(root.querySelector('[data-layout="stacked"]')).not.toBeNull();
  expect(
    root.querySelector('[aria-label="Resize files to convert"]')!.getAttribute('aria-orientation')
  ).toBe('horizontal');
  expect(root.querySelector('.panel-heading')!.closest('.queue-scroll')).toBeNull();
  flushSync(() => {
    width = 700;
    window.dispatchEvent(new Event('resize'));
  });
  expect(root.querySelector('[data-layout="compact"]')).not.toBeNull();
  expect(root.querySelector('[aria-label="Resize conversion log"]')).toBeNull();
  expect(root.querySelector('[aria-label="Input file queue"]')).toBeNull();
  const files = root.querySelector<HTMLButtonElement>('[aria-controls="files-drawer"]')!;
  files.focus();
  flushSync(() => files.click());
  expect(root.querySelector<HTMLDialogElement>('#files-drawer')!.open).toBe(true);
  expect(root.querySelector('[aria-label="Input file queue"]')).not.toBeNull();
  flushSync(() =>
    root.querySelector<HTMLButtonElement>('[aria-label="Close Files to convert"]')!.click()
  );
  expect(document.activeElement).toBe(files);
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-controls="log-drawer"]')!.click());
  expect(root.querySelector<HTMLDialogElement>('#log-drawer')!.open).toBe(true);
  flushSync(() => {
    width = 1500;
    window.dispatchEvent(new Event('resize'));
  });
  expect(root.querySelector('[data-layout="wide"]')).not.toBeNull();
  expect(root.querySelector('dialog')).toBeNull();
  expect(root.querySelectorAll('[aria-label="Resize files to convert"], [aria-label="Resize conversion log"]')).toHaveLength(2);
});
it('keeps settings and encoding tabs outside their scrolling content panels', () => {
  const model = new AppController();
  model.ready = true;
  const root = render(ConverterWorkspace, { model });
  const mainTabs = root.querySelector('[role="tablist"][aria-label="Settings"]')!;
  const encodingTabs = root.querySelector('[role="tablist"][aria-label="Encoding settings"]')!;
  const encodingContent = root.querySelector('#encoding-settings-quality-panel')!;
  expect(mainTabs.closest('.settings-panel-scroll')).toBeNull();
  expect(encodingTabs.closest('[role="tabpanel"][id^="encoding-settings-"]')).toBeNull();
  expect(encodingContent.contains(encodingTabs)).toBe(false);
  expect(root.querySelector('#main-settings-output-panel .settings-page-scroll')).not.toBeNull();
  expect(root.querySelector('#main-settings-recovery-panel .recovery-scroll')).not.toBeNull();
});
