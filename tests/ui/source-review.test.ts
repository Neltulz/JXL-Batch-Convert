import { renderWithDragDrop } from './helpers';
import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import SourceReviewDialog from '../../src/renderer/src/components/files/SourceReviewDialog.svelte';
import FileQueueCard from '../../src/renderer/src/components/files/FileQueueCard.svelte';
import { defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(window, 'desktop');
});
const source = {
  id: 'source',
  name: 'render.exr',
  path: 'E:\\images\\render.exr',
  directory: 'E:\\images',
  extension: '.exr',
  size: 1024
};

it('offers only linear EXR assumptions, including ACEScg, Rec.2020 and P3-D65', () => {
  const changed = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file: source,
    onapply: vi.fn(),
    onchoicechange: changed,
    exrGroups: [{ layer: '', channels: ['R', 'G', 'B'], omittedChannels: [] }]
  });
  expect(root.querySelectorAll('input[type="radio"]')).toHaveLength(5);
  expect(root.querySelector('input[value="srgb"]')).toBeNull();
  for (const color of ['acescg', 'linear-rec2020', 'linear-p3']) {
    const radio = root.querySelector<HTMLInputElement>(`input[value="${color}"]`)!;
    expect(radio).not.toBeNull();
    flushSync(() => radio.dispatchEvent(new Event('change', { bubbles: true })));
    expect(changed).toHaveBeenLastCalledWith(color);
  }
  expect(root.textContent).toContain('Tagged metadata takes precedence');
});

it('keeps unsupported EXR conversion blocked and presents its actual inspection failure', () => {
  const apply = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file: source,
    choice: 'linear-srgb',
    inspection: { status: 'blocked', summary: 'EXR extra channels are not supported.' },
    previews: [
      { interpretation: 'linear-srgb', preview: null, previewError: 'Extra channels rejected.' }
    ],
    onapply: apply
  });
  expect(root.textContent).toContain('EXR extra channels are not supported.');
  expect(root.textContent).toContain('Extra channels rejected.');
  expect(root.querySelector('input[value="srgb"]')).toBeNull();
  const button = [...root.querySelectorAll('button')].find((item) =>
    item.textContent?.includes('Use for this file')
  )!;
  expect(button.disabled).toBe(true);
  flushSync(() => button.click());
  expect(apply).not.toHaveBeenCalled();
});

it('offers the supported IFF choices, rejects unsafe image URLs, and applies only the selected choice', () => {
  const apply = vi.fn();
  const changed = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file: { ...source, extension: '.iff', name: 'render.iff' },
    choice: 'srgb',
    inspection: { status: 'ready', summary: 'Supported RGB image.' },
    previews: [
      {
        interpretation: 'srgb',
        preview: { dataUrl: 'file:///private/image.png', width: 10, height: 10 }
      }
    ],
    onapply: apply,
    onchoicechange: changed
  });
  expect(root.querySelectorAll('input[type="radio"]')).toHaveLength(3);
  expect(root.querySelector('input[value="acescg"]')).not.toBeNull();
  expect(root.querySelector('img')).toBeNull();
  const linear = root.querySelector<HTMLInputElement>('input[value="linear-srgb"]')!;
  flushSync(() => linear.dispatchEvent(new Event('change', { bubbles: true })));
  expect(changed).toHaveBeenCalledWith('linear-srgb');
  const button = [...root.querySelectorAll('button')].find((item) =>
    item.textContent?.includes('Use for this file')
  )!;
  flushSync(() => button.click());
  expect(apply).toHaveBeenCalledWith('linear-srgb');
});

it('allows a queued file to be reviewed while other files are converting', () => {
  const review = vi.fn();
  const root = renderWithDragDrop(FileQueueCard, {
    file: source,
    status: 'needs-review',
    selected: false,
    disabled: true,
    onselect: vi.fn(),
    onremove: vi.fn(),
    onreview: review
  });
  const button = root.querySelector<HTMLButtonElement>(
    '[aria-label="Review source interpretation for render.exr"]'
  )!;
  expect(button.disabled).toBe(false);
  flushSync(() => button.click());
  expect(review).toHaveBeenCalledOnce();
  expect(
    root.querySelector<HTMLButtonElement>('[aria-label="Remove render.exr from queue"]')!.disabled
  ).toBe(true);
});

it('requires explicit acknowledgment before applying a preview that omits EXR channels', () => {
  const apply = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file: source,
    choice: 'linear-srgb',
    exrLayer: 'beauty',
    exrGroups: [
      {
        layer: 'beauty',
        channels: ['beauty.R', 'beauty.G', 'beauty.B'],
        omittedChannels: ['Z', 'normal.X']
      }
    ],
    inspection: { status: 'ready', summary: 'Preview verified.' },
    onapply: apply
  });
  expect(root.textContent).toContain('Z, normal.X');
  expect(root.textContent?.replace(/\s+/g, ' ')).toContain('original EXR must be retained');
  const button = [...root.querySelectorAll('button')].find((item) =>
    item.textContent?.includes('Use for this file')
  )!;
  expect(button.disabled).toBe(true);
  const checkbox = [...root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')].find(
    (input) => input.parentElement?.textContent?.includes('other layers and channels')
  )!;
  flushSync(() => checkbox.click());
  expect(button.disabled).toBe(false);
  flushSync(() => button.click());
  expect(apply).toHaveBeenCalledWith('linear-srgb');
});

it.each([
  { choice: undefined, assume: false, expected: 'Needs review' },
  { choice: 'linear-srgb' as const, assume: false, expected: 'Queued' },
  { choice: 'require-metadata' as const, assume: true, expected: 'Needs review' }
])(
  'shows early review status using the per-file choice before batch defaults: $expected',
  async ({ choice, assume, expected }) => {
    vi.stubGlobal('IntersectionObserver', undefined);
    Object.defineProperty(window, 'desktop', {
      configurable: true,
      value: {
        getThumbnail: vi.fn().mockResolvedValue(null),
        getFileDetails: vi
          .fn()
          .mockResolvedValue({ metadata: {}, reviewIssue: 'exr-missing-color' })
      }
    });

    const root = renderWithDragDrop(FileQueueCard, {
      file: { ...source, colorInterpretation: choice },
      settings: { ...defaultSettings(), exrAssumeSrgb: assume },
      selected: false,
      disabled: false,
      onselect: vi.fn(),
      onremove: vi.fn()
    });
    await vi.waitFor(() => {
      flushSync();
      expect(root.querySelector('.badge')!.textContent?.trim()).toBe(expected);
    });
  }
);

it('keeps encoding overrides optional, invalidates edits and blocks invalid effort', () => {
  const changed = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file: source,
    settings: { ...defaultSettings(), effort: 7, outputBitDepth: 8 },
    choice: 'require-metadata',
    inspection: { status: 'ready', summary: 'Tagged linear sRGB EXR.' },
    onapply: vi.fn(),
    onpreview: vi.fn(),
    onoverrideschange: changed
  });
  const globalEffort = [...root.querySelectorAll('label')]
    .find((label) => label.textContent?.trim() === 'Use global effort')!
    .querySelector('input')!;
  flushSync(() => globalEffort.click());
  expect(changed).toHaveBeenLastCalledWith({ effort: 7 }, true);
  const input = root.querySelector<HTMLInputElement>('input[type="number"][max="11"]')!;
  flushSync(() => {
    input.value = '12';
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(changed).toHaveBeenLastCalledWith({ effort: 7 }, false);
  expect(root.textContent).toContain('Enter a whole-number effort from 1 to 11.');
  const apply = [...root.querySelectorAll('button')].find((button) =>
    button.textContent?.includes('Use for this file')
  )!;
  const preview = [...root.querySelectorAll('button')].find((button) =>
    button.textContent?.includes('Inspect and preview')
  )!;
  expect(apply.disabled).toBe(true);
  expect(preview.disabled).toBe(true);
  flushSync(() => globalEffort.click());
  expect(changed).toHaveBeenLastCalledWith({}, true);
});

it('offers only Auto as an explicit EXR depth override', () => {
  const changed = vi.fn();
  const root = render(SourceReviewDialog, {
    open: true,
    file: source,
    settings: { ...defaultSettings(), outputBitDepth: 8 },
    onapply: vi.fn(),
    onoverrideschange: changed
  });
  const checkbox = [...root.querySelectorAll('label')]
    .find((label) => label.textContent?.trim() === 'Use global output bit depth')!
    .querySelector('input')!;
  flushSync(() => checkbox.click());
  expect(changed).toHaveBeenLastCalledWith({ outputBitDepth: 'auto' }, true);
  expect(
    [...root.querySelectorAll('select option')].map((option) => option.getAttribute('value'))
  ).toEqual(['auto']);
});
