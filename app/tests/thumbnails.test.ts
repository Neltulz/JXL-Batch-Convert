import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { mkdtemp, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { ThumbnailService } from '../src/main/previews/thumbnail-service';
import type { InputFile, ThumbnailPreview } from '../src/shared/types';
import { removeTestDirectory } from './helpers/temp';
let directory: string;
const services: ThumbnailService[] = [];
const preview: ThumbnailPreview = { dataUrl: 'data:image/png;base64,test', width: 64, height: 64 };
beforeEach(async () => {
  directory = await mkdtemp(join(tmpdir(), 'jxl-thumbnail-test-'));
});
afterEach(async () => {
  for (const service of services.splice(0)) service.dispose();
  await removeTestDirectory(directory);
});
async function files(count = 1): Promise<InputFile[]> {
  return Promise.all(
    Array.from({ length: count }, async (_, index) => {
      const name = `image${index}.png`;
      const path = join(directory, name);
      await writeFile(path, 'source');
      return { id: String(index), name, path, directory, extension: '.png', size: 6 };
    })
  );
}
function service(
  inputs: InputFile[],
  render: (file: InputFile, signal: AbortSignal) => Promise<ThumbnailPreview>
): ThumbnailService {
  const result = new ThumbnailService(
    (id) => {
      const file = inputs.find((item) => item.id === id);
      if (!file) throw new Error('Unknown catalog ID');
      return file;
    },
    render,
    2
  );
  services.push(result);
  return result;
}
it('authorizes catalog IDs before rendering and coalesces/cache-hits identical requests', async () => {
  const inputs = await files();
  const render = vi.fn().mockResolvedValue(preview);
  const thumbnails = service(inputs, render);
  await expect(thumbnails.get('../secret.png')).rejects.toThrow('Unknown catalog ID');
  expect(render).not.toHaveBeenCalled();
  expect(await Promise.all([thumbnails.get('0'), thumbnails.get('0')])).toEqual([preview, preview]);
  await thumbnails.get('0');
  expect(render).toHaveBeenCalledOnce();
  await writeFile(inputs[0].path, 'source changed size');
  await thumbnails.get('0');
  expect(render).toHaveBeenCalledTimes(2);
});
it('limits parallel decoding to two jobs and resolves queued requests on shutdown', async () => {
  const inputs = await files(3);
  let active = 0;
  let maximum = 0;
  const render = vi.fn(
    (_file: InputFile, signal: AbortSignal) =>
      new Promise<ThumbnailPreview>((_resolve, reject) => {
        active++;
        maximum = Math.max(maximum, active);
        signal.addEventListener(
          'abort',
          () => {
            active--;
            reject(new Error('Stopped'));
          },
          { once: true }
        );
      })
  );
  const thumbnails = service(inputs, render);
  const pending = inputs.map((file) => thumbnails.get(file.id));
  await vi.waitFor(() => expect(render).toHaveBeenCalledTimes(2));
  thumbnails.dispose();
  expect(await Promise.all(pending)).toEqual([null, null, null]);
  expect(maximum).toBe(2);
});
it('keeps preview failures separate from conversion and caches a temporary fallback', async () => {
  const inputs = await files();
  const render = vi.fn().mockRejectedValue(new Error('Bad image'));
  const thumbnails = service(inputs, render);
  expect(await thumbnails.get('0')).toBeNull();
  expect(await thumbnails.get('0')).toBeNull();
  expect(render).toHaveBeenCalledOnce();
});
it('shares the thumbnail and controlled failure without decoding a second time', async () => {
  const inputs = await files();
  const render = vi.fn().mockRejectedValue(new Error('private decoder stderr C:\\secrets'));
  const thumbnails = service(inputs, render);
  const [thumbnail, result] = await Promise.all([thumbnails.get('0'), thumbnails.getResult('0')]);
  expect(thumbnail).toBeNull();
  expect(result).toEqual({
    value: null,
    error: 'Preview unavailable: the image could not be read by the decoder.'
  });
  expect(render).toHaveBeenCalledOnce();
});
it('quiesces active and queued source reads before the original is handled, then invalidates cached facts', async () => {
  const inputs = await files(3);
  const render = vi.fn(
    (_file: InputFile, signal: AbortSignal) =>
      new Promise<ThumbnailPreview>((resolve, reject) => {
        signal.addEventListener('abort', () => reject(new Error('Stopped')), { once: true });
      })
  );
  const thumbnails = service(inputs, render);
  const active = thumbnails.getResult('0');
  const second = thumbnails.getResult('1');
  await vi.waitFor(() => expect(render).toHaveBeenCalledTimes(2));
  const queued = thumbnails.getResult('2');
  const releaseQueued = await thumbnails.quiesce('2');
  expect((await queued).error).toContain('paused');
  const releaseActive = await thumbnails.quiesce('0');
  expect((await active).error).toContain('paused');
  expect((await thumbnails.getResult('0')).error).toContain('paused');
  render.mockResolvedValue(preview);
  releaseActive();
  releaseQueued();
  expect(await thumbnails.get('0')).toEqual(preview);
  thumbnails.dispose();
  await second;
});
