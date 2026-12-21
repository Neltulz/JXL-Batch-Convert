import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(async () => { await cleanup(); vi.restoreAllMocks(); Reflect.deleteProperty(window, 'desktop'); });

it('deselects on queue background and padding without clearing selection on cards, controls, or drags', () => {
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getThumbnail: vi.fn().mockResolvedValue(null), getFileDetails: vi.fn().mockResolvedValue({ metadata: {} }) } });
  const model = new AppController();
  model.ready = true;
  model.files = ['a', 'b'].map((id) => ({ id, name: `${id}.png`, path: `C:\\${id}.png`, directory: 'C:\\', extension: '.png', size: 10 }));
  const root = render(FileQueue, { model });
  const press = (target: Element, button = 0, x = 20, y = 20) => target.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, button, clientX: x, clientY: y, isPrimary: true, pointerType: 'mouse' }));
  const click = (target: Element, button = 0, x = 20, y = 20) => target.dispatchEvent(new MouseEvent('click', { bubbles: true, button, clientX: x, clientY: y }));
  for (const selector of ['.queue', '.panel-heading', '.queue-viewport', '.queue-scroll', '.file-cards', '.drop-zone.compact']) {
    flushSync(() => model.selectAllFiles());
    const target = root.querySelector(selector)!;
    flushSync(() => { press(target); click(target); });
    expect(model.selectedFileIds, selector).toEqual([]);
  }
  const card = root.querySelector('.file-card')!;
  const list = root.querySelector('.file-cards')!;
  flushSync(() => model.selectAllFiles());
  flushSync(() => { press(card); click(list); });
  expect(model.selectedFileIds).toEqual(['a', 'b']);
  flushSync(() => { press(list); click(list, 0, 50, 50); });
  expect(model.selectedFileIds).toEqual(['a', 'b']);
  flushSync(() => { press(list, 2); click(list, 2); });
  expect(model.selectedFileIds).toEqual(['a', 'b']);
  const switchButton = root.querySelector<HTMLButtonElement>('[role="switch"]')!;
  flushSync(() => { press(switchButton); click(switchButton); });
  expect(model.selectedFileIds).toEqual(['a', 'b']);
});
