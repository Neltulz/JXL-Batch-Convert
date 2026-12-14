import { expect, it, vi } from 'vitest';

const io = vi.hoisted(() => ({ link: vi.fn(), unlink: vi.fn() }));
vi.mock('node:fs/promises', async (importOriginal) => ({
  ...(await importOriginal<typeof import('node:fs/promises')>()),
  link: io.link,
  unlink: io.unlink
}));
import { commitUniqueOutput } from '../src/main/conversion/output';

it('retries a locked link and does not create a second link when unlink is locked', async () => {
  vi.useFakeTimers();
  try {
    const busy = Object.assign(new Error('busy'), { code: 'EBUSY' });
    io.link.mockReset().mockRejectedValueOnce(busy).mockResolvedValue(undefined);
    io.unlink.mockReset().mockRejectedValueOnce(busy).mockResolvedValue(undefined);
    const result = commitUniqueOutput('temporary', 'destination');
    await vi.runAllTimersAsync();
    await expect(result).resolves.toBeUndefined();
    expect(io.link).toHaveBeenCalledTimes(2);
    expect(io.unlink).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
  }
});
