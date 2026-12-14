import { describe, expect, it, vi } from 'vitest';
import { distanceFromQuality, qualityFromDistance } from '../src/shared/quality';
import { retryLocked } from '../src/main/conversion/retry';
import { runTool } from '../src/main/conversion/encoder';

describe('quality and lock handling', () => {
  it('maps libjxl quality to distance and back across its range', () => {
    for (const quality of [0, 10, 30, 50, 90, 99, 100]) {
      expect(qualityFromDistance(distanceFromQuality(quality))).toBeCloseTo(quality, 1);
    }
  });
  it('does not display a nonzero distance as lossless quality', () => {
    expect(qualityFromDistance(0.01)).toBeLessThan(100);
    expect(qualityFromDistance(0)).toBe(100);
  });
  it('retries a transient lock and does not retry unrelated errors', async () => {
    vi.useFakeTimers();
    try {
      const operation = vi.fn().mockRejectedValueOnce(Object.assign(new Error('busy'), { code: 'EBUSY' })).mockResolvedValue('ok');
      const result = retryLocked(operation, new AbortController().signal);
      await vi.runAllTimersAsync();
      await expect(result).resolves.toBe('ok');
      expect(operation).toHaveBeenCalledTimes(2);
      const bad = vi.fn().mockRejectedValue(Object.assign(new Error('missing'), { code: 'ENOENT' }));
      await expect(retryLocked(bad, new AbortController().signal)).rejects.toThrow('missing');
      expect(bad).toHaveBeenCalledTimes(1);
    } finally { vi.useRealTimers(); }
  });
  it('terminates an unresponsive subprocess at its deadline', async () => {
    await expect(runTool(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], new AbortController().signal, 100)).rejects.toThrow('timed out');
  }, 10000);
  it('classifies tool-reported sharing violations for bounded retry', async () => {
    const script = "process.stderr.write('The process cannot access the file because it is being used by another process'); process.exit(1)";
    await expect(runTool(process.execPath, ['-e', script], new AbortController().signal)).rejects.toMatchObject({ code: 'EBUSY' });
  });
});
