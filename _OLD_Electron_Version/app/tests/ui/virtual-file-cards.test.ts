import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import {
  virtualOffsets,
  virtualRange
} from '../../src/renderer/src/components/files/virtual-range';
import { cleanup, render, installPopoverStub } from './helpers';
import { hideTooltip } from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});
const files = (length: number) =>
  Array.from({ length }, (_, index) => ({
    id: `id-${index}`,
    name: `image-${index}.png`,
    path: `E:\\image-${index}.png`,
    directory: 'E:\\',
    extension: '.png',
    size: 100
  }));
it('calculates ranges using measured heights and bounds', () => {
  const offsets = virtualOffsets(['a', 'b', 'c'], new Map([['b', 130]]), 80, 8);
  expect(offsets).toEqual([0, 88, 226, 314]);
  expect(virtualRange(offsets, 90, 100, 0)).toEqual({ start: 1, end: 2 });
  expect(virtualRange(offsets, 9999, 100, 1)).toEqual({ start: 1, end: 3 });
  expect(virtualRange([0], 0, 500, 4)).toEqual({ start: 0, end: 0 });
});
it('renders only the visible window and preserves positions and selection while scrolling', async () => {
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getThumbnail: vi.fn().mockResolvedValue(null),
      getFileDetails: vi.fn().mockResolvedValue({ metadata: {} })
    }
  });
  const model = new AppController();
  model.ready = true;
  model.files = files(2487);
  const root = render(FileQueue, { model });
  const scroll = root.querySelector<HTMLDivElement>('.queue-scroll')!;
  const list = root.querySelector<HTMLUListElement>('.file-cards')!;
  Object.defineProperty(scroll, 'clientHeight', { configurable: true, value: 240 });
  scroll.getBoundingClientRect = () => ({ top: 0 }) as DOMRect;
  list.getBoundingClientRect = () => ({ top: -scroll.scrollTop }) as DOMRect;
  flushSync(() => scroll.dispatchEvent(new Event('scroll')));
  expect(list.querySelectorAll('.file-card').length).toBeLessThan(15);
  expect(list.querySelector('.file-card')?.getAttribute('aria-setsize')).toBe('2487');
  flushSync(() => {
    scroll.scrollTop = 960 * 100;
    scroll.dispatchEvent(new Event('scroll'));
  });
  const cards = [...list.querySelectorAll<HTMLElement>('.file-card')];
  expect(cards.length).toBeLessThan(15);
  expect(Number(cards[0].getAttribute('aria-posinset'))).toBeGreaterThan(900);
  const chosen = cards[0].querySelector<HTMLButtonElement>('.file-select')!;
  flushSync(() => chosen.click());
  expect(model.selectedId).toBe(`id-${Number(cards[0].getAttribute('aria-posinset')) - 1}`);
});
it('continues keyboard tabbing into the next virtual window', async () => {
  const restorePopover = installPopoverStub();
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getThumbnail: vi.fn().mockResolvedValue(null),
      getFileDetails: vi.fn().mockResolvedValue({ metadata: {} })
    }
  });
  const model = new AppController();
  model.ready = true;
  model.files = files(100);
  const root = render(FileQueue, { model });
  const scroll = root.querySelector<HTMLDivElement>('.queue-scroll')!;
  const list = root.querySelector<HTMLUListElement>('.file-cards')!;
  Object.defineProperty(scroll, 'clientHeight', { configurable: true, value: 180 });
  scroll.getBoundingClientRect = () => ({ top: 0 }) as DOMRect;
  list.getBoundingClientRect = () => ({ top: -scroll.scrollTop }) as DOMRect;
  flushSync(() => scroll.dispatchEvent(new Event('scroll')));
  const cards = [...list.querySelectorAll<HTMLElement>('.file-card')];
  const last = cards.at(-1)!;
  const expected = Number(last.getAttribute('aria-posinset')) + 1;
  const button = [...last.querySelectorAll<HTMLButtonElement>('button:not([disabled])')].at(-1)!;
  button.focus();
  flushSync(() =>
    button.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })
    )
  );
  await vi.waitFor(() =>
    expect(document.activeElement?.closest('.file-card')?.getAttribute('aria-posinset')).toBe(
      String(expected)
    )
  );
  hideTooltip(undefined, true);
  restorePopover();
});

it('preserves a focused card while scrolling far away without mounting the intervening cards', async () => {
  const restorePopover = installPopoverStub();
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getThumbnail: vi.fn().mockResolvedValue(null),
      getFileDetails: vi.fn().mockResolvedValue({ metadata: {} })
    }
  });
  const model = new AppController();
  model.ready = true;
  model.files = files(2487);
  const root = render(FileQueue, { model });
  const scroll = root.querySelector<HTMLDivElement>('.queue-scroll')!;
  const list = root.querySelector<HTMLUListElement>('.file-cards')!;
  Object.defineProperty(scroll, 'clientHeight', { configurable: true, value: 240 });
  scroll.getBoundingClientRect = () => ({ top: 0 }) as DOMRect;
  list.getBoundingClientRect = () => ({ top: -scroll.scrollTop }) as DOMRect;
  flushSync(() => scroll.dispatchEvent(new Event('scroll')));
  const first = list.querySelector<HTMLElement>('.file-card[aria-posinset="1"] .file-select')!;
  flushSync(() => first.focus());
  flushSync(() => {
    scroll.scrollTop = 96000;
    scroll.dispatchEvent(new Event('scroll'));
  });
  expect(document.activeElement).toBe(first);
  expect(list.querySelector('.file-card[aria-posinset="1"] .file-select')).toBe(first);
  expect(list.querySelectorAll('.file-card').length).toBeLessThan(16);
  hideTooltip(undefined, true);
  restorePopover();
});
