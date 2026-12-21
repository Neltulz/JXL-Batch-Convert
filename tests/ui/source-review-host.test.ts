import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import SourceReviewHost from '../../src/renderer/src/components/files/SourceReviewHost.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';
import type {
  ColorChoicePreview,
  ExrChannelDiscovery,
  SourceIdentity
} from '../../src/shared/types';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});

it('does not apply a preview rendered with a different IFF alpha association', async () => {
  const identity = { device: '1', inode: '2', size: 12, modified: '3', changed: '4', sha256: 'a'.repeat(64) };
  const getColorPreviews = vi.fn().mockResolvedValue([{ interpretation: 'srgb', iffAlpha: 'premultiplied', preview: { dataUrl: 'data:image/png;base64,AA==', width: 1, height: 1 }, sourceIdentity: identity }]);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getColorPreviews, cancelColorPreviews: vi.fn().mockResolvedValue(undefined), getPreviewDetails: vi.fn().mockResolvedValue({ preview: null }) } });
  const model = new AppController();
  model.files = [{ id: '1', name: 'a.iff', path: 'E:\\a.iff', directory: 'E:\\', extension: '.iff', size: 12, iffAlpha: 'straight' }];
  model.sourceReviewId = '1';
  const root = render(SourceReviewHost, { model });
  const radio = root.querySelector<HTMLInputElement>('input[value="srgb"]')!;
  flushSync(() => { radio.checked = true; radio.dispatchEvent(new Event('change', { bubbles: true })); });
  await vi.waitFor(() => expect(getColorPreviews).toHaveBeenCalledWith(expect.objectContaining({ iffAlpha: 'straight' })));
  await vi.waitFor(() => {
    flushSync();
    const apply = [...root.querySelectorAll<HTMLButtonElement>('button')].find((button) => button.textContent?.includes('Use for this file'))!;
    expect(apply.disabled).toBe(true);
  });
  expect(model.files[0].reviewedSourceIdentity).toBeUndefined();
});

it('keeps an IFF alpha choice bound to its reviewed identity in batch requests', async () => {
  const identity = { device: '1', inode: '2', size: 12, modified: '3', changed: '4', sha256: 'a'.repeat(64) };
  const startBatch = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { outputPublicationBlocked: async () => false, startBatch } });
  const model = new AppController();
  model.files = [{ id: '1', name: 'a.iff', path: 'E:\\a.iff', directory: 'E:\\', extension: '.iff', size: 12 }];
  model.applySourceReview('1', 'srgb', {}, identity, undefined, 'straight');
  await model.start();
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledWith(expect.objectContaining({ iffAlphaAssociations: { '1': 'straight' }, reviewedSourceIdentities: { '1': identity } }));
  model.clearSourceReview('1');
  expect(model.files[0].iffAlpha).toBeUndefined();
});

it('applies only a successfully previewed choice and retains the reviewed identity', async () => {
  const identity = {
    device: '1',
    inode: '2',
    size: 12,
    modified: '3',
    changed: '4',
    sha256: 'a'.repeat(64)
  };
  const getColorPreviews = vi.fn().mockResolvedValue([
    {
      interpretation: 'srgb',
      preview: { dataUrl: 'data:image/png;base64,AA==', width: 1, height: 1 },
      sourceIdentity: identity
    }
  ]);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getColorPreviews,
      outputPublicationBlocked: async () => false,
      startBatch: vi.fn().mockResolvedValue(undefined),
      cancelColorPreviews: vi.fn().mockResolvedValue(undefined),
      getPreviewDetails: vi.fn().mockResolvedValue({ preview: null })
    }
  });
  const model = new AppController();
  model.files = [
    { id: '1', name: 'a.iff', path: 'E:\\a.iff', directory: 'E:\\', extension: '.iff', size: 12 }
  ];
  model.sourceReviewId = '1';
  const root = render(SourceReviewHost, { model });
  const radio = root.querySelector<HTMLInputElement>('input[value="srgb"]')!;
  flushSync(() => {
    radio.checked = true;
    radio.dispatchEvent(new Event('change', { bubbles: true }));
  });
  const useGlobalEffort = [...root.querySelectorAll('label')]
    .find((label) => label.textContent?.trim() === 'Use global effort')!
    .querySelector<HTMLInputElement>('input')!;
  flushSync(() => useGlobalEffort.click());
  const effort = root.querySelector<HTMLInputElement>('input[type="number"][max="11"]')!;
  flushSync(() => {
    effort.value = '3';
    effort.dispatchEvent(new Event('input', { bubbles: true }));
  });
  const apply = [...root.querySelectorAll<HTMLButtonElement>('button')].find((item) =>
    item.textContent?.includes('Use for this file')
  )!;
  await vi.waitFor(() => {
    flushSync();
    expect(apply.disabled).toBe(false);
  });
  flushSync(() => apply.click());
  expect(model.files[0]).toMatchObject({
    colorInterpretation: 'srgb',
    encodingOverrides: { effort: 3 },
    reviewedSourceIdentity: identity
  });
  expect(model.sourceReviewId).toBe('');
  expect(getColorPreviews).toHaveBeenCalledOnce();
  expect(getColorPreviews).toHaveBeenCalledWith(
    expect.objectContaining({ settings: expect.objectContaining({ effort: 3 }) })
  );
  await model.start();
  await model.continueBatch();
  const request = vi.mocked(window.desktop.startBatch).mock.calls[0][0];
  expect(() => structuredClone(request)).not.toThrow();
  expect(request.encodingOverrides).toEqual({ '1': { effort: 3 } });
  expect(request.reviewedSourceIdentities).toEqual({ '1': identity });
});

it('does not apply a preview if the global conversion settings changed while it was rendering', async () => {
  let finish!: (result: unknown) => void;
  const pending = new Promise((resolve) => {
    finish = resolve;
  });
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getColorPreviews: vi.fn().mockReturnValue(pending),
      cancelColorPreviews: vi.fn().mockResolvedValue(undefined),
      getPreviewDetails: vi.fn().mockResolvedValue({ preview: null })
    }
  });
  const model = new AppController();
  model.files = [
    { id: '1', name: 'a.iff', path: 'E:\\a.iff', directory: 'E:\\', extension: '.iff', size: 12 }
  ];
  model.sourceReviewId = '1';
  const root = render(SourceReviewHost, { model });
  const radio = root.querySelector<HTMLInputElement>('input[value="srgb"]')!;
  flushSync(() => {
    radio.checked = true;
    radio.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await vi.waitFor(() => expect(window.desktop.getColorPreviews).toHaveBeenCalledOnce());
  flushSync(() => {
    model.settings.distance = 2;
  });
  finish([
    {
      interpretation: 'srgb',
      preview: { dataUrl: 'data:image/png;base64,AA==', width: 1, height: 1 },
      sourceIdentity: {
        device: '1',
        inode: '2',
        size: 12,
        modified: '3',
        changed: '4',
        sha256: 'a'.repeat(64)
      }
    }
  ]);
  await Promise.resolve();
  flushSync();
  const apply = [...root.querySelectorAll<HTMLButtonElement>('button')].find((item) =>
    item.textContent?.includes('Use for this file')
  )!;
  expect(apply.disabled).toBe(true);
  expect(model.files[0].colorInterpretation).toBeUndefined();
});

it('keeps a preview running when another queued file changes', async () => {
  let finish!: (result: unknown) => void;
  const pending = new Promise((resolve) => {
    finish = resolve;
  });
  const cancel = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getColorPreviews: vi.fn().mockReturnValue(pending),
      cancelColorPreviews: cancel,
      getPreviewDetails: vi.fn().mockResolvedValue({ preview: null })
    }
  });
  const model = new AppController();
  model.files = [
    { id: '1', name: 'a.iff', path: 'E:\\a.iff', directory: 'E:\\', extension: '.iff', size: 12 },
    { id: '2', name: 'b.png', path: 'E:\\b.png', directory: 'E:\\', extension: '.png', size: 12 }
  ];
  model.sourceReviewId = '1';
  const root = render(SourceReviewHost, { model });
  const radio = root.querySelector<HTMLInputElement>('input[value="srgb"]')!;
  flushSync(() => {
    radio.checked = true;
    radio.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await vi.waitFor(() => expect(window.desktop.getColorPreviews).toHaveBeenCalledOnce());
  flushSync(() => {
    model.files = model.files.filter((entry) => entry.id !== '2');
  });
  finish([
    {
      interpretation: 'srgb',
      preview: { dataUrl: 'data:image/png;base64,AA==', width: 1, height: 1 },
      sourceIdentity: {
        device: '1',
        inode: '2',
        size: 12,
        modified: '3',
        changed: '4',
        sha256: 'a'.repeat(64)
      }
    }
  ]);
  const apply = [...root.querySelectorAll<HTMLButtonElement>('button')].find((item) =>
    item.textContent?.includes('Use for this file')
  )!;
  await vi.waitFor(() => {
    flushSync();
    expect(apply.disabled).toBe(false);
  });
  expect(cancel).not.toHaveBeenCalled();
});

it('can clear a reviewed file back to global settings before starting a batch', async () => {
  const startBatch = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      outputPublicationBlocked: async () => false,
      startBatch,
      cancelColorPreviews: vi.fn().mockResolvedValue(undefined),
      getPreviewDetails: vi.fn().mockResolvedValue({ preview: null })
    }
  });
  const model = new AppController();
  model.files = [
    {
      id: '1',
      name: 'a.iff',
      path: 'E:\\a.iff',
      directory: 'E:\\',
      extension: '.iff',
      size: 12,
      colorInterpretation: 'srgb',
      encodingOverrides: { effort: 3 },
      reviewedSourceIdentity: {
        device: '1',
        inode: '2',
        size: 12,
        modified: '3',
        changed: '4',
        sha256: 'a'.repeat(64)
      }
    }
  ];
  model.sourceReviewId = '1';
  const root = render(SourceReviewHost, { model });
  const clear = [...root.querySelectorAll<HTMLButtonElement>('button')].find((item) =>
    item.textContent?.includes('Use global settings')
  )!;
  flushSync(() => clear.click());
  flushSync(() => [...root.querySelectorAll<HTMLButtonElement>('dialog button')].find((item) => item.textContent?.trim() === 'Clear file settings')!.click());
  await model.start();
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledWith(
    expect.objectContaining({
      colorInterpretations: { '1': null },
      encodingOverrides: { '1': null },
      reviewedSourceIdentities: { '1': null }
    })
  );
});

const exrIdentity: SourceIdentity = {
  device: '1',
  inode: '2',
  size: 12,
  modified: '3',
  changed: '4',
  sha256: 'a'.repeat(64)
};
const exrDiscovery: ExrChannelDiscovery = {
  channels: ['R', 'G', 'B', 'beauty.R', 'beauty.G', 'beauty.B', 'Z'],
  groups: [
    {
      layer: '',
      channels: ['R', 'G', 'B'],
      omittedChannels: ['beauty.R', 'beauty.G', 'beauty.B', 'Z']
    },
    {
      layer: 'beauty',
      channels: ['beauty.R', 'beauty.G', 'beauty.B'],
      omittedChannels: ['R', 'G', 'B', 'Z']
    }
  ],
  sourceIdentity: exrIdentity
};

function exrReview(candidate: Partial<ColorChoicePreview> = {}, discovery = exrDiscovery) {
  const getColorPreviews = vi.fn().mockResolvedValue([
    {
      interpretation: 'require-metadata',
      preview: { dataUrl: 'data:image/png;base64,AA==', width: 1, height: 1 },
      sourceIdentity: exrIdentity,
      exrSelection: { layer: 'beauty' },
      ...candidate
    }
  ]);
  const getExrChannels = vi.fn().mockResolvedValue(discovery);
  const startBatch = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getColorPreviews,
      getExrChannels,
      outputPublicationBlocked: async () => false,
      startBatch,
      cancelColorPreviews: vi.fn().mockResolvedValue(undefined),
      getPreviewDetails: vi.fn().mockResolvedValue({ preview: null })
    }
  });
  const model = new AppController();
  model.settings.exrAssumeSrgb = false;
  model.files = [
    {
      id: '1',
      name: 'layered.exr',
      path: 'E:\\layered.exr',
      directory: 'E:\\',
      extension: '.exr',
      size: 12
    }
  ];
  model.sourceReviewId = '1';
  const root = render(SourceReviewHost, { model });
  const button = (label: string) =>
    [...root.querySelectorAll<HTMLButtonElement>('button')].find((item) =>
      item.textContent?.includes(label)
    )!;
  return { root, model, getExrChannels, getColorPreviews, startBatch, button };
}

async function chooseBeauty(root: HTMLElement): Promise<void> {
  await vi.waitFor(() => {
    flushSync();
    expect(root.querySelector('option[value="beauty"]')).not.toBeNull();
  });
  const layer = [...root.querySelectorAll<HTMLSelectElement>('select')].find(
    (select) => !!select.querySelector('option[value="beauty"]')
  )!;
  flushSync(() => {
    layer.value = 'beauty';
    layer.dispatchEvent(new Event('change', { bubbles: true }));
  });
  const acknowledge = [...root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')].find(
    (input) => input.parentElement?.textContent?.includes('other layers and channels')
  )!;
  flushSync(() => acknowledge.click());
}

it.each(['require-metadata', 'acescg', 'linear-rec2020', 'linear-p3'] as const)(
  'binds an EXR %s choice to verified discovery and preview identities before applying it',
  async (color) => {
    const { root, model, getExrChannels, getColorPreviews, startBatch, button } = exrReview({
      interpretation: color
    });
    await chooseBeauty(root);
    const radio = root.querySelector<HTMLInputElement>(`input[value="${color}"]`)!;
    flushSync(() => radio.dispatchEvent(new Event('change', { bubbles: true })));
    expect(getExrChannels).toHaveBeenCalledExactlyOnceWith('1');
    expect(root.textContent).toContain('R, G, B, Z');
    flushSync(() => button('Inspect and preview').click());
    await vi.waitFor(() => {
      flushSync();
      expect(button('Use for this file').disabled).toBe(false);
    });
    expect(getColorPreviews).toHaveBeenCalledWith(
      expect.objectContaining({ fileId: '1', exrSelection: { layer: 'beauty' } })
    );
    flushSync(() => button('Use for this file').click());
    expect(model.files[0]).toMatchObject({
      exrSelection: { layer: 'beauty' },
      colorInterpretation: color,
      reviewedSourceIdentity: exrIdentity
    });
    expect(model.sourceReviewId).toBe('');
    await model.start();
    expect(model.preflight?.issues[0].reason).toContain('cannot extract a selected EXR layer');
    await model.continueBatch();
    expect(startBatch).not.toHaveBeenCalled();
    expect(model.files[0].reviewedSourceIdentity).toEqual(exrIdentity);
  }
);

it.each([
  ['device', 'different-device'],
  ['inode', 'different-inode'],
  ['size', 13],
  ['modified', 'different-modified'],
  ['changed', 'different-changed'],
  ['sha256', 'b'.repeat(64)]
] as const)(
  'refuses an EXR preview whose %s differs from the channel discovery identity',
  async (field, value) => {
    const { root, model, button, getColorPreviews } = exrReview({
      sourceIdentity: { ...exrIdentity, [field]: value }
    });
    await chooseBeauty(root);
    flushSync(() => button('Inspect and preview').click());
    await vi.waitFor(() => {
      flushSync();
      expect(root.textContent).toContain('source or its channels changed since inspection');
    });
    expect(getColorPreviews).toHaveBeenCalledOnce();
    expect(button('Use for this file').disabled).toBe(true);
    flushSync(() => button('Use for this file').click());
    expect(model.files[0].exrSelection).toBeUndefined();
    expect(model.files[0].reviewedSourceIdentity).toBeUndefined();
    expect(model.sourceReviewId).toBe('1');
  }
);

it.each([
  { exrSelection: { layer: '' } },
  { exrSelection: undefined },
  { sourceIdentity: undefined }
])('refuses an EXR preview without the selected layer and source identity', async (candidate) => {
  const { root, model, button } = exrReview(candidate);
  await chooseBeauty(root);
  flushSync(() => button('Inspect and preview').click());
  await vi.waitFor(() => {
    flushSync();
    expect(root.textContent).toContain('source or its channels changed since inspection');
  });
  expect(button('Use for this file').disabled).toBe(true);
  expect(model.files[0].exrSelection).toBeUndefined();
});

it('refuses an EXR preview when channel discovery has no source identity', async () => {
  const { root, model, button } = exrReview({}, { ...exrDiscovery, sourceIdentity: undefined });
  await chooseBeauty(root);
  flushSync(() => button('Inspect and preview').click());
  await vi.waitFor(() => {
    flushSync();
    expect(root.textContent).toContain('source or its channels changed since inspection');
  });
  expect(button('Use for this file').disabled).toBe(true);
  expect(model.files[0].exrSelection).toBeUndefined();
});

it('starts IFF color previews when the review opens and cancels them when closed', async () => {
  const preview = vi.fn().mockReturnValue(new Promise(() => {}));
  const cancel = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getColorPreviews: preview,
      cancelColorPreviews: cancel,
      getPreviewDetails: vi.fn().mockResolvedValue({ preview: null })
    }
  });
  const model = new AppController();
  model.files = [
    { id: 'auto', name: 'a.iff', path: 'E:\\a.iff', directory: 'E:\\', extension: '.iff', size: 12 }
  ];
  model.sourceReviewId = 'auto';
  render(SourceReviewHost, { model });
  await vi.waitFor(() => expect(preview).toHaveBeenCalledOnce());
  expect(window.desktop.getPreviewDetails).not.toHaveBeenCalled();
  flushSync(() => {
    model.sourceReviewId = '';
  });
  await vi.waitFor(() => expect(cancel).toHaveBeenCalledWith('auto'));
});
