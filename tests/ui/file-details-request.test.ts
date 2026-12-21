import { afterEach, expect, it, vi } from 'vitest';
import { requestFileDetails } from '../../src/renderer/src/lib/file-details-request';
import type { FileDetails } from '../../src/shared/types';

afterEach(() => { Reflect.deleteProperty(window, 'desktop'); });

it('limits concurrent metadata requests and skips cards that disappeared', async () => {
  const pending: Array<(value: FileDetails) => void> = [];
  const getFileDetails = vi.fn(() => new Promise<FileDetails>((resolve) => pending.push(resolve)));
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getFileDetails } });
  const first = requestFileDetails('first', () => true);
  const second = requestFileDetails('second', () => true);
  let current = true;
  const removed = requestFileDetails('removed', () => current).catch(() => undefined);
  await vi.waitFor(() => expect(getFileDetails).toHaveBeenCalledTimes(2));
  current = false;
  pending[0]({ metadata: {} });
  pending[1]({ metadata: {} });
  await Promise.all([first, second, removed]);
  expect(getFileDetails).toHaveBeenCalledTimes(2);
});

it('retries a temporarily busy native metadata service', async () => {
  const getFileDetails = vi.fn()
    .mockRejectedValueOnce('Metadata inspection is busy; please retry.')
    .mockResolvedValue({ metadata: { frameCount: 45 } });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { getFileDetails } });
  await expect(requestFileDetails('animated', () => true)).resolves.toEqual({ metadata: { frameCount: 45 } });
  expect(getFileDetails).toHaveBeenCalledTimes(2);
});
