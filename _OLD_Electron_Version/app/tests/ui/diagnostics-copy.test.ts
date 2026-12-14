import { afterEach, expect, it, vi } from 'vitest';
import { flushSync, tick } from 'svelte';
import ConversionLog from '../../src/renderer/src/components/ConversionLog.svelte';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { cleanup, render } from './helpers';

afterEach(async () => {
  await cleanup();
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
  expect(root.querySelector('[role="status"]')?.textContent).toContain('Short log copied');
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
  expect(root.querySelector('[role="status"]')?.textContent).toContain('Clipboard unavailable');
});

it('clears result rows from the log without erasing conversion state', () => {
  const model = new AppController();
  model.logs = [{ id: 1, level: 'success', message: 'Converted' }];
  model.results = {
    one: { name: 'image.png', status: 'success', inputBytes: 100, outputBytes: 20 }
  };
  const root = render(ConversionLog, { model });
  expect(root.textContent).toContain('image.png');
  const clear = [...root.querySelectorAll('button')].find(
    (button) => button.textContent?.trim() === 'Clear log'
  )!;
  flushSync(() => clear.click());
  expect(root.textContent).not.toContain('image.png');
  expect(model.results.one.name).toBe('image.png');
  flushSync(() => {
    model.results = {
      ...model.results,
      two: { name: 'new.png', status: 'success', inputBytes: 20, outputBytes: 10 }
    };
  });
  expect(root.textContent).toContain('new.png');
  expect(root.textContent).not.toContain('image.png');
});
