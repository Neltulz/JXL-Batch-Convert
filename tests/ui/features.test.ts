import { afterEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import EncodingSettings from '../../src/renderer/src/components/EncodingSettings.svelte';
import OutputSettings from '../../src/renderer/src/components/OutputSettings.svelte';
import FileQueue from '../../src/renderer/src/components/FileQueue.svelte';
import ConversionLog from '../../src/renderer/src/components/ConversionLog.svelte';
import AboutDialog from '../../src/renderer/src/components/AboutDialog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { applyPreset, defaultSettings } from '../../src/shared/settings';
import { cleanup, clickDialogButton, installPopoverStub, render } from './helpers';

afterEach(async () => {
  await cleanup();
  vi.restoreAllMocks();
  Reflect.deleteProperty(window, 'desktop');
});

it('requires a confirmed output folder and resolves selected inputs by catalog ID', async () => {
  const authorizeOutputDirectory = vi.fn().mockResolvedValueOnce(null).mockResolvedValueOnce('C:\\typed');
  const authorizeSelectedInputDirectory = vi.fn().mockResolvedValue('C:\\input');
  Object.defineProperty(window, 'desktop', { configurable: true, value: { authorizeOutputDirectory, authorizeSelectedInputDirectory } });
  const model = new AppController();
  vi.spyOn(model, 'updateSettings').mockImplementation((settings) => { model.settings = settings; });
  model.settings.outputDir = 'C:\\typed';
  await model.authorizeTypedOutput();
  expect(authorizeOutputDirectory).toHaveBeenCalledWith('C:\\typed');
  expect(model.settings.outputDir).toBe('C:\\typed');
  await model.authorizeTypedOutput();
  model.files = [{ id: 'file-id', path: 'C:\\input\\image.png', directory: 'C:\\input', name: 'image.png', extension: '.png', size: 1 }];
  model.selectedId = 'file-id';
  await model.setOutputToSelected();
  expect(authorizeSelectedInputDirectory).toHaveBeenCalledWith('file-id');
  expect(model.settings.outputDir).toBe('C:\\input');
});
function inputFor(root: HTMLElement, label: string): HTMLInputElement {
  const named = [...root.querySelectorAll<HTMLInputElement>('input[aria-label]')].find(
    (input) => input.getAttribute('aria-label') === label
  );
  if (named) return named;
  const id = [...root.querySelectorAll('label')].find(
    (node) => node.textContent === label
  )!.htmlFor;
  return root.querySelector(`[id="${id}"]`)!;
}
function selectEncodingTab(root: HTMLElement, label: string): void {
  const tab = [...root.querySelectorAll<HTMLElement>('[role="tab"]')].find(
    (element) => element.textContent?.trim() === label
  )!;
  flushSync(() => tab.click());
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
  selectEncodingTab(explicit, 'Advanced Encoding');
  const jpeg = [...explicit.querySelectorAll('select')].find((select) =>
    [...select.options].some((option) => option.value === 'transcode')
  )!;
  expect(jpeg.value).toBe('encode');
  expect(jpeg.querySelector<HTMLOptionElement>('option[value="transcode"]')!.disabled).toBe(true);
  expect(jpeg.querySelector<HTMLOptionElement>('option[value="fallback"]')!.disabled).toBe(true);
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
  selectEncodingTab(root, 'Advanced Encoding');
  const checkbox = (text: string): HTMLInputElement =>
    [...root.querySelectorAll('label')]
      .find((label) => label.textContent?.trim() === text)!
      .querySelector('input')!;
  expect(checkbox('Photon noise synthesis').disabled).toBe(true);
  flushSync(() => checkbox('Progressive rendering').click());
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
it('disables pixel-only controls only when every queued file is losslessly transcoded JPEG', () => {
  const settings = { ...defaultSettings(), forceVardct: false, outputBitDepth: 'auto' as const };
  const jpeg = {
    id: '1',
    path: 'C:/a.jpg',
    name: 'a.jpg',
    directory: 'C:/',
    extension: '.jpg',
    size: 1
  };
  const png = { ...jpeg, id: '2', path: 'C:/b.png', name: 'b.png', extension: '.png' };
  const only = render(EncodingSettings, {
    settings,
    files: [jpeg],
    disabled: false,
    onchange: vi.fn()
  });
  expect(inputFor(only, 'Distance').disabled).toBe(true);
  selectEncodingTab(only, 'Advanced Encoding');
  expect(inputFor(only, 'Alpha distance (0–25)').disabled).toBe(true);
  const mixed = render(EncodingSettings, {
    settings,
    files: [jpeg, png],
    disabled: false,
    onchange: vi.fn()
  });
  selectEncodingTab(mixed, 'Quality');
  expect(inputFor(mixed, 'Distance').disabled).toBe(false);
  selectEncodingTab(mixed, 'Advanced Encoding');
  expect(inputFor(mixed, 'Alpha distance (0–25)').disabled).toBe(false);
});
it('updates output controls and routes directory actions to the existing model', () => {
  const model = new AppController();
  model.ready = true;
  const update = vi.spyOn(model, 'updateSettings').mockImplementation((settings) => {
    model.settings = settings;
  });
  const browse = vi.spyOn(model, 'selectOutput').mockResolvedValue();
  const typed = vi.spyOn(model, 'authorizeTypedOutput').mockResolvedValue();
  const selected = vi.spyOn(model, 'setOutputToSelected').mockImplementation(async () => {});
  const root = render(OutputSettings, { model });
  flushSync(() =>
    root.querySelector<HTMLButtonElement>('#output-settings-output-folder-tab')!.click()
  );
  const folder = inputFor(root, 'Subfolder name');
  flushSync(() => {
    folder.value = 'converted';
    folder.dispatchEvent(new Event('input', { bubbles: true }));
    folder.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(update).toHaveBeenLastCalledWith(expect.objectContaining({ subfolder: 'converted' }));
  const output = root.querySelector('select')!;
  flushSync(() => {
    output.value = 'specific';
    output.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(inputFor(root, 'Directory').readOnly).toBe(false);
  const buttons = root.querySelectorAll<HTMLButtonElement>('.directory button');
  flushSync(() => {
    buttons[0].click();
    buttons[1].click();
    buttons[2].click();
  });
  expect(browse).toHaveBeenCalledOnce();
  expect(typed).toHaveBeenCalledOnce();
  expect(selected).toHaveBeenCalledOnce();
  flushSync(() => {
    output.value = 'subfolder';
    output.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(inputFor(root, 'Output folder')).not.toBeNull();
  expect(inputFor(root, 'Subfolder name')).not.toBeNull();
  flushSync(() => {
    output.value = 'original';
    output.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(inputFor(root, 'Output folder')).not.toBeNull();
  flushSync(() => {
    output.value = 'subfolder';
    output.dispatchEvent(new Event('change', { bubbles: true }));
  });
  expect(inputFor(root, 'Output folder')).not.toBeNull();
  expect(inputFor(root, 'Subfolder name')).not.toBeNull();
  flushSync(() => {
    model.running = true;
  });
  expect(root.querySelector('fieldset')!.disabled).toBe(true);
});
it('keeps the folder selector when changing modes through the dropdown', async () => {
  const restore = installPopoverStub();
  const model = new AppController();
  model.ready = true;
  vi.spyOn(model, 'updateSettings').mockImplementation((settings) => {
    model.settings = settings;
  });
  const root = render(OutputSettings, { model });
  flushSync(() =>
    root.querySelector<HTMLButtonElement>('#output-settings-output-folder-tab')!.click()
  );
  for (const name of ['Input file folder', 'Subfolder beside each input']) {
    const select = inputFor(root, 'Output folder');
    flushSync(() => select.click());
    const option = [...root.querySelectorAll<HTMLButtonElement>('[role="option"]')].find(
      (item) => item.textContent?.trim() === name
    )!;
    expect(option).toBeDefined();
    flushSync(() => option.click());
    expect(inputFor(root, 'Output folder')).not.toBeNull();
    expect(root.querySelector('.output-folder .field-container')?.hasAttribute('hidden')).toBe(
      false
    );
    expect(inputFor(root, 'Subfolder name').closest('.folder')?.hasAttribute('hidden')).toBe(
      name !== 'Subfolder beside each input'
    );
  }
  expect(inputFor(root, 'Subfolder name')).not.toBeNull();
  await cleanup();
  restore();
});
it('resets output and original settings without changing encoding preferences', () => {
  const model = new AppController();
  model.ready = true;
  model.settings = {
    ...model.settings,
    distance: 2,
    outputPrefix: 'test',
    originalAction: 'delete',
    protectedOriginalAction: 'keep'
  };
  const update = vi.spyOn(model, 'updateSettings').mockImplementation(() => {});
  const root = render(OutputSettings, { model });
  const reset = [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === "Reset this page's settings"
  )!;
  flushSync(() => reset.click());
  const confirm = [...root.querySelectorAll<HTMLButtonElement>('dialog button')].find(
    (button) => button.textContent?.trim() === 'Reset settings'
  )!;
  flushSync(() => confirm.click());
  expect(update).toHaveBeenCalledWith(
    expect.objectContaining({
      distance: 2,
      outputPrefix: '',
      originalAction: 'delete',
      protectedOriginalAction: 'keep'
    })
  );
  flushSync(() => {
    model.running = true;
  });
  expect(reset.disabled).toBe(true);
});
it('previews JPEG transcoding accurately for the selected JPEG', () => {
  const model = new AppController();
  model.ready = true;
  model.settings.forceVardct = false;
  model.files = [
    { id: '1', path: 'C:/a.jpg', name: 'a.jpg', directory: 'C:/', extension: '.jpg', size: 1 }
  ];
  model.selectedId = '1';
  const root = render(OutputSettings, { model });
  expect(root.textContent).toContain('[JPEG transcode e7]');
  expect(root.textContent?.replace(/\s+/g, ' ')).toContain(
    'JPEG fallback may change the final name'
  );
});
it('hides the IFF color suffix when encoding suffixes are disabled', () => {
  const model = new AppController();
  model.ready = true;
  model.settings.iffColor = 'linear-srgb';
  model.settings.appendNames = false;
  model.files = [
    {
      id: '1',
      path: 'C:\\image.iff',
      name: 'image.iff',
      directory: 'C:\\',
      extension: '.iff',
      size: 1
    }
  ];
  model.selectedId = '1';
  const root = render(OutputSettings, { model });
  expect(root.textContent).toContain('image.jxl');
  expect(root.textContent).not.toContain('[LsRGB]');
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
  expect(model.files).toHaveLength(1);
  clickDialogButton(root, 'Cancel');
  expect(model.selectedId).toBe('one');
  expect(model.statuses).toEqual({ one: 'success' });
  flushSync(() => remove.click());
  clickDialogButton(root, 'Remove file');
  expect(model.files).toHaveLength(0);
  expect(model.statuses).toEqual({});
  expect(model.selectedId).toBe('');
  expect(root.textContent).toContain('Drop images here');
});
it.each([
  ['Clear queue', 'Clear queue', 'clearFiles'],
  ['Load queue…', 'Load queue…', 'loadQueue'],
  ['Remove selected', 'Remove selected', 'removeSelected']
] as const)('requires confirmation before %s changes an existing queue', (label, confirm, method) => {
  const model = new AppController();
  model.files = ['a', 'b'].map((id) => ({
    id, name: id + '.png', path: 'E:\\' + id + '.png', directory: 'E:\\', extension: '.png', size: 1
  }));
  model.selectedId = 'a';
  const action = vi.spyOn(model, method).mockResolvedValue(undefined);
  const root = render(FileQueue, { model });
  const button = root.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!;
  flushSync(() => button.click());
  clickDialogButton(root, 'Cancel');
  expect(action).not.toHaveBeenCalled();
  expect(model.files.map((file) => file.id)).toEqual(['a', 'b']);
  flushSync(() => button.click());
  expect(action).not.toHaveBeenCalled();
  clickDialogButton(root, confirm);
  expect(action).toHaveBeenCalledOnce();
  if (method === 'removeSelected') expect(action).toHaveBeenCalledWith();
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
    expect(model.logs).toHaveLength(1);
    clickDialogButton(root, 'Clear log');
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
    onclose: close,
    onopen: vi.fn()
  });
  expect(root.querySelector('dialog')!.open).toBe(true);
  expect(root.querySelector('h2')!.textContent).toBe('JXL Batch Convert v9.8.7');
  const button = [...root.querySelectorAll('button')].find(
    (node) => node.textContent?.trim() === 'Close'
  )!;
  flushSync(() => button.click());
  expect(close).toHaveBeenCalledOnce();
});
