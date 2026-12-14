import { open } from 'node:fs/promises';
import { extname } from 'node:path';

/** Return a fact only when the format's header establishes alpha applicability. */
export async function inspectAlphaChannel(
  path: string,
  signal?: AbortSignal
): Promise<'none' | 'present' | undefined> {
  signal?.throwIfAborted();
  if (!['.png', '.apng'].includes(extname(path).toLowerCase())) return undefined;
  const file = await open(path, 'r');
  try {
    const size = (await file.stat()).size;
    const header = Buffer.alloc(33);
    if (
      (await file.read(header, 0, header.length, 0)).bytesRead !== header.length ||
      !header.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])) ||
      header.readUInt32BE(8) !== 13 ||
      header.toString('ascii', 12, 16) !== 'IHDR'
    )
      return undefined;
    const type = header[25];
    if (type === 4 || type === 6) return 'present';
    if (type !== 0 && type !== 2 && type !== 3) return undefined;
    let position = 33;
    for (let count = 0; count < 10000; count++) {
      signal?.throwIfAborted();
      const chunk = Buffer.alloc(8);
      if ((await file.read(chunk, 0, 8, position)).bytesRead !== 8) return undefined;
      const length = chunk.readUInt32BE(0);
      const name = chunk.toString('ascii', 4, 8);
      if (length > size - position - 12) return undefined;
      // Animation frames can introduce transparent canvas regions even when
      // individual pixels have no alpha channel.
      if (name === 'acTL') return undefined;
      if (name === 'tRNS') return 'present';
      if (name === 'IDAT') return 'none';
      if (name === 'IEND') return undefined;
      position += length + 12;
    }
    return undefined;
  } finally {
    await file.close();
  }
}
