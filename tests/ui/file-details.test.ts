import { renderWithDragDrop } from './helpers';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { flushSync, tick } from 'svelte';
import type { FileDetails, InputFile } from '../../src/shared/types';
import FileQueueCard from '../../src/renderer/src/components/files/FileQueueCard.svelte';
import { hideTooltip } from '../../src/renderer/src/components/ui/overlays/no-lag-tooltip';
import { fileDetailsTooltip } from '../../src/renderer/src/lib/file-details';
import { cleanup, installPopoverStub, render } from './helpers';

const file: InputFile = {
  id: 'source-id',
  path: 'E:\\images\\photo.png',
  directory: 'E:\\images',
  name: 'photo.png',
  extension: '.png',
  size: 1024
};
let restorePopover: () => void;
beforeEach(() => {
  vi.useFakeTimers();
  restorePopover = installPopoverStub();
  const matches = HTMLElement.prototype.matches;
  vi.spyOn(HTMLElement.prototype, 'matches').mockImplementation(function (
    this: HTMLElement,
    selector
  ) {
    return selector === ':popover-open'
      ? this.dataset.testOpen === 'true'
      : matches.call(this, selector);
  });
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      observe() {}
      disconnect() {}
    }
  );
});
afterEach(async () => {
  hideTooltip(undefined, true);
  vi.runAllTimers();
  await cleanup();
  restorePopover();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(window, 'desktop');
});
function hover(node: HTMLElement): void {
  if (node.getAttribute('aria-label') === `File information for ${file.name}`) {
    const outer = new Event('pointerenter');
    Object.defineProperty(outer, 'pointerType', { value: 'mouse' });
    flushSync(() => node.parentElement!.dispatchEvent(outer));
  }
  const event = new Event('pointerenter');
  Object.defineProperties(event, {
    pointerType: { value: 'mouse' },
    clientX: { value: 40 },
    clientY: { value: 50 }
  });
  flushSync(() => node.dispatchEvent(event));
  flushSync(() => vi.advanceTimersByTime(100));
}
function card(disabled = false, ondetails = vi.fn()) {
  const onselect = vi.fn();
  const root = renderWithDragDrop(FileQueueCard, {
    file,
    selected: false,
    disabled,
    onselect,
    ondetails,
    onremove: vi.fn()
  });
  return {
    root, onselect,
    button: root.querySelector<HTMLElement>(`[aria-label="File information for ${file.name}"]`)!,
    select: root.querySelector<HTMLButtonElement>('.file-select')!
  };
}

it('shows complete file details from the information icon on keyboard focus', async () => {
  const getFileDetails = vi.fn().mockResolvedValue({ metadata: { width: 640, height: 480 } });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    getFileDetails, getPreviewDetails: vi.fn().mockResolvedValue({ preview: null })
  }});
  const { root } = card();
  const icon = root.querySelector<HTMLElement>('[aria-label="File information for photo.png"]')!;
  expect(icon).not.toBeNull();
  flushSync(() => icon.focus());
  await vi.waitFor(() => expect(getFileDetails).toHaveBeenCalledWith('source-id'));
  await tick();
  flushSync();
  const tooltip = document.getElementById('shared-no-lag-tooltip')!;
  expect(tooltip.textContent).toContain('640 × 480 px');
  expect(tooltip.textContent).toContain(file.path);
});

it('loads details and shows the tooltip when hovering the information icon', async () => {
  const getFileDetails = vi.fn().mockResolvedValue({ metadata: { colorSpace: 'sRGB' } });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    getFileDetails, getPreviewDetails: vi.fn().mockResolvedValue({ preview: null })
  }});
  const { root } = card();
  const icon = root.querySelector<HTMLElement>('[aria-label="File information for photo.png"]')!;
  hover(icon.parentElement!);
  hover(icon);
  vi.advanceTimersByTime(120);
  await Promise.resolve();
  await tick();
  flushSync();
  expect(getFileDetails).toHaveBeenCalledWith('source-id');
  const tooltip = document.getElementById('shared-no-lag-tooltip')!;
  expect(tooltip.textContent).toContain('sRGB');
  expect(tooltip.textContent).toContain(file.path);
});

it('does not show file details when hovering the card itself', () => {
  const { select } = card();
  hover(select);
  vi.advanceTimersByTime(500);
  expect(select.getAttribute('aria-describedby')).not.toContain('shared-no-lag-tooltip');
  expect(document.getElementById('shared-no-lag-tooltip')?.dataset.testOpen).toBeUndefined();
});

it('loads source details only on hover and updates the visible tooltip with a larger preview column', async () => {
  let finish!: (details: FileDetails) => void;
  const getFileDetails = vi.fn(
    () =>
      new Promise<FileDetails>((resolve) => {
        finish = resolve;
      })
  );
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: { getFileDetails, getPreviewDetails: vi.fn().mockResolvedValue({ preview: null }) }
  });
  const { root, button } = card();
  expect(getFileDetails).not.toHaveBeenCalled();
  expect(root.querySelector('[title]')).toBeNull();
  hover(button);
  vi.advanceTimersByTime(120);
  const tooltip = document.getElementById('shared-no-lag-tooltip')!;
  expect(tooltip.textContent).toContain('Loading…');
  const position = tooltip.style.transform;
  finish({
    metadata: {
      width: 4096,
      height: 2048,
      bitDepth: 16,
      sampleType: 'floating-point',
      channels: 4,
      colorSpace: '<RGB>',
      hasIcc: true,
      alphaChannel: 'present',
      hdr: 'HLG'
    },
    preview: { dataUrl: 'data:image/png;base64,preview', width: 192, height: 96 }
  });
  await Promise.resolve();
  await tick();
  flushSync();
  expect(getFileDetails).toHaveBeenCalledExactlyOnceWith('source-id');
  expect(tooltip.textContent).toContain('4,096 × 2,048 px');
  expect(tooltip.textContent).toContain('16-bit per channel');
  expect(tooltip.textContent).toContain('Floating point');
  expect(tooltip.textContent).toContain('Embedded');
  expect(tooltip.textContent).toContain('<RGB>');
  expect(tooltip.querySelector('rgb')).toBeNull();
  expect(tooltip.textContent).not.toContain('Loading…');
  expect(tooltip.querySelector('.no-lag-tooltip-image')?.getAttribute('src')).toBe(
    'data:image/png;base64,preview'
  );
  expect(
    tooltip.querySelector('.no-lag-tooltip-layout .no-lag-tooltip-information dl')
  ).not.toBeNull();
  expect(tooltip.style.transform).toBe(position);
  expect(tooltip.dataset.testOpen).toBe('true');
  expect(tooltip.querySelector('.no-lag-tooltip-footer')?.textContent).toBe(file.path);
  hover(root.querySelector('.thumbnail')!);
  expect(tooltip.querySelector('.no-lag-tooltip-heading')?.textContent).toBe(file.name);
  hover(button);
  expect(getFileDetails).toHaveBeenCalledTimes(1);
});

it('does not queue metadata when the pointer only passes over a file', () => {
  const getFileDetails = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getFileDetails } });
  const { button, root } = card();
  const event = new Event('pointerenter');
  Object.defineProperty(event, 'pointerType', { value: 'mouse' });
  flushSync(() => root.querySelector('.info-icon')!.dispatchEvent(event));
  vi.advanceTimersByTime(99);
  flushSync(() => root.querySelector('.info-icon')!.dispatchEvent(new Event('pointerleave')));
  vi.advanceTimersByTime(100);
  expect(getFileDetails).not.toHaveBeenCalled();
});

it('uses details arriving before the initial hover delay and reports unavailable previews honestly', async () => {
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getFileDetails: vi.fn().mockResolvedValue({
        metadata: {},
        metadataError: 'Metadata unavailable'
      }),
      getPreviewDetails: vi.fn().mockResolvedValue({
        preview: null,
        previewError: 'Preview unavailable: unsupported image'
      })
    }
  });
  const { button } = card();
  hover(button);
  await Promise.resolve();
  await tick();
  flushSync();
  vi.advanceTimersByTime(120);
  const tooltip = document.getElementById('shared-no-lag-tooltip')!;
  expect(tooltip.textContent).not.toContain('Loading…');
  expect(tooltip.textContent).toContain('Not reported');
  expect(tooltip.textContent).toContain('Metadata unavailable');
  expect(tooltip.textContent).toContain('Preview unavailable: unsupported image');
  expect(tooltip.querySelector('img')).toBeNull();
});

it('shows source dimensions while a slow preview is still being generated', async () => {
  let finishPreview!: (result: { preview: null; previewError: string }) => void;
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getFileDetails: vi.fn().mockResolvedValue({ metadata: { width: 8192, height: 8192 } }),
      getPreviewDetails: vi.fn(
        () =>
          new Promise((resolve) => {
            finishPreview = resolve;
          })
      )
    }
  });
  const { button } = card();
  hover(button);
  await Promise.resolve();
  await tick();
  flushSync();
  vi.advanceTimersByTime(120);
  const tooltip = document.getElementById('shared-no-lag-tooltip')!;
  expect(tooltip.textContent).toContain('8,192 × 8,192 px');
  expect(tooltip.textContent).not.toContain('Loading…');
  finishPreview({ preview: null, previewError: 'Preview timed out.' });
  await Promise.resolve();
  await tick();
  flushSync();
  expect(tooltip.textContent).toContain('Preview timed out.');
});

it('refreshes the queue thumbnail when a later hover successfully retries a preview', async () => {
  vi.stubGlobal('IntersectionObserver', undefined);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getThumbnail: vi.fn().mockResolvedValue(null),
      getFileDetails: vi.fn().mockResolvedValue({ metadata: {} }),
      getPreviewDetails: vi.fn().mockResolvedValue({
        preview: {
          dataUrl: 'data:image/png;base64,refreshed',
          width: 96,
          height: 64
        }
      })
    }
  });
  const { root, button } = card();
  await Promise.resolve();
  await tick();
  flushSync();
  expect(root.querySelector('.thumbnail')?.getAttribute('data-preview')).toBe('unavailable');
  hover(button);
  await Promise.resolve();
  await tick();
  flushSync();
  expect(root.querySelector('.thumbnail img')?.getAttribute('src')).toBe(
    'data:image/png;base64,refreshed'
  );
});

it('keeps keyboard details available while selection is disabled and isolates lookup failures', async () => {
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: { getFileDetails: vi.fn().mockRejectedValue(new Error('private details')) }
  });
  const { button, select, onselect } = card(true);
  expect(select.disabled).toBe(false);
  expect(select.getAttribute('aria-disabled')).toBe('true');
  flushSync(() => {
    button.focus();
    select.click();
  });
  await Promise.resolve();
  await tick();
  flushSync();
  expect(onselect).not.toHaveBeenCalled();
  expect(button.getAttribute('aria-describedby')).toContain('shared-no-lag-tooltip');
  const tooltip = document.getElementById('shared-no-lag-tooltip')!;
  expect(tooltip.textContent).toContain('Image details unavailable');
  expect(tooltip.textContent).not.toContain('private details');
  button.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
  expect(button.hasAttribute('aria-describedby')).toBe(false);
});

it('rejects unsafe preview sources and does not infer missing source properties', () => {
  const tooltip = fileDetailsTooltip(
    file,
    {
      metadata: {},
      preview: { dataUrl: 'file:///private/image.png', width: 192, height: 96 }
    },
    false
  );
  expect(typeof tooltip).toBe('object');
  if (typeof tooltip === 'string') throw new Error('Expected structured details');
  expect(tooltip.image).toBeUndefined();
  expect(tooltip.rows?.find((row) => row.label === 'Dimensions')?.value).toBe('Not reported');
  expect(tooltip.rows?.find((row) => row.label === 'ICC profile')?.value).toBe('Not reported');
});

it('shows GIF animation frame counts when reported', () => {
  const tooltip = fileDetailsTooltip(file, { metadata: { frameCount: 45 } }, false);
  if (typeof tooltip === 'string') throw new Error('Expected structured details');
  expect(tooltip.rows?.find((row) => row.label === 'Animation')?.value).toBe('45 frames');
});

it.each(['pointerleave', 'Escape'])(
  'does not reopen dismissed details after %s while loading',
  async (dismissal) => {
    let finish!: (details: FileDetails) => void;
    const getFileDetails = vi.fn(
      () =>
        new Promise<FileDetails>((resolve) => {
          finish = resolve;
        })
    );
    Object.defineProperty(window, 'desktop', { configurable: true, value: { getFileDetails } });
    const { button } = card();
    hover(button);
    vi.advanceTimersByTime(120);
    flushSync(() =>
      button.dispatchEvent(
        dismissal === 'Escape'
          ? new KeyboardEvent('keydown', { key: 'Escape' })
          : new Event('pointerleave')
      )
    );
    finish({ metadata: { width: 400, height: 200 }, preview: null });
    await Promise.resolve();
    await tick();
    flushSync();
    vi.advanceTimersByTime(220);
    expect(button.hasAttribute('aria-describedby')).toBe(false);
    expect(document.getElementById('shared-no-lag-tooltip')?.dataset.testOpen).toBeUndefined();
  }
);

it('retries transient failures on a later hover without starting simultaneous or automatic retries', async () => {
  const getFileDetails = vi
    .fn()
    .mockResolvedValueOnce({ metadata: {}, metadataError: 'Temporarily unavailable' })
    .mockResolvedValue({ metadata: { width: 400, height: 200 }, preview: null });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getFileDetails } });
  const { button } = card();
  hover(button);
  hover(button);
  expect(getFileDetails).toHaveBeenCalledTimes(1);
  await Promise.resolve();
  await tick();
  flushSync();
  vi.advanceTimersByTime(500);
  expect(getFileDetails).toHaveBeenCalledTimes(1);
  button.dispatchEvent(new Event('pointerleave'));
  button.parentElement!.dispatchEvent(new Event('pointerleave'));
  hover(button);
  await Promise.resolve();
  await tick();
  flushSync();
  expect(getFileDetails).toHaveBeenCalledTimes(2);
  expect(document.getElementById('shared-no-lag-tooltip')?.textContent).toContain('400 × 200 px');
});

it('revalidates successful details on a later hover so the backend can detect changed sources', async () => {
  const getFileDetails = vi
    .fn()
    .mockResolvedValue({ metadata: { width: 400, height: 200 }, preview: null });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getFileDetails } });
  const { button } = card();
  hover(button);
  await Promise.resolve();
  await tick();
  flushSync();
  button.dispatchEvent(new Event('pointerleave'));
  button.parentElement!.dispatchEvent(new Event('pointerleave'));
  getFileDetails.mockResolvedValue({ metadata: { width: 800, height: 600 }, preview: null });
  hover(button);
  await Promise.resolve();
  await tick();
  flushSync();
  expect(getFileDetails).toHaveBeenCalledTimes(2);
  vi.advanceTimersByTime(120);
  expect(document.getElementById('shared-no-lag-tooltip')?.textContent).toContain('800 × 600 px');
});

it.each([true, false])('reports unavailable metadata to preflight (rejected=%s)', async rejected => {
  const metadataError = rejected ? 'Image details unavailable' : 'Invalid header';
  const getFileDetails = rejected ? vi.fn().mockRejectedValue(new Error('failed'))
    : vi.fn().mockResolvedValue({ metadata: {}, metadataError });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getFileDetails } });
  const ondetails = vi.fn();
  hover(card(false, ondetails).button);
  await vi.advanceTimersByTimeAsync(120);
  expect(ondetails).toHaveBeenCalledWith(expect.objectContaining({ metadataError }));
});
