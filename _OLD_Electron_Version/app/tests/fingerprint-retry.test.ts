import { createHash } from 'node:crypto';
import type { FileHandle } from 'node:fs/promises';
import { expect, it, vi } from 'vitest';
import { fingerprintFile } from '../src/main/conversion/source-identity';

function mockHandle(changes: bigint[]) {
  let statIndex = 0;
  const bytes = Buffer.from('stable contents');
  const stat = vi.fn(async () => ({
    dev: 1n,
    ino: 2n,
    size: BigInt(bytes.length),
    mtimeNs: 10n,
    ctimeNs: changes[Math.min(statIndex++, changes.length - 1)],
    isFile: () => true
  }));
  const read = vi.fn(async (buffer: Buffer, offset: number, length: number, position: number) => {
    const count = Math.min(length, Math.max(0, bytes.length - position));
    bytes.copy(buffer, offset, position, position + count);
    return { bytesRead: count, buffer };
  });
  return { handle: { stat, read } as unknown as FileHandle, stat, read, bytes };
}

it('restarts the complete hash after a transient identity change', async () => {
  const { handle, stat, read, bytes } = mockHandle([1n, 2n, 2n, 2n]);
  const result = await fingerprintFile(handle, new AbortController().signal);
  expect(result.changed).toBe('2');
  expect(result.sha256).toBe(createHash('sha256').update(bytes).digest('hex'));
  expect(stat).toHaveBeenCalledTimes(4);
  expect(read.mock.calls.filter((call) => call[3] === 0)).toHaveLength(2);
});

it('rejects a file that remains unstable after three full attempts', async () => {
  const { handle, stat } = mockHandle([1n, 2n, 3n, 4n, 5n, 6n]);
  await expect(fingerprintFile(handle, new AbortController().signal)).rejects.toThrow(
    /after 3 attempts/
  );
  expect(stat).toHaveBeenCalledTimes(6);
});

it('stops retrying when cancelled', async () => {
  const { handle, stat } = mockHandle([1n, 2n, 3n, 4n]);
  const controller = new AbortController();
  const result = fingerprintFile(handle, controller.signal);
  await vi.waitFor(() => expect(stat).toHaveBeenCalledTimes(2));
  controller.abort();
  await expect(result).rejects.toThrow(/cancel/i);
  expect(stat).toHaveBeenCalledTimes(2);
});
