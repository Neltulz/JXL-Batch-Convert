import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, clickDialogButton, installPopoverStub, render } from './helpers';
const visible: (() => void)[] = [];
beforeEach(() => {
  visible.length = 0;
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
      observe() {
        visible.push(() => this.callback([{ isIntersecting: true }]));
      }
      disconnect() {}
    }
  );
});
afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(window, 'desktop');
});

it('shows the reason for a review status in the file information tooltip', () => {
  const restorePopover = installPopoverStub();
  try {
    Object.defineProperty(window, 'desktop', { configurable: true, value: {
      getThumbnail: vi.fn().mockResolvedValue(null), getFileDetails: vi.fn().mockResolvedValue({ metadata: {} }),
      getPreviewDetails: vi.fn().mockResolvedValue({})
    } });
    const model = new AppController();
    model.files = [{ id: 'one', name: 'photo.png', path: 'C:\\in\\photo.png', directory: 'C:\\in', extension: '.png', size: 1 }];
    model.statuses = { one: 'needs-review' };
    model.results = { one: { name: 'photo.png', status: 'needs-review', message: 'No completed conversion was recorded.' } };
    const root = render(FileQueue, { model });
    const info = root.querySelector<HTMLElement>('[aria-label="File information for photo.png"]')!;
    flushSync(() => info.focus());
    expect(document.getElementById('shared-no-lag-tooltip')?.textContent).toContain('No completed conversion was recorded.');
    info.blur();
  } finally { restorePopover(); }
});

it('labels animated and still GIFs and marks only animated thumbnails', async () => {
  const getFileDetails = vi.fn(async (id: string) => ({ metadata: { frameCount: id === 'animated' ? 45 : 1 } }));
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    getThumbnail: vi.fn().mockResolvedValue(null), getFileDetails, getPreviewDetails: vi.fn().mockResolvedValue({})
  } });
  const model = new AppController();
  model.files = ['animated', 'still'].map((id) => ({
    id, name: `${id}.gif`, path: `C:\\in\\${id}.gif`, directory: 'C:\\in', extension: '.gif', size: 100
  }));
  const root = render(FileQueue, { model });
  const cards = root.querySelectorAll('li.file-card');
  expect(cards[0].textContent).not.toContain('Animated');
  expect(cards[1].textContent).not.toContain('Still');
  flushSync(() => visible.slice().forEach((notify) => notify()));
  await vi.waitFor(() => {
    flushSync();
    expect(cards[0].querySelector('.metadata')?.textContent).toContain('Animated');
    expect(cards[1].querySelector('.metadata')?.textContent).toContain('Still');
  });
  expect(cards[0].querySelector('[data-animation-indicator]')).not.toBeNull();
  expect(cards[1].querySelector('[data-animation-indicator]')).toBeNull();
  expect(getFileDetails).toHaveBeenCalledTimes(2);
});

it('does not guess whether a GIF is animated when metadata is unavailable', async () => {
  const getFileDetails = vi.fn().mockResolvedValue({ metadata: {}, metadataError: 'Unavailable' });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    getThumbnail: vi.fn().mockResolvedValue(null), getFileDetails
  } });
  const model = new AppController();
  model.files = [{ id: 'unknown', name: 'unknown.gif', path: 'C:\\in\\unknown.gif', directory: 'C:\\in', extension: '.gif', size: 100 }];
  const root = render(FileQueue, { model });
  flushSync(() => visible.slice().forEach((notify) => notify()));
  await vi.waitFor(() => expect(getFileDetails).toHaveBeenCalledTimes(1));
  const card = root.querySelector('li.file-card')!;
  expect(card.querySelector('.metadata')?.textContent).not.toContain('Still');
  expect(card.querySelector('.metadata')?.textContent).not.toContain('Animated');
  expect(card.querySelector('[data-animation-indicator]')).toBeNull();
});

it.each(['webp', 'jxl', 'avif', 'png', 'apng'])('marks animated %s files in the queue', async (extension) => {
  const getFileDetails = vi.fn().mockResolvedValue({ metadata: { isAnimated: true } });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    getThumbnail: vi.fn().mockResolvedValue(null), getFileDetails, getPreviewDetails: vi.fn().mockResolvedValue({})
  } });
  const model = new AppController();
  model.files = [{ id: 'animated', name: `animated.${extension}`, path: `C:\\in\\animated.${extension}`, directory: 'C:\\in', extension: `.${extension}`, size: 100 }];
  const root = render(FileQueue, { model });
  flushSync(() => visible.slice().forEach((notify) => notify()));
  await vi.waitFor(() => {
    flushSync();
    expect(root.querySelector('.metadata')?.textContent).toContain('Animated');
    expect(root.querySelector('[data-animation-indicator]')).not.toBeNull();
  });
});

it.each(['webp', 'jxl', 'avif'])('labels still %s files without an animation icon', async (extension) => {
  const getFileDetails = vi.fn().mockResolvedValue({ metadata: { isAnimated: false, frameCount: 1 } });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    getThumbnail: vi.fn().mockResolvedValue(null), getFileDetails, getPreviewDetails: vi.fn().mockResolvedValue({})
  } });
  const model = new AppController();
  model.files = [{ id: 'still', name: `still.${extension}`, path: `C:\\in\\still.${extension}`, directory: 'C:\\in', extension: `.${extension}`, size: 100 }];
  const root = render(FileQueue, { model });
  flushSync(() => visible.slice().forEach((notify) => notify()));
  await vi.waitFor(() => {
    flushSync();
    expect(root.querySelector('.metadata')?.textContent).toContain('Still');
  });
  expect(root.querySelector('[data-animation-indicator]')).toBeNull();
});
it('renders a three-line card with a thumbnail and keeps selection/removal separate', async () => {
  const getThumbnail = vi
    .fn()
    .mockResolvedValue({ dataUrl: 'data:image/png;base64,preview', width: 64, height: 32 });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getThumbnail } });
  const model = new AppController();
  model.files = [
    {
      id: 'image-id',
      name: 'photo.avif',
      path: 'E:\\images\\photo.avif',
      directory: 'E:\\images',
      extension: '.avif',
      size: 1024
    }
  ];
  const root = render(FileQueue, { model });
  expect(root.querySelector('table')).toBeNull();
  const card = root.querySelector('li')!;
  expect(card.querySelector('.filename')!.textContent).toBe('photo.avif');
  expect(card.querySelector('.metadata')!.textContent).toContain('1.0 KB');
  expect(card.querySelector('.metadata')!.textContent).toContain('Queued');
  expect(card.querySelector('.folder')!.textContent).toBe('E:\\images');
  expect(getThumbnail).not.toHaveBeenCalled();
  expect(card.querySelector('[data-preview="pending"] .spinner')).not.toBeNull();
  expect(card.querySelector('[aria-label^="Thumbnail unavailable"]')).toBeNull();
  flushSync(() => visible[0]());
  await vi.waitFor(() => {
    flushSync();
    expect(card.querySelector('img')?.getAttribute('src')).toBe('data:image/png;base64,preview');
  });
  expect(getThumbnail).toHaveBeenCalledExactlyOnceWith('image-id');
  expect(card.querySelector('[aria-label^="Thumbnail unavailable"]')).toBeNull();
  expect(card.querySelector('.spinner')).toBeNull();
  flushSync(() => card.querySelector<HTMLButtonElement>('.file-select')!.click());
  expect(model.selectedId).toBe('image-id');
  expect(card.querySelector('.file-select')!.getAttribute('aria-pressed')).toBe('true');
  flushSync(() =>
    card.querySelector<HTMLButtonElement>('[aria-label="Remove photo.avif from queue"]')!.click()
  );
  expect(root.querySelector('dialog')?.textContent).toContain('photo.avif');
  clickDialogButton(root, 'Remove file');
  expect(model.files).toHaveLength(0);
  expect(model.selectedId).toBe('');
});
it('shows a format placeholder when thumbnail generation fails', async () => {
  const getThumbnail = vi.fn().mockRejectedValueOnce(new Error('Unsupported image'))
    .mockResolvedValue({ dataUrl: 'data:image/png;base64,preview', width: 64, height: 32 });
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: { getThumbnail }
  });
  const model = new AppController();
  model.files = [
    {
      id: 'bad',
      name: 'broken.jxl',
      path: 'E:\\broken.jxl',
      directory: 'E:\\',
      extension: '.jxl',
      size: 12
    }
  ];
  const root = render(FileQueue, { model });
  flushSync(() => visible[0]());
  await vi.waitFor(() => {
    flushSync();
    expect(root.querySelector('[data-preview="unavailable"]')).not.toBeNull();
  });
  expect(root.querySelector('img')).toBeNull();
  expect(root.querySelector('.spinner')).toBeNull();
  expect(root.querySelector('.format')!.textContent).toBe('JXL');
  const warning = root.querySelector<HTMLElement>('[aria-label="Retry thumbnail for broken.jxl"]')!;
  expect(warning).not.toBeNull();
  const restorePopover = installPopoverStub();
  flushSync(() => warning.focus());
  expect(document.getElementById('shared-no-lag-tooltip')?.textContent).toContain('Thumbnail generation failed');
  flushSync(() => warning.click());
  await vi.waitFor(() => {
    flushSync();
    expect(root.querySelector('.thumbnail img')?.getAttribute('src')).toBe('data:image/png;base64,preview');
  });
  expect(getThumbnail).toHaveBeenCalledTimes(2);
  expect(model.selectedId).toBe('');
  restorePopover();
  expect(model.error).toBe('');
});
