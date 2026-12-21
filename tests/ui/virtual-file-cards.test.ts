import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import {
  virtualOffsets,
  virtualRange,
  VirtualHeightIndex
} from '../../src/renderer/src/components/files/virtual-range';
import { cleanup, render, installPopoverStub } from './helpers';
import { hideTooltip } from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});
it('updates measured rows and locates positions in a 100,000-file list', () => {
  const ids = Array.from({ length: 100_000 }, (_, index) => `id-${index}`);
  const heights = new Map([['id-2', 120], ['id-99998', 150]]);
  const index = new VirtualHeightIndex(ids, heights, 88, 8);
  let offsets = virtualOffsets(ids, heights, 88, 8);
  for (const top of [0, 500, 960_000, 4_800_000, offsets.at(-1)!]) {
    expect(index.range(top, 600, 4)).toEqual(virtualRange(offsets, top, 600, 4));
  }
  index.setHeight(50_000, 201);
  heights.set('id-50000', 201);
  offsets = virtualOffsets(ids, heights, 88, 8);
  expect(index.offset(100_000)).toBe(offsets[100_000]);
  expect(index.range(offsets[50_000], 600, 4)).toEqual(virtualRange(offsets, offsets[50_000], 600, 4));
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
it('supports queue-scoped keyboard selection and navigation', async () => {
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    getThumbnail: vi.fn().mockResolvedValue(null), getFileDetails: vi.fn().mockResolvedValue({ metadata: {} })
  } });
  const model = new AppController();
  model.ready = true;
  model.files = files(20);
  const root = render(FileQueue, { model });
  const scroll = root.querySelector<HTMLDivElement>('.queue-scroll')!;
  const list = root.querySelector<HTMLUListElement>('.file-cards')!;
  Object.defineProperty(scroll, 'clientHeight', { configurable: true, value: 180 });
  scroll.getBoundingClientRect = () => ({ top: 0 }) as DOMRect;
  list.getBoundingClientRect = () => ({ top: -scroll.scrollTop }) as DOMRect;
  flushSync(() => scroll.dispatchEvent(new Event('scroll')));
  const first = list.querySelector<HTMLButtonElement>('.file-select')!;
  first.focus();
  const press = (target: Element, key: string, options: KeyboardEventInit = {}) => {
    const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...options });
    flushSync(() => target.dispatchEvent(event));
    return event;
  };
  expect(press(first, 'a', { ctrlKey: true }).defaultPrevented).toBe(true);
  expect(model.selectedFileIds).toHaveLength(20);
  press(first, 'Escape');
  expect(model.selectedFileIds).toHaveLength(0);
  press(first, 'ArrowDown');
  await vi.waitFor(() => expect(document.activeElement?.closest('.file-card')?.getAttribute('aria-posinset')).toBe('2'));
  expect(model.selectedFileIds).toEqual(['id-1']);
  press(document.activeElement!, 'ArrowDown', { shiftKey: true });
  await vi.waitFor(() => expect(document.activeElement?.closest('.file-card')?.getAttribute('aria-posinset')).toBe('3'));
  expect(model.selectedFileIds).toEqual(['id-1', 'id-2']);
  press(document.activeElement!, 'End', { ctrlKey: true });
  await vi.waitFor(() => expect(document.activeElement?.closest('.file-card')?.getAttribute('aria-posinset')).toBe('20'));
  expect(model.selectedFileIds).toEqual(['id-1', 'id-2']);
  press(document.activeElement!, ' ', { ctrlKey: true });
  expect(model.selectedFileIds).toEqual(['id-1', 'id-2', 'id-19']);
  const otherButton = root.querySelector<HTMLButtonElement>('.remove button')!;
  expect(press(otherButton, 'a', { ctrlKey: true }).defaultPrevented).toBe(true);
  expect(model.selectedFileIds).toHaveLength(20);
  press(otherButton, 'Escape');
  expect(model.selectedFileIds).toEqual([]);
  press(otherButton, 'ArrowDown');
  await vi.waitFor(() => expect(document.activeElement?.closest('.file-card')?.getAttribute('aria-posinset')).toBe('1'));
  expect(model.selectedFileIds).toEqual(['id-0']);
  const input = document.createElement('input');
  root.querySelector('.queue')!.appendChild(input);
  expect(press(input, 'a', { ctrlKey: true }).defaultPrevented).toBe(false);
  expect(model.selectedFileIds).toEqual(['id-0']);
});
it('calculates ranges using measured heights and bounds', () => {
  const offsets = virtualOffsets(['a', 'b', 'c'], new Map([['b', 130]]), 80, 8);
  expect(offsets).toEqual([0, 88, 226, 314]);
  expect(virtualRange(offsets, 90, 100, 0)).toEqual({ start: 1, end: 2 });
  expect(virtualRange(offsets, 9999, 100, 1)).toEqual({ start: 1, end: 3 });
  expect(virtualRange([0], 0, 500, 4)).toEqual({ start: 0, end: 0 });
});
it('counts fully hidden cards at viewport edges, including gaps and measured heights', () => {
  const index = new VirtualHeightIndex(['a', 'b', 'c'], new Map([['b', 130]]), 80, 8);
  expect(index.hiddenCounts(0, 80)).toEqual({ above: 0, below: 2 });
  expect(index.hiddenCounts(80, 8)).toEqual({ above: 1, below: 2 });
  expect(index.hiddenCounts(88, 130)).toEqual({ above: 1, below: 1 });
  expect(index.hiddenCounts(217, 10)).toEqual({ above: 1, below: 0 });
  expect(index.hiddenCounts(226, 80)).toEqual({ above: 2, below: 0 });
  index.setHeight(0, 100);
  expect(index.hiddenCounts(80, 28)).toEqual({ above: 0, below: 2 });
  expect(new VirtualHeightIndex([], new Map(), 80, 8).hiddenCounts(0, 100)).toEqual({ above: 0, below: 0 });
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
  model.files = files(100_000);
  const root = render(FileQueue, { model });
  const scroll = root.querySelector<HTMLDivElement>('.queue-scroll')!;
  const list = root.querySelector<HTMLUListElement>('.file-cards')!;
  Object.defineProperty(scroll, 'clientHeight', { configurable: true, value: 240 });
  scroll.getBoundingClientRect = () => ({ top: 0 }) as DOMRect;
  list.getBoundingClientRect = () => ({ top: -scroll.scrollTop }) as DOMRect;
  flushSync(() => scroll.dispatchEvent(new Event('scroll')));
  expect(root.querySelector('.scroll-count.top')).toBeNull();
  expect(root.querySelector('.scroll-count.bottom')?.textContent).toContain('below');
  expect(list.querySelectorAll('.file-card').length).toBeLessThan(15);
  expect(list.querySelector('.file-card')?.getAttribute('aria-setsize')).toBe('100000');
  flushSync(() => {
    scroll.scrollTop = 960 * 100;
    scroll.dispatchEvent(new Event('scroll'));
  });
  const cards = [...list.querySelectorAll<HTMLElement>('.file-card')];
  expect(root.querySelector('.scroll-count.top')?.textContent).toContain('above');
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
