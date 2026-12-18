import { renderWithDragDrop } from './helpers';
import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import { defaultSettings } from '../../src/shared/settings';
import type { InputFile } from '../../src/shared/types';
import { fileWarnings, isConvertibleFormat } from '../../src/renderer/src/lib/file-warnings';
import FileQueueCard from '../../src/renderer/src/components/files/FileQueueCard.svelte';
import { cleanup, installPopoverStub, render } from './helpers';

const input = (extension: string): InputFile => ({
  id: 'file',
  path: `E:\\image${extension}`,
  name: `image${extension}`,
  directory: 'E:\\',
  extension,
  size: 100
});
afterEach(async () => {
  await cleanup();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(window, 'desktop');
});

it('describes format-specific omissions separately from unsupported inputs', () => {
  const settings = defaultSettings();
  const exr = fileWarnings(input('.exr'), undefined, settings);
  expect(exr.map((row) => row.value).join(' ')).toContain(
    'Other channels are omitted only after review'
  );
  for (const ext of ['.psd', '.PSB']) {
    expect(fileWarnings(input(ext), undefined, settings)[0].value).toContain('saved composite');
  }
  for (const ext of ['.jp2', '.j2k', '.jpc', '.J2C', '.ppm', '.pgm', '.pnm', '.pbm', '.pam']) {
    expect(isConvertibleFormat(ext)).toBe(true);
  }
  expect(isConvertibleFormat('.pfm')).toBe(false);
  for (const [width, rejected] of [[10000, false], [15000, true]] as const) {
    const warnings = fileWarnings(input('.ppm'), { width, height: 5000 }, settings);
    expect(warnings.some((row) => row.label === 'Image size')).toBe(rejected);
  }
  const rejected = fileWarnings(input('.pam'), { bitDepth: 16 }, { ...settings, outputBitDepth: 8 });
  expect(rejected.find((row) => row.label === 'Bit depth')?.value).toContain('rejected');
  for (const ext of ['.icb', '.VDA', '.vst', '.ICO', '.dib']) {
    expect(isConvertibleFormat(ext)).toBe(true);
    expect(fileWarnings(input(ext), undefined, settings)[0].value).toContain('original is kept');
  }
  expect(fileWarnings(input('.cur'), undefined, settings)[0].label).toBe('Unsupported format');
  expect(fileWarnings(input('.png'), undefined, settings)).toEqual([]);
});

it('uses per-file color and depth overrides before global settings', () => {
  const settings = { ...defaultSettings(), outputBitDepth: 8 as const };
  const exr = fileWarnings(
    {
      ...input('.exr'),
      colorInterpretation: 'linear-srgb',
      encodingOverrides: { outputBitDepth: 'auto' }
    },
    undefined,
    settings
  );
  expect(exr.some((row) => row.label === 'Color' || row.label === 'Bit depth')).toBe(false);
  const iff = fileWarnings({ ...input('.iff'), colorInterpretation: 'srgb' }, undefined, settings);
  expect(iff.some((row) => row.label === 'Color')).toBe(false);
});

it('uses current settings and known source facts without claiming rejected formats lose precision', () => {
  const settings = {
    ...defaultSettings(),
    outputBitDepth: 8 as const,
    keepInvisible: false,
    alphaDistance: 1
  };
  const rows = fileWarnings(input('.png'), { bitDepth: 16, alphaChannel: 'present' }, settings);
  expect(rows.map((row) => row.label)).toEqual(['Bit depth', 'Alpha', 'Invisible RGB']);
  expect(rows[0].value).toContain('16 to 8');
  expect(fileWarnings(input('.png'), { bitDepth: 8, alphaChannel: 'none' }, settings)).toEqual([]);
  expect(
    fileWarnings(input('.png'), { hasIcc: true }, settings).some(
      (row) => row.label === 'Color profile'
    )
  ).toBe(true);
  const jxr = fileWarnings(input('.jxr'), { bitDepth: 32, requiresAutoBitDepth: true }, settings);
  expect(jxr.find((row) => row.label === 'Bit depth')?.value).toContain('rejected');
  const iff = fileWarnings(input('.iff'), { bitDepth: 8, alphaChannel: 'present' }, settings);
  expect(iff.some((row) => row.label === 'Alpha' || row.label === 'Invisible RGB')).toBe(false);
});

it('shows an accessible warning beside a special file without blocking selection', () => {
  const restore = installPopoverStub();
  const select = vi.fn();
  try {
    const root = renderWithDragDrop(FileQueueCard, {
      file: input('.exr'),
      selected: false,
      disabled: false,
      settings: defaultSettings(),
      onselect: select,
      onremove: vi.fn()
    });
    expect(root.querySelector('.file-card.has-warning')).not.toBeNull();
    const icon = root.querySelector<HTMLElement>(
      '[aria-label="Conversion information for image.exr"]'
    )!;
    expect(icon).not.toBeNull();
    flushSync(() => icon.focus());
    expect(document.querySelector('[role="tooltip"]')?.textContent).toContain(
      'Other channels are omitted only after review'
    );
    flushSync(() => root.querySelector<HTMLButtonElement>('.file-select')!.click());
    expect(select).toHaveBeenCalledOnce();
  } finally {
    restore();
  }
});

it('marks unsupported formats before conversion', () => {
  const root = renderWithDragDrop(FileQueueCard, {
    file: input('.pfm'), selected: false, disabled: false,
    settings: defaultSettings(), onselect: vi.fn(), onremove: vi.fn()
  });
  expect(root.textContent).toContain('Not supported');
  expect(root.querySelector('.file-card.has-warning')).not.toBeNull();
});

it('inspects visible files and flags a confirmed bit-depth reduction', async () => {
  const observers: { node?: Element; notify: () => void }[] = [];
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      private entry: { node?: Element; notify: () => void };
      constructor(callback: (entries: { isIntersecting: boolean }[]) => void) {
        this.entry = { notify: () => callback([{ isIntersecting: true }]) };
        observers.push(this.entry);
      }
      observe(node: Element) {
        this.entry.node = node;
      }
      disconnect() {}
    }
  );
  const getFileDetails = vi
    .fn()
    .mockResolvedValue({ metadata: { bitDepth: 16, alphaChannel: 'none' } });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getFileDetails } });
  const root = renderWithDragDrop(FileQueueCard, {
    file: input('.png'),
    selected: false,
    disabled: false,
    settings: { ...defaultSettings(), outputBitDepth: 8 },
    onselect: vi.fn(),
    onremove: vi.fn()
  });
  expect(root.querySelector('.file-card.has-warning')).toBeNull();
  flushSync(() => observers.find((entry) => entry.node?.classList.contains('thumbnail'))!.notify());
  await vi.waitFor(() => {
    flushSync();
    expect(root.querySelector('.file-card.has-warning')).not.toBeNull();
  });
  expect(getFileDetails).toHaveBeenCalledOnce();
});
