import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { withResourceMonitoring } from '../src/main/conversion/resource-monitor';
import { checkResourceHeadroom } from '../src/main/conversion/resources';
import { defaultSettings } from '../src/shared/settings';
import { ConversionCancelled } from '../src/main/conversion/encoder';

vi.mock('../src/main/conversion/resources', () => ({ checkResourceHeadroom: vi.fn() }));
beforeEach(() => {
  vi.useFakeTimers();
  vi.mocked(checkResourceHeadroom).mockReset().mockResolvedValue(undefined);
});
afterEach(() => vi.useRealTimers());

it.each(['Insufficient available memory', 'Insufficient free disk space'])(
  'cancels active encoding and awaits cleanup on %s',
  async (message) => {
    vi.mocked(checkResourceHeadroom)
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new Error(message));
    let activeSignal: AbortSignal | undefined;
    let cleaned = false;
    const work = withResourceMonitoring(
      'C:\\out\\photo.jxl',
      defaultSettings(),
      new AbortController().signal,
      async (signal) => {
        activeSignal = signal;
        await new Promise<void>((resolve) =>
          signal.addEventListener('abort', () => resolve(), { once: true })
        );
        await new Promise<void>((resolve) => setTimeout(resolve, 100));
        cleaned = true;
        throw new ConversionCancelled();
      }
    );
    const rejected = expect(work).rejects.toThrow(
      `Conversion stopped by resource monitoring: ${message}`
    );
    await vi.advanceTimersByTimeAsync(1000);
    expect(activeSignal?.aborted).toBe(true);
    expect(cleaned).toBe(false);
    await vi.advanceTimersByTimeAsync(100);
    await rejected;
    expect(cleaned).toBe(true);
    expect(vi.getTimerCount()).toBe(0);
  }
);

it('stops polling after successful encoding', async () => {
  const result = await withResourceMonitoring(
    'C:\\out\\photo.jxl',
    defaultSettings(),
    new AbortController().signal,
    async () => 'encoded'
  );
  expect(result).toBe('encoded');
  await vi.advanceTimersByTimeAsync(5000);
  expect(checkResourceHeadroom).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(0);
});

it('retains an ordinary user cancellation without reporting resource failure', async () => {
  const controller = new AbortController();
  const work = withResourceMonitoring(
    'C:\\out\\photo.jxl',
    defaultSettings(),
    controller.signal,
    async (signal) => {
      await new Promise<void>((resolve) =>
        signal.addEventListener('abort', () => resolve(), { once: true })
      );
      throw new ConversionCancelled();
    }
  );
  const rejected = expect(work).rejects.toBeInstanceOf(ConversionCancelled);
  await vi.advanceTimersByTimeAsync(0);
  controller.abort();
  await rejected;
  expect(vi.getTimerCount()).toBe(0);
});
