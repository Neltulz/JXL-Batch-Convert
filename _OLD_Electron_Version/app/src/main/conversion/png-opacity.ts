import { extname } from 'node:path';
import { open } from 'node:fs/promises';
import { runTool } from './encoder';

// Only still PNGs can be proven opaque by inspecting the first decoded frame.
async function isStillPng(path: string): Promise<boolean> {
  const file = await open(path, 'r');
  try {
    const size = (await file.stat()).size;
    const signature = Buffer.alloc(8);
    if (
      (await file.read(signature, 0, 8, 0)).bytesRead !== 8 ||
      !signature.equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
    )
      return false;
    let position = 8;
    const header = Buffer.alloc(8);
    while (position + 12 <= size) {
      if ((await file.read(header, 0, 8, position)).bytesRead !== 8) return false;
      const length = header.readUInt32BE(0);
      const type = header.toString('ascii', 4, 8);
      if (length > size - position - 12 || type === 'acTL') return false;
      if (type === 'IDAT') return true;
      if (type === 'IEND') return false;
      position += length + 12;
    }
    return false;
  } finally {
    await file.close();
  }
}

// Full-image checks are rare and can be expensive. Run one at a time.
let previous: Promise<void> = Promise.resolve();
export async function isPngFullyOpaque(
  path: string | undefined,
  decoder: string | undefined,
  signal: AbortSignal
): Promise<boolean> {
  if (!path || !decoder || extname(path).toLowerCase() !== '.png') return false;
  const wait = previous;
  let release!: () => void;
  previous = new Promise<void>((resolve) => {
    release = resolve;
  });
  try {
    await wait;
    signal.throwIfAborted();
    if (!(await isStillPng(path))) return false;
    const result = await runTool(
      decoder,
      [
        '-limit',
        'thread',
        '1',
        '-limit',
        'memory',
        '512MiB',
        '-limit',
        'map',
        '1GiB',
        '-limit',
        'disk',
        '2GiB',
        `${path}[0]`,
        '-format',
        '%[opaque]',
        'info:'
      ],
      AbortSignal.any([signal, AbortSignal.timeout(60000)]),
      60000
    );
    return result.stdout.trim().toLowerCase() === 'true';
  } catch (error) {
    if (signal.aborted) throw error;
    return false;
  } finally {
    release();
  }
}
