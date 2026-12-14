import { open } from 'node:fs/promises';
import { extname } from 'node:path';

/** Return true only when the container has no potentially meaningful color declaration. */
export async function isUntaggedSrgbCandidate(path: string): Promise<boolean> {
  const ext = extname(path).toLowerCase();
  if (!['.png', '.jpg', '.jpeg', '.jpe', '.jfif'].includes(ext)) return false;
  const file = await open(path, 'r');
  try {
    const size = (await file.stat()).size;
    const read = async (pos: number, count: number): Promise<Buffer | undefined> => {
      if (pos < 0 || count < 0 || pos + count > size) return undefined;
      const b = Buffer.alloc(count);
      return (await file.read(b, 0, count, pos)).bytesRead === count ? b : undefined;
    };
    if (ext === '.png') {
      if (!(await read(0, 8))?.equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))) return false;
      let pos = 8,
        idat = false;
      for (let count = 0; count < 65536; count++) {
        const head = await read(pos, 8);
        if (!head) return false;
        const length = head.readUInt32BE(0),
          type = head.toString('ascii', 4, 8);
        if (
          !/^[A-Za-z]{4}$/.test(type) ||
          pos + length + 12 > size ||
          (count === 0 && (type !== 'IHDR' || length !== 13))
        )
          return false;
        if (['sRGB', 'gAMA', 'cHRM', 'iCCP', 'cICP', 'mDCV', 'cLLI', 'eXIf', 'acTL'].includes(type))
          return false;
        if (type === 'IDAT') idat = true;
        pos += length + 12;
        if (type === 'IEND') return length === 0 && idat && pos === size;
      }
      return false;
    }
    if (!(await read(0, 2))?.equals(Buffer.from([0xff, 0xd8]))) return false;
    let pos = 2,
      jfif = false;
    for (let count = 0; count < 4096; count++) {
      const marker = await read(pos, 2);
      if (!marker || marker[0] !== 0xff || marker[1] === 0 || marker[1] === 0xff) return false;
      pos += 2;
      if (marker[1] === 0xda) return jfif;
      if (marker[1] === 0xd9 || marker[1] === 1 || (marker[1] >= 0xd0 && marker[1] <= 0xd7))
        return false;
      const len = await read(pos, 2);
      if (!len) return false;
      const length = len.readUInt16BE(0);
      if (length < 2 || pos + length > size) return false;
      if (marker[1] === 0xe0) {
        if (length < 7 || jfif || !(await read(pos + 2, 5))?.equals(Buffer.from('JFIF\0')))
          return false;
        jfif = true;
      } else if (marker[1] >= 0xe1 && marker[1] <= 0xef) return false;
      pos += length;
    }
    return false;
  } catch {
    return false;
  } finally {
    await file.close();
  }
}
