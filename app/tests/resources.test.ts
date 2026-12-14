import { beforeEach, expect, it, vi } from 'vitest';
import { statfs } from 'node:fs/promises';
import { freemem } from 'node:os';
import { defaultSettings } from '../src/shared/settings';
import {
  checkResources,
  estimateJobResources,
  ResourceBudget
} from '../src/main/conversion/resources';

vi.mock('node:fs/promises', () => ({
  statfs: vi.fn(async () => ({ bavail: 1024 * 1024, bsize: 4096 }))
}));
vi.mock('node:os', () => ({ freemem: vi.fn(() => 1024 ** 3), tmpdir: () => 'C:\\Temp' }));
beforeEach(() => {
  vi.mocked(statfs).mockClear();
  vi.mocked(statfs).mockResolvedValue({ bavail: 1024 * 1024, bsize: 4096 } as Awaited<
    ReturnType<typeof statfs>
  >);
  vi.mocked(freemem).mockReturnValue(1024 ** 3);
});

it('rejects insufficient temporary/output disk space based on the configured reserve', async () => {
  await expect(
    checkResources('C:\\out\\file.jxl', 0, { ...defaultSettings(), minFreeDiskMiB: 8192 })
  ).rejects.toThrow('Insufficient free disk space');
});

it('rejects a memory reserve greater than the available memory', async () => {
  await expect(
    checkResources('C:\\out\\file.jxl', 0, { ...defaultSettings(), minFreeMemoryMiB: 2048 })
  ).rejects.toThrow('Insufficient available memory');
});

it('accepts resources above the configured thresholds', async () => {
  await expect(
    checkResources('C:\\out\\file.jxl', 1024, defaultSettings())
  ).resolves.toBeUndefined();
});

it('estimates working buffers and temporary disk from decoded dimensions rather than compressed bytes', async () => {
  const estimate = estimateJobResources(1024, defaultSettings(), { width: 20000, height: 20000 });
  expect(estimate.memoryBytes).toBe(20000 * 20000 * 64);
  expect(estimate.temporaryBytes).toBe(20000 * 20000 * 32);
  await expect(
    checkResources('C:\\out\\file.jxl', 1024, defaultSettings(), {
      width: 20000,
      height: 20000
    })
  ).rejects.toThrow('Insufficient free disk space');
  vi.mocked(statfs).mockResolvedValue({ bavail: 1024 ** 3, bsize: 4096 } as Awaited<
    ReturnType<typeof statfs>
  >);
  await expect(
    checkResources('C:\\out\\file.jxl', 1024, defaultSettings(), {
      width: 20000,
      height: 20000
    })
  ).rejects.toThrow('Insufficient available memory');
});

it('rejects dimensions whose working-buffer arithmetic is unsafe', () => {
  expect(() =>
    estimateJobResources(1, defaultSettings(), {
      width: 2 ** 32,
      height: 2 ** 32
    })
  ).toThrow('resource estimate');
});

it('waits for active job allocations before admitting another large decoded image', async () => {
  vi.mocked(freemem).mockReturnValue(1536 * 1024 ** 2);
  const budget = new ResourceBudget();
  const dimensions = { width: 4000, height: 2500 };
  const signal = new AbortController().signal;
  const release = await budget.reserve(
    'C:\\out\\one.jxl',
    1024,
    defaultSettings(),
    dimensions,
    signal
  );
  let admitted = false;
  const pending = budget
    .reserve('C:\\out\\two.jxl', 1024, defaultSettings(), dimensions, signal)
    .then((releaseNext) => {
      admitted = true;
      return releaseNext;
    });
  await vi.waitFor(() => expect(statfs).toHaveBeenCalledTimes(4));
  expect(admitted).toBe(false);
  release();
  const releaseNext = await pending;
  expect(admitted).toBe(true);
  releaseNext();
});

it('cancels a job waiting for a resource budget without starting it', async () => {
  const budget = new ResourceBudget();
  const release = await budget.reserve(
    'C:\\out\\one.jxl',
    1,
    defaultSettings(),
    undefined,
    new AbortController().signal
  );
  const controller = new AbortController();
  const pending = budget.reserve(
    'C:\\out\\two.jxl',
    1,
    defaultSettings(),
    undefined,
    controller.signal
  );
  const rejected = expect(pending).rejects.toThrow('Conversion cancelled');
  await vi.waitFor(() => expect(statfs).toHaveBeenCalledTimes(4));
  controller.abort();
  await rejected;
  release();
});
