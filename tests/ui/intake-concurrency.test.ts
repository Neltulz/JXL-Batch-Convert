import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import type { IntakeResult } from '../../src/shared/types';

afterEach(() => Reflect.deleteProperty(window, 'desktop'));

it('waits for intake to finish before accepting another intake or starting a batch', async () => {
  let finish!: (result: IntakeResult) => void;
  const selectFiles = vi.fn(() => new Promise<IntakeResult>((resolve) => { finish = resolve; }));
  const selectFolder = vi.fn();
  const startBatch = vi.fn();
  Object.defineProperty(window, 'desktop', { configurable: true, value: { selectFiles, selectFolder, outputPublicationBlocked: async () => false, startBatch } });
  const model = new AppController();
  model.files = [{ id: 'existing', path: 'C:\\existing.png', name: 'existing.png', directory: 'C:\\', extension: '.png', size: 1 }];

  const intake = model.addFiles();
  await model.addFolder();
  await model.start();
  await model.continueBatch();
  expect(selectFolder).not.toHaveBeenCalled();
  expect(startBatch).not.toHaveBeenCalled();

  finish({ files: [], errors: [], cancelled: true });
  await intake;
  expect(model.scanning).toBe(false);
  await model.start();
  await model.continueBatch();
  expect(startBatch).toHaveBeenCalledOnce();
});
