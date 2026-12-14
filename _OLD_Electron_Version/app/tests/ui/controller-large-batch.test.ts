import { expect, it } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';

it('retains large-batch outcomes while updating moved and archived originals', () => {
  const model = new AppController();
  model.files = Array.from({ length: 2487 }, (_, n) => ({
    id: `f${n}`,
    path: `E:\\in\\${n}.png`,
    name: `${n}.png`,
    directory: 'E:\\in',
    extension: '.png',
    size: 3
  }));
  for (let n = 0; n < 2487; n++) {
    const id = `f${n}`;
    const sourcePath = `E:\\in\\${n}.png`;
    model.handleConversion({
      type: 'file',
      fileId: id,
      name: `${n}.png`,
      status: 'success',
      message: 'Converted',
      original: {
        id: `o${n}`,
        fileId: id,
        sourcePath,
        outputPath: `${sourcePath}.jxl`,
        destinationPath: `E:\\in\\originals\\${n}.png`,
        status: 'moved',
        reasons: [],
        message: 'Moved'
      }
    });
  }
  expect(Object.keys(model.results)).toHaveLength(2487);
  expect(Object.keys(model.statuses)).toHaveLength(2487);
  expect(model.logs.length).toBeGreaterThanOrEqual(1000);
  expect(model.logs.length).toBeLessThanOrEqual(1200);
  expect(model.files[2486].path).toBe('E:\\in\\originals\\2486.png');
  model.selectedId = 'f2486';
  model.handleConversion({
    type: 'file',
    fileId: 'f2486',
    name: '2486.png',
    status: 'success',
    message: 'Converted',
    original: {
      id: 'o2486',
      fileId: 'f2486',
      sourcePath: 'E:\\in\\originals\\2486.png',
      outputPath: 'E:\\out.jxl',
      status: 'archived',
      reasons: [],
      message: 'Archived'
    }
  });
  expect(model.files).toHaveLength(2486);
  expect(model.selectedId).toBe('');
  expect(model.results.f2486.original?.status).toBe('archived');
});
