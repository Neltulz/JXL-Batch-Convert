import { expect, it, vi } from 'vitest';
import { ColorPreviewService } from '../src/main/previews/color-preview-service';
import { defaultSettings } from '../src/shared/settings';
import type { InputFile } from '../src/shared/types';

const file: InputFile = {
  id: 'file',
  path: 'image.iff',
  name: 'image.iff',
  extension: '.iff',
  directory: '.',
  size: 1
};
it('aborts superseded requests and waits for source cleanup before starting another', async () => {
  let running = 0;
  const order: string[] = [];
  const service = new ColorPreviewService(
    () => file,
    async (_file, _settings, signal) => {
      running++;
      expect(running).toBe(1);
      order.push('start');
      await new Promise<void>((resolve) =>
        signal.addEventListener('abort', () => setTimeout(resolve, 5), { once: true })
      );
      running--;
      order.push('cleanup');
      return [];
    }
  );
  const first = service.get(file.id, defaultSettings());
  await vi.waitFor(() => expect(order).toEqual(['start']));
  const second = service.get(file.id, defaultSettings());
  await vi.waitFor(() => expect(order).toEqual(['start', 'cleanup', 'start']));
  await service.cancel(file.id);
  expect(await first).toEqual([]);
  expect(await second).toEqual([]);
  expect(order).toEqual(['start', 'cleanup', 'start', 'cleanup']);
});
it('waits for cancelled reads while originals are handled and blocks new ones until released', async () => {
  const render = vi.fn(async (_file, _settings, signal: AbortSignal) => {
    await new Promise<void>((resolve) =>
      signal.addEventListener('abort', () => resolve(), { once: true })
    );
    return [];
  });
  const service = new ColorPreviewService(() => file, render);
  const work = service.get(file.id, defaultSettings());
  await vi.waitFor(() => expect(render).toHaveBeenCalledOnce());
  const release = await service.quiesce(file.id);
  expect(await work).toEqual([]);
  expect(await service.get(file.id, defaultSettings())).toEqual([]);
  expect(render).toHaveBeenCalledOnce();
  release();
  service.dispose();
});
it('reports a bounded deadline and stops on window disposal', async () => {
  const render = async (_file: InputFile, _settings: unknown, signal: AbortSignal) => {
    await new Promise<void>((resolve) =>
      signal.addEventListener('abort', () => resolve(), { once: true })
    );
    return [];
  };
  const service = new ColorPreviewService(() => file, render, 5);
  expect(await service.get(file.id, defaultSettings())).toEqual([
    {
      interpretation: 'srgb',
      preview: null,
      previewError: 'Color preview timed out after 0.005 seconds.'
    },
    {
      interpretation: 'linear-srgb',
      preview: null,
      previewError: 'Color preview timed out after 0.005 seconds.'
    },
    {
      interpretation: 'acescg',
      preview: null,
      previewError: 'Color preview timed out after 0.005 seconds.'
    }
  ]);
  service.dispose();
  expect(await service.get(file.id, defaultSettings())).toEqual([]);
});
