import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import ResizableFileQueue from '../../src/renderer/src/components/files/ResizableFileQueue.svelte';
import { cleanup, keyboard, render } from './helpers';
import { settingsObjectSchema } from '../../src/shared/settings-schema';
import { defaultSettings } from '../../src/shared/settings';
afterEach(async () => {
  await cleanup();
  vi.restoreAllMocks();
});
it('resizes the queue vertically through the shared handle and persists committed height', () => {
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(800);
  const model = new AppController();
  const save = vi.spyOn(model, 'updateSettings').mockImplementation((settings) => {
    model.settings = settings;
  });
  const root = render(ResizableFileQueue, { model, stacked: true });
  const divider = root.querySelector<HTMLElement>('[aria-label="Resize files to convert"]')!;
  expect(divider.getAttribute('aria-orientation')).toBe('horizontal');
  keyboard(divider, 'ArrowDown', { shiftKey: true });
  expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ fileQueueHeight: 252 }));
  expect((root.querySelector('.queue-frame') as HTMLElement).style.height).toBe('252px');
  expect(root.querySelector('.panel-heading')?.closest('.queue-scroll')).toBeNull();
  expect(root.querySelector('.queue-viewport')?.previousElementSibling).toBe(
    root.querySelector('.panel-heading')
  );
  keyboard(divider, 'Home');
  expect(divider.getAttribute('aria-valuenow')).toBe('140');
  keyboard(divider, 'End');
  expect(divider.getAttribute('aria-valuenow')).toBe('599');
});
it('resizes the wide-layout left sidebar horizontally', () => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(1600);
  const model = new AppController();
  vi.spyOn(model, 'updateSettings').mockImplementation((settings) => {
    model.settings = settings;
  });
  const root = render(ResizableFileQueue, { model });
  const divider = root.querySelector<HTMLElement>('[aria-label="Resize files to convert"]')!;
  expect(divider.getAttribute('aria-orientation')).toBe('vertical');
  keyboard(divider, 'ArrowRight', { shiftKey: true });
  expect(model.settings.fileQueueWidth).toBe(392);
  expect((root.querySelector('.queue-frame') as HTMLElement).style.width).toBe('392px');
  keyboard(divider, 'Home');
  expect(model.settings.fileQueueWidth).toBe(100);
  expect((root.querySelector('.queue-frame') as HTMLElement).style.width).toBe('100px');
});
it('accepts and preserves a 100px queue width in settings', () => {
  const settings = { ...defaultSettings(), fileQueueWidth: 100 };
  expect(settingsObjectSchema.parse(settings).fileQueueWidth).toBe(100);
  expect(settingsObjectSchema.safeParse({ ...settings, fileQueueWidth: 99 }).success).toBe(false);
});
