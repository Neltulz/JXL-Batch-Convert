import { open } from 'node:fs/promises';
import { extname } from 'node:path';

/** Only claim metadata absence where the complete container has been inspected. */
export async function inspectAncillaryMetadata(
  path: string
): Promise<'none' | 'present' | 'unknown'> {
  if (extname(path).toLowerCase() !== '.png') return 'unknown';
  const file = await open(path, 'r');
  try {
    const size = (await file.stat()).size;
    const signature = Buffer.alloc(8);
    if (
      (await file.read(signature, 0, 8, 0)).bytesRead !== 8 ||
      !signature.equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
    )
      return 'unknown';
    const header = Buffer.alloc(8);
    let position = 8;
    let first = true;
    let imageData = false;
    let chunks = 0;
    while (position + 12 <= size) {
      if (++chunks > 65536) return 'unknown';
      if ((await file.read(header, 0, 8, position)).bytesRead !== 8) return 'unknown';
      const length = header.readUInt32BE(0);
      const type = header.toString('ascii', 4, 8);
      if (!/^[A-Za-z]{4}$/.test(type) || length > size - position - 12) return 'unknown';
      if (first && (type !== 'IHDR' || length !== 13)) return 'unknown';
      first = false;
      if (type === 'IDAT') imageData = true;
      if (!['IHDR', 'PLTE', 'IDAT', 'IEND'].includes(type)) return 'present';
      position += length + 12;
      if (type === 'IEND')
        return length === 0 && imageData && position === size ? 'none' : 'unknown';
    }
    return 'unknown';
  } catch {
    return 'unknown';
  } finally {
    await file.close();
  }
}
