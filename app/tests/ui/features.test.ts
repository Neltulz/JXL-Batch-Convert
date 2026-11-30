import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import OutputSettings from '../../src/renderer/src/components/OutputSettings.svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import ConversionLog from '../../src/renderer/src/components/ConversionLog.svelte';
import AboutDialog from '../../src/renderer/src/components/AboutDialog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { applyPreset, defaultSettings } from '../../src/shared/settings';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
  vi.restoreAllMocks();
});
function inputFor(root: HTMLElement, label: string): HTMLInputElement {
  const id = [...root.querySelectorAll('label')].find(
    (node) => node.textContent === label
  )!.htmlFor;
  return root.querySelector(`[id="${id}"]`)!;
}
it('changes output bit depth separately from presets and disables incompatible JPEG controls', () => {
  const settings = defaultSettings();
  const change = vi.fn();
  const root = render(EncodingSettings, { settings, disabled: false, onchange: change });
  const depth = [...root.querySelectorAll('select')].find((select) =>
    [...select.options].some((option) => option.value === 'auto')
  )!;
  expect([...depth.options].map((option) => option.value)).toEqual(['auto', '8', '10', '12', '16']);
  expect(depth.value).toBe('auto');
  flushSync(() => {
    depth.value = '10';
    depth.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(change).toHaveBeenLastCalledWith({ ...settings, outputBitDepth: 10 });
  const explicit = render(EncodingSettings, {
    settings: { ...settings, outputBitDepth: 10, forceVardct: false },
    disabled: false,
    onchange: change
  });
  const boxes = explicit.querySelectorAll<HTMLInputElement>('input[type="checkbox"]');
  expect(boxes[0].checked).toBe(true);
  expect(boxes[0].disabled).toBe(true);
  expect(boxes[1].disabled).toBe(true);
});
it('keeps encoding changes and preset application behind the existing callback', () => {
  const settings = applyPreset(defaultSettings(), 'lossless');
  const change = vi.fn();
  const root = render(EncodingSettings, { settings, disabled: false, onchange: change });
  const effort = inputFor(root, 'Effort');
  flushSync(() => {
    effort.value = '9';
    effort.dispatchEvent(new Event('input', { bubbles: true }));
  });
  expect(change).not.toHaveBeenCalled();
  flushSync(() => effort.dispatchEvent(new Event('change', { bubbles: true })));
  expect(change).toHaveBeenLastCalledWith({ ...settings, effort: 9, preset: 'custom' });
  expect(settings.effort).toBe(7);
  const preset = root.querySelector('select')!;
  expect([...preset.options].some((option) => option.value.startsWith('hdr-'))).toBe(false);
  flushSync(() => {
    preset.value = 'middle';
    preset.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(change).toHaveBeenLastCalledWith(applyPreset(settings, 'middle'));
  const checkboxes = root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]');
  expect(checkboxes[1].disabled).toBe(true);
  expect(checkboxes[3].disabled).toBe(true);
  flushSync(() => checkboxes[2].click());
  expect(change).toHaveBeenLastCalledWith({ ...settings, progressive: true, preset: 'custom' });
});
it('keeps settings controls disabled through the existing fieldset during conversion', () => {
  const root = render(EncodingSettings, {
    settings: defaultSettings(),
    disabled: true,
    onchange: vi.fn()
  });
  expect(root.querySelector('fieldset')!.disabled).toBe(true);
  expect(root.querySelector('select')!.disabled).toBe(true);
});
it('updates output controls and routes directory actions to the existing model', () => {
  const model = new AppController();
  model.ready = true;
  const update = vi.spyOn(model, 'updateSettings').mockImplementation((settings) => {
    model.settings = settings;
  });
  const browse = vi.spyOn(model, 'selectOutput').mockResolvedValue();
  const selected = vi.spyOn(model, 'setOutputToSelected').mockImplementation(() => {});
  const root = render(OutputSettings, { model });
  const folder = inputFor(root, 'Subfolder name');
  flushSync(() => {
    folder.value = 'converted';
    folder.dispatchEvent(new Event('input', { bubbles: true }));
    folder.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ subfolder: 'converted' }));
  const output = root.querySelectorAll('select')[1];
  flushSync(() => {
    output.value = 'specific';
    output.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(inputFor(root, 'Directory').readOnly).toBe(true);
  const buttons = root.querySelectorAll<HTMLButtonElement>('.directory button');
  flushSync(() => {
    buttons[0].click();
    buttons[1].click();
  });
  expect(browse).toHaveBeenCalledOnce();
  expect(selected).toHaveBeenCalledOnce();
  flushSync(() => {
    model.running = true;
  });
  expect(root.querySelector('fieldset')!.disabled).toBe(true);
});
it('removes individual queued files with the shared icon button and blocks removal while running', () => {
  const model = new AppController();
  model.files = [
    {
      id: 'one',
      name: 'photo.avif',
      path: 'E:\\photo.avif',
      directory: 'E:\\',
      extension: '.avif',
      size: 100
    }
  ];
  model.selectedId = 'one';
  model.statuses = { one: 'success' };
  const root = render(FileQueue, { model });
  const remove = root.querySelector<HTMLButtonElement>(
    '[aria-label="Remove photo.avif from queue"]'
  )!;
  flushSync(() => {
    model.running = true;
    remove.click();
  });
  expect(model.files).toHaveLength(1);
  flushSync(() => {
    model.running = false;
  });
  flushSync(() => remove.click());
  expect(model.files).toHaveLength(0);
  expect(model.statuses).toEqual({});
  expect(model.selectedId).toBe('');
  expect(root.textContent).toContain('Drop your images here');
});
it.each([false, true])(
  'clears log entries and the completed/stopped batch summary (cancelled=%s)',
  (cancelled) => {
    const model = new AppController();
    model.logs = [{ id: 1, level: 'success', message: 'Converted photo' }];
    model.summary = {
      cancelled,
      succeeded: 1,
      failed: 0,
      skipped: 0,
      inputBytes: 200,
      outputBytes: 100,
      elapsedMs: 1000
    };
    const root = render(ConversionLog, { model });
    expect(root.querySelector('.summary')).not.toBeNull();
    flushSync(() => root.querySelector('button')!.click());
    expect(model.logs).toEqual([]);
    expect(model.summary).toBeNull();
    expect(root.querySelector('.summary')).toBeNull();
    expect(root.textContent).toContain('Conversion results and encoder messages will appear here.');
  }
);
it('composes the About dialog with package-provided title/version and its existing close callback', () => {
  const close = vi.fn();
  const root = render(AboutDialog, {
    info: { title: 'JXL Batch Convert', version: '9.8.7', settingsPath: '', encoderExists: true },
    onclose: close
  });
  expect(root.querySelector('dialog')!.open).toBe(true);
  expect(root.querySelector('h2')!.textContent).toBe('JXL Batch Convert v9.8.7');
  const button = [...root.querySelectorAll('button')].find(
    (node) => node.textContent?.trim() === 'Close'
  )!;
  flushSync(() => button.click());
  expect(close).toHaveBeenCalledOnce();
});
