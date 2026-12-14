import { copyFile, open, rm, stat, truncate } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { crc32 } from 'node:zlib';
import { createTemporaryDirectory } from './temporary-directory';

const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
const end = Buffer.from('0000000049454e44ae426082', 'hex');

/** Repair only a byte-exact duplicate IEND, after validating every chunk CRC. */
export async function prepareDuplicatePngEnd(
  source: string,
  signal: AbortSignal
): Promise<{ path: string; cleanup: () => Promise<void> } | undefined> {
  const file = await open(source, 'r');
  try {
    const size = (await file.stat()).size;
    if (size < 57) return undefined;
    const tail = Buffer.alloc(24);
    if (
      (await file.read(tail, 0, 24, size - 24)).bytesRead !== 24 ||
      !tail.subarray(0, 12).equals(end) ||
      !tail.subarray(12).equals(end)
    )
      return undefined;
  } finally {
    await file.close();
  }
  const directory = await createTemporaryDirectory('png-repair');
  const path = join(directory, 'repaired.png');
  const cleanup = async () => {
    if (dirname(resolve(directory)) !== resolve(tmpdir()))
      throw new Error('Invalid image temporary directory.');
    await rm(directory, { recursive: true, force: true });
  };
  try {
    await copyFile(source, path);
    const copy = await open(path, 'r');
    try {
      const size = (await copy.stat()).size;
      const sig = Buffer.alloc(8);
      if ((await copy.read(sig, 0, 8, 0)).bytesRead !== 8 || !sig.equals(signature))
        throw new Error('PNG signature is invalid.');
      let position = 8,
        count = 0,
        hasData = false;
      const chunk = Buffer.alloc(8),
        buffer = Buffer.allocUnsafe(256 * 1024),
        checksum = Buffer.alloc(4);
      while (position < size) {
        signal.throwIfAborted();
        if (++count > 100000 || (await copy.read(chunk, 0, 8, position)).bytesRead !== 8)
          throw new Error('PNG chunks are invalid.');
        const length = chunk.readUInt32BE(0),
          type = chunk.toString('ascii', 4, 8);
        if (
          length > size - position - 12 ||
          (count === 1 && (type !== 'IHDR' || length !== 13)) ||
          type === 'acTL'
        )
          throw new Error('PNG layout is not supported for repair.');
        let crc = crc32(chunk.subarray(4));
        for (let offset = 0; offset < length;) {
          signal.throwIfAborted();
          const amount = Math.min(buffer.length, length - offset);
          const read = await copy.read(buffer, 0, amount, position + 8 + offset);
          if (read.bytesRead !== amount) throw new Error('PNG chunk is truncated.');
          crc = crc32(buffer.subarray(0, amount), crc);
          offset += amount;
        }
        if (
          (await copy.read(checksum, 0, 4, position + 8 + length)).bytesRead !== 4 ||
          checksum.readUInt32BE(0) !== crc
        )
          throw new Error('PNG chunk checksum is invalid.');
        if (type === 'IDAT') hasData = true;
        position += length + 12;
        if (type === 'IEND') {
          if (length !== 0 || !hasData || position !== size - 12)
            throw new Error('PNG has unexpected trailing data.');
          const last = Buffer.alloc(12);
          if ((await copy.read(last, 0, 12, position)).bytesRead !== 12 || !last.equals(end))
            throw new Error('PNG has unexpected trailing data.');
          break;
        }
      }
      if (position !== size - 12) throw new Error('PNG end marker is missing.');
    } finally {
      await copy.close();
    }
    await truncate(path, (await stat(path)).size - 12);
    return { path, cleanup };
  } catch (error) {
    await cleanup();
    throw error;
  }
}
