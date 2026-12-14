import { expect, it, vi } from 'vitest';
import {
  confirmSourceRemoval,
  markRetryableRemovalError
} from '../src/main/conversion/confirm-source-removal';
import { retryLocked } from '../src/main/conversion/retry';

function missing(): NodeJS.ErrnoException {
  return Object.assign(new Error('missing'), { code: 'ENOENT' });
}

it('waits for the deleted pathname to disappear', async () => {
  const inspect = vi
    .fn()
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce({})
    .mockRejectedValueOnce(missing());
  const wait = vi.fn().mockResolvedValue(undefined);
  await confirmSourceRemoval('source', inspect, wait);
  expect(inspect).toHaveBeenCalledTimes(3);
  expect(wait).toHaveBeenCalledTimes(2);
});

it('reports a remaining or replacement file without attempting to remove it', async () => {
  const inspect = vi.fn().mockResolvedValue({});
  await expect(confirmSourceRemoval('source', inspect, async () => {})).rejects.toThrow(
    /still present.*replacement/
  );
  expect(inspect).toHaveBeenCalledTimes(5);
});

it('does not interpret an inspection failure as deletion', async () => {
  const inspect = vi
    .fn()
    .mockRejectedValue(Object.assign(new Error('access denied'), { code: 'EACCES' }));
  await expect(confirmSourceRemoval('source', inspect, async () => {})).rejects.toThrow(
    /Could not confirm.*access denied/
  );
  expect(inspect).toHaveBeenCalledTimes(5);
});

it('retries guarded deletion on transient native sharing and access failures', async () => {
  vi.useFakeTimers();
  try {
    const operation = vi
      .fn()
      .mockImplementationOnce(() => {
        const error = new Error('Cannot remove original (32).');
        markRetryableRemovalError(error);
        throw error;
      })
      .mockImplementationOnce(() => {
        const error = new Error('Cannot exclusively open source (5).');
        markRetryableRemovalError(error);
        throw error;
      })
      .mockResolvedValue('removed');
    const result = retryLocked(operation, new AbortController().signal);
    await vi.runAllTimersAsync();
    await expect(result).resolves.toBe('removed');
    expect(operation).toHaveBeenCalledTimes(3);
    const permanent = new Error('Source identity changed.');
    markRetryableRemovalError(permanent);
    expect((permanent as NodeJS.ErrnoException).code).toBeUndefined();
  } finally {
    vi.useRealTimers();
  }
});

it('stops after five guarded deletion attempts and reports the error', async () => {
  vi.useFakeTimers();
  try {
    const operation = vi.fn().mockImplementation(() => {
      const error = new Error('Cannot remove original (5).');
      markRetryableRemovalError(error);
      throw error;
    });
    const result = retryLocked(operation, new AbortController().signal);
    const assertion = expect(result).rejects.toThrow('Cannot remove original (5).');
    await vi.runAllTimersAsync();
    await assertion;
    expect(operation).toHaveBeenCalledTimes(5);
  } finally {
    vi.useRealTimers();
  }
});
