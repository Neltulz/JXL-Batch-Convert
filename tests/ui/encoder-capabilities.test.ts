import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { defaultSettings } from '../../src/shared/settings';
import type { EncoderCapabilityInfo } from '../../src/shared/types';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  Reflect.deleteProperty(window, 'desktop');
});

function inputFor(root: HTMLElement, label: string): HTMLInputElement {
  const named = [...root.querySelectorAll<HTMLInputElement>('input[aria-label]')].find(
    (input) => input.getAttribute('aria-label') === label
  );
  if (named) return named;
  const fieldLabel = [...root.querySelectorAll('label')].find(
    (node) => node.textContent === label
  )!;
  return fieldLabel.querySelector('input') ?? root.querySelector(`[id="${fieldLabel.htmlFor}"]`)!;
}

function selectAdvanced(root: HTMLElement): void {
  const tab = [...root.querySelectorAll<HTMLElement>('[role="tab"]')].find(
    (element) => element.textContent?.trim() === 'Advanced Encoding'
  )!;
  flushSync(() => tab.click());
}

it('disables only unsupported advanced options and permits resetting incompatible saved values', () => {
  const settings = {
    ...defaultSettings('old.exe'),
    fasterDecoding: 2,
    alphaDistance: 1,
    progressive: true,
    groupOrder: 'center' as const,
    buffering: 'streaming' as const
  };
  const onchange = vi.fn();
  const root = render(EncodingSettings, {
    settings,
    disabled: false,
    onchange,
    capabilities: {
      encoderPath: 'old.exe',
      supportedOptions: ['--effort', '--distance', '--keep_invisible']
    }
  });
  expect(inputFor(root, 'Effort').disabled).toBe(false);
  expect(inputFor(root, 'Distance').disabled).toBe(false);
  selectAdvanced(root);
  expect(inputFor(root, 'Faster decoding (0–4)').disabled).toBe(true);
  expect(inputFor(root, 'Alpha distance (0–25)').disabled).toBe(true);
  expect(inputFor(root, 'Encoder input buffering').disabled).toBe(true);
  expect(inputFor(root, 'Progressive rendering').disabled).toBe(true);
  const order = [...root.querySelectorAll('select')].find((select) => select.value === 'center')!;
  expect(order.disabled).toBe(true);
  const reset = [...root.querySelectorAll('button')].find(
    (button) => button.textContent?.trim() === 'Reset unsupported options'
  )!;
  flushSync(() => reset.click());
  expect(onchange).not.toHaveBeenCalled();
  const confirm = [...root.querySelectorAll<HTMLButtonElement>('dialog button')].find(
    (button) => button.textContent?.trim() === 'Reset options'
  )!;
  expect(confirm.classList.contains('variant-danger')).toBe(true);
  flushSync(() => confirm.click());
  expect(onchange).toHaveBeenCalledWith(
    expect.objectContaining({
      fasterDecoding: 0,
      alphaDistance: 0,
      groupOrder: 'auto',
      buffering: 'auto',
      keepInvisible: true,
      progressive: false
    })
  );
});

it('shows discovery failures without treating unknown capabilities as unsupported', () => {
  const root = render(EncodingSettings, {
    settings: defaultSettings('missing.exe'),
    disabled: false,
    onchange: vi.fn(),
    capabilityError: 'Executable could not be opened.'
  });
  expect(root.querySelector('[role="alert"]')?.textContent).toContain(
    'Executable could not be opened.'
  );
  selectAdvanced(root);
  expect(inputFor(root, 'Faster decoding (0–4)').disabled).toBe(false);
});

it('passes advanced PNG settings and explicit precision through the normal batch start', async () => {
  const model = new AppController();
  model.files = [{ id: 'png', path: 'in.png', name: 'in.png', directory: '', extension: '.png', size: 1 }];
  const settings = {
    ...defaultSettings(),
    progressive: true,
    groupOrder: 'center' as const,
    fasterDecoding: 2,
    alphaDistance: 1,
    keepInvisible: false,
    buffering: 'streaming' as const,
    outputBitDepth: 12 as const
  };
  model.settings = settings;
  const startBatch = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { outputPublicationBlocked: async () => false, startBatch } });
  await model.start();
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledWith(expect.objectContaining({ fileIds: ['png'], settings }));
});

it.each([
  [['none'], true],
  [['none', 'none'], true],
  [['none', 'present'], false],
  [['none', undefined], false],
  [[], false]
] as const)('enables alpha options for mixed or unknown input %s', (channels, disabled) => {
  const files = channels.map((alphaChannel, index) => ({
    id: String(index),
    name: `${index}.png`,
    path: `${index}.png`,
    directory: '',
    extension: '.png',
    size: 1,
    alphaChannel
  }));
  const root = render(EncodingSettings, {
    settings: defaultSettings(),
    disabled: false,
    onchange: vi.fn(),
    files
  });
  selectAdvanced(root);
  expect(inputFor(root, 'Alpha distance (0–25)').disabled).toBe(disabled);
  const alpha = [...root.querySelectorAll('input[type="checkbox"]')].find((element) =>
    element.closest('label')?.textContent?.includes('Preserve RGB beneath fully transparent pixels')
  ) as HTMLInputElement;
  expect(alpha.disabled).toBe(disabled);
});

it('ignores a stale capability response after selecting a different encoder', async () => {
  const model = new AppController();
  model.settings = defaultSettings('old.exe');
  let oldResponse!: (info: EncoderCapabilityInfo) => void;
  const getEncoderCapabilities = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<EncoderCapabilityInfo>((resolve) => {
          oldResponse = resolve;
        })
    )
    .mockResolvedValueOnce({ encoderPath: 'new.exe', supportedOptions: ['--buffering'] });
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: { getEncoderCapabilities }
  });
  const old = model.refreshEncoderCapabilities();
  await Promise.resolve();
  model.settings = defaultSettings('new.exe');
  await model.refreshEncoderCapabilities();
  oldResponse({ encoderPath: 'old.exe', supportedOptions: [] });
  await old;
  expect(model.encoderCapabilities).toEqual({
    encoderPath: 'new.exe',
    supportedOptions: ['--buffering']
  });
  expect(model.checkingEncoderCapabilities).toBe(false);
});

it('records asynchronous discovery failure for display', async () => {
  const model = new AppController();
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: {
      getEncoderCapabilities: vi.fn().mockRejectedValue(new Error('Help probe timed out.'))
    }
  });
  await model.refreshEncoderCapabilities();
  expect(model.encoderCapabilities).toBeNull();
  expect(model.encoderCapabilityError).toBe('Help probe timed out.');
  expect(model.checkingEncoderCapabilities).toBe(false);
});

it('shows the native reauthorization request for a custom encoder', async () => {
  const model = new AppController();
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    getEncoderCapabilities: vi.fn().mockRejectedValue('Select the custom encoder again to authorize it for this session.')
  }});
  await model.refreshEncoderCapabilities();
  expect(model.encoderCapabilities).toBeNull();
  expect(model.encoderCapabilityError).toContain('authorize it for this session');
});

it('restores only the bundled encoder and verifies the saved choice', async () => {
  const model = new AppController();
  model.settings = { ...defaultSettings('old.exe'), effort: 9, outputDir: 'photos' };
  model.info = { title: 'JXL', version: '1', settingsPath: '', encoderExists: false, bundledEncoderPath: 'bundled.exe' };
  const saveSettings = vi.fn().mockResolvedValue(undefined);
  const getEncoderCapabilities = vi.fn().mockResolvedValue({ encoderPath: 'bundled.exe', supportedOptions: [] });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    saveSettings, getEncoderCapabilities,
    bootstrap: vi.fn().mockResolvedValue({ info: { ...model.info, encoderExists: true } })
  }});
  await model.useBundledEncoder();
  expect(saveSettings).toHaveBeenCalledWith(expect.objectContaining({ cjxlPath: 'bundled.exe', effort: 9, outputDir: 'photos' }));
  expect(model.info.encoderExists).toBe(true);
  expect(getEncoderCapabilities).toHaveBeenCalled();
});

it('keeps the warning when saving the bundled choice fails', async () => {
  const model = new AppController();
  model.settings = defaultSettings('old.exe');
  model.info = { title: 'JXL', version: '1', settingsPath: '', encoderExists: false, bundledEncoderPath: 'bundled.exe' };
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    saveSettings: vi.fn().mockRejectedValue(new Error('Save failed')),
    getEncoderCapabilities: vi.fn().mockRejectedValue('Not authorized'),
    bootstrap: vi.fn().mockResolvedValue({ info: model.info })
  }});
  await model.useBundledEncoder();
  expect(model.info.encoderExists).toBe(false);
  expect(model.error).toBe('Save failed');
});
