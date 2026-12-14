import { afterEach, expect, it, vi } from 'vitest';
import { mkdtemp, truncate, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { SourceInspectionService } from '../src/main/previews/source-inspection-service';
import { removeTestDirectory } from './helpers/temp';
import type { InputFile } from '../src/shared/types';

const directories: string[] = [];
const services: SourceInspectionService<unknown>[] = [];
afterEach(async () => {
  for (const service of services.splice(0)) service.dispose();
  for (const directory of directories.splice(0)) await removeTestDirectory(directory);
});
async function fixture(count = 1) {
  const directory = await mkdtemp(join(tmpdir(), 'jxl-metadata-worker-'));
  directories.push(directory);
  const files: InputFile[] = [];
  for (let id = 0; id < count; id++) {
    const path = join(directory, `${id}.png`);
    await writeFile(path, 'source');
    files.push({ id: String(id), path, name: `${id}.png`, directory, extension: '.png', size: 6 });
  }
  return {
    files,
    resolve: (id: string) => {
      const file = files.find((file) => file.id === id);
      if (!file) throw new Error('Unknown catalog ID');
      return file;
    }
  };
}
it('deduplicates lazy metadata reads and bounds metadata independently from previews', async () => {
  const { files, resolve } = await fixture(2);
  let finish: (value: unknown) => void = () => {};
  const inspect = vi.fn(() => new Promise<unknown>((resolve) => (finish = resolve)));
  const service = new SourceInspectionService(resolve, inspect, 1, 'Metadata');
  services.push(service);
  expect(inspect).not.toHaveBeenCalled();
  const first = service.get(files[0].id);
  const repeated = service.get(files[0].id);
  await vi.waitFor(() => expect(inspect).toHaveBeenCalledTimes(1));
  const second = service.get(files[1].id);
  finish({ width: 10 });
  expect(await first).toEqual({ value: { width: 10 } });
  expect(await repeated).toEqual({ value: { width: 10 } });
  await vi.waitFor(() => expect(inspect).toHaveBeenCalledTimes(2));
  finish({ width: 20 });
  expect(await second).toEqual({ value: { width: 20 } });
  expect(await service.get('0')).toEqual({ value: { width: 10 } });
  expect(inspect).toHaveBeenCalledTimes(2);
});
it('distinguishes a worker timeout and does not return raw cancellation diagnostics', async () => {
  const { resolve } = await fixture();
  const service = new SourceInspectionService(
    resolve,
    (_file, signal) =>
      new Promise((_resolve, reject) => {
        signal.addEventListener('abort', () => reject(new Error('private error')), { once: true });
      }),
    1,
    'Metadata',
    20
  );
  services.push(service);
  expect(await service.get('0')).toEqual({
    value: null,
    error: 'Metadata timed out after 0.02 seconds.'
  });
});
it('enforces the size limit before metadata inspection and reports missing files safely', async () => {
  const { files, resolve } = await fixture();
  const inspect = vi.fn().mockResolvedValue({});
  const service = new SourceInspectionService(resolve, inspect, 1, 'Metadata');
  services.push(service);
  await truncate(files[0].path, 1024 ** 3 + 1);
  expect((await service.get('0')).error).toContain('1 GiB');
  expect(inspect).not.toHaveBeenCalled();
  files[0].path += '-missing';
  expect((await service.get('0')).error).toBe(
    'Metadata unavailable: the file or required decoder is missing.'
  );
});
