import { afterEach, expect, it, vi } from 'vitest';
import { flushSync, tick } from 'svelte';
import ConversionLog from '../../src/renderer/src/components/ConversionLog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, clickDialogButton, render } from './helpers';
import { get } from 'svelte/store';
import { toasts } from '../../src/renderer/src/lib/toasts';

afterEach(async () => {
  await cleanup();
  toasts.clear();
  Reflect.deleteProperty(window, 'desktop');
});

it('copies a short log or verbose report only after the corresponding user action', async () => {
  const copyDiagnostics = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { copyDiagnostics } });
  const model = new AppController();
  model.logs = [
    { id: 1, level: 'error', message: 'Batch: checkpoint failed' },
    { id: 2, level: 'success', message: 'Converted' }
  ];
  const root = render(ConversionLog, { model });
  expect(copyDiagnostics).not.toHaveBeenCalled();
  const button = (label: string) =>
    [...root.querySelectorAll<HTMLButtonElement>('button')].find(
      (node) => node.textContent?.trim() === label
    )!;
  flushSync(() => button('Copy short log').click());
  await Promise.resolve();
  await tick();
  expect(copyDiagnostics).toHaveBeenCalledWith({
    kind: 'short',
    issuesOnly: true,
    entries: [{ level: 'error', message: 'Batch: checkpoint failed' }]
  });
  expect(get(toasts).visible.some((toast) => toast.message === 'Short log copied.')).toBe(true);
  flushSync(() => button('Copy diagnostics').click());
  await Promise.resolve();
  await tick();
  expect(copyDiagnostics).toHaveBeenLastCalledWith(expect.objectContaining({ kind: 'verbose' }));
  const checkbox = root.querySelector<HTMLInputElement>('input[type="checkbox"]')!;
  expect(checkbox.checked).toBe(true);
  flushSync(() => checkbox.click());
  flushSync(() => button('Copy short log').click());
  await tick();
  expect(copyDiagnostics).toHaveBeenLastCalledWith(
    expect.objectContaining({
      issuesOnly: false,
      entries: expect.arrayContaining([expect.objectContaining({ level: 'success' })])
    })
  );
});

it('reports clipboard failures', async () => {
  Object.defineProperty(window, 'desktop', {
    configurable: true,
    value: { copyDiagnostics: vi.fn().mockRejectedValue(new Error('Clipboard unavailable')) }
  });
  const root = render(ConversionLog, { model: new AppController() });
  const button = [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (node) => node.textContent?.trim() === 'Copy diagnostics'
  )!;
  flushSync(() => button.click());
  await Promise.resolve();
  await tick();
  expect(get(toasts).visible.some((toast) => toast.message.includes('Clipboard unavailable') && toast.tone === 'error')).toBe(true);
});

it('includes an unlogged queue review in diagnostics and avoids duplicating a logged outcome', async () => {
  const copyDiagnostics = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { copyDiagnostics } });
  const model = new AppController();
  model.files = [{ id: 'one', name: 'photo.png', path: 'C:\\in\\photo.png', directory: 'C:\\in', extension: '.png', size: 1 }];
  model.statuses = { one: 'needs-review' };
  model.results = { one: { name: 'photo.png', status: 'needs-review', message: 'No completed conversion was recorded. You can retry this file.', outputPath: 'C:\\out\\photo.jxl' } };
  const root = render(ConversionLog, { model });
  const button = [...root.querySelectorAll<HTMLButtonElement>('button')].find((node) => node.textContent?.trim() === 'Copy diagnostics')!;
  flushSync(() => button.click());
  await tick();
  expect(copyDiagnostics).toHaveBeenLastCalledWith(expect.objectContaining({ entries: [{ level: 'needs-review', message: 'photo.png: No completed conversion was recorded. You can retry this file.\nSource: C:\\in\\photo.png\nOutput: C:\\out\\photo.jxl' }] }));
  flushSync(() => { model.logs = [{ id: 1, level: 'needs-review', fileResultId: 'one', message: 'photo.png: No completed conversion was recorded. You can retry this file.\nSource: C:\\in\\photo.png' }]; });
  flushSync(() => button.click());
  await tick();
  expect(copyDiagnostics.mock.calls.at(-1)?.[0].entries).toHaveLength(1);
  flushSync(() => { model.logs = []; model.files = []; });
  flushSync(() => button.click());
  await tick();
  expect(copyDiagnostics).toHaveBeenLastCalledWith(expect.objectContaining({ entries: [{ level: 'needs-review', message: 'photo.png: No completed conversion was recorded. You can retry this file.\nOutput: C:\\out\\photo.jxl' }] }));
});

it('retains a review in copied diagnostics after a large batch trims its log event', async () => {
  const copyDiagnostics = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { copyDiagnostics } });
  const model = new AppController();
  model.files = [{ id: 'review', name: 'review.jpg', path: 'C:\\in\\review.jpg', directory: 'C:\\in', extension: '.jpg', size: 1 }];
  model.handleConversion({ type: 'file', fileId: 'review', name: 'review.jpg', status: 'needs-review',
    message: 'Output publication needs review. Original kept.', outputPath: 'C:\\out\\review.jxl', reviewIssue: 'output-uncertain' });
  for (let index = 0; index < 1300; index++)
    model.handleConversion({ type: 'file', fileId: `done-${index}`, name: `done-${index}.jpg`, status: 'success', message: 'Converted.' });
  expect(model.logs.some((entry) => entry.fileResultId === 'review')).toBe(false);
  const root = render(ConversionLog, { model });
  const button = [...root.querySelectorAll<HTMLButtonElement>('button')].find((node) => node.textContent?.trim() === 'Copy diagnostics')!;
  flushSync(() => button.click());
  await tick();
  expect(copyDiagnostics).toHaveBeenLastCalledWith(expect.objectContaining({ entries: [{ level: 'needs-review',
    message: 'review.jpg: Output publication needs review. Original kept.\nSource: C:\\in\\review.jpg\nOutput: C:\\out\\review.jxl' }] }));
});

it('clears result rows from the log without erasing conversion state', () => {
  const model = new AppController();
  model.logs = [{ id: 1, level: 'success', message: 'Converted' }];
  model.results = {
    one: { name: 'image.png', status: 'success', inputBytes: 100, outputBytes: 20 }
  };
  const root = render(ConversionLog, { model });
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Expand Successfully converted"]')!.click());
  expect(root.textContent).toContain('image.png');
  const clear = [...root.querySelectorAll('button')].find(
    (button) => button.textContent?.trim() === 'Clear log'
  )!;
  flushSync(() => clear.click());
  clickDialogButton(root, 'Cancel');
  expect(model.logs).toHaveLength(1);
  expect(root.textContent).toContain('image.png');
  flushSync(() => clear.click());
  clickDialogButton(root, 'Clear log');
  expect(root.textContent).not.toContain('image.png');
  expect(model.results.one.name).toBe('image.png');
  flushSync(() => {
    model.results = {
      ...model.results,
      two: { name: 'new.png', status: 'success', inputBytes: 20, outputBytes: 10 }
    };
  });
  flushSync(() => root.querySelector<HTMLButtonElement>('[aria-label="Expand Successfully converted"]')!.click());
  expect(root.textContent).toContain('new.png');
  expect(root.textContent).not.toContain('image.png');
});
