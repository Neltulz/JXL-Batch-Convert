import { open } from 'node:fs/promises';
import { extname } from 'node:path';

function exifDeclaresSrgb(payload: Buffer): boolean {
  if (payload.length < 14 || payload.toString('binary', 0, 6) !== 'Exif\0\0') return false;
  const tiff = payload.subarray(6);
  const little = tiff.toString('ascii', 0, 2) === 'II';
  if (!little && tiff.toString('ascii', 0, 2) !== 'MM') return false;
  const u16 = (p: number) => (little ? tiff.readUInt16LE(p) : tiff.readUInt16BE(p));
  const u32 = (p: number) => (little ? tiff.readUInt32LE(p) : tiff.readUInt32BE(p));
  const find = (offset: number, tag: number): number | undefined => {
    if (offset < 8 || offset + 2 > tiff.length) return undefined;
    const count = u16(offset);
    if (offset + 2 + count * 12 + 4 > tiff.length) return undefined;
    let found: number | undefined;
    for (let i = 0; i < count; i++) {
      const at = offset + 2 + i * 12;
      if (u16(at) !== tag) continue;
      if (found !== undefined || u32(at + 4) !== 1) return undefined;
      const type = u16(at + 2);
      if (tag === 0x8769 && type === 4) found = u32(at + 8);
      else if (tag === 0xa001 && type === 3) found = u16(at + 8);
      else return undefined;
    }
    return found;
  };
  if (u16(2) !== 42) return false;
  const exifIfd = find(u32(4), 0x8769);
  return exifIfd !== undefined && find(exifIfd, 0xa001) === 1;
}

/** Checks container color signals; ambiguous or conflicting signals stay unknown. */
export async function inspectSourceSrgb(path: string): Promise<boolean> {
  const extension = extname(path).toLowerCase();
  if (!['.png', '.jpg', '.jpeg', '.jpe', '.jfif'].includes(extension)) return false;
  const file = await open(path, 'r');
  try {
    const size = (await file.stat()).size;
    const read = async (offset: number, length: number): Promise<Buffer | undefined> => {
      if (offset < 0 || length < 0 || offset + length > size) return undefined;
      const bytes = Buffer.alloc(length);
      return (await file.read(bytes, 0, length, offset)).bytesRead === length ? bytes : undefined;
    };
    if (extension === '.png') {
      const signature = await read(0, 8);
      if (!signature?.equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))) return false;
      let pos = 8,
        chunks = 0,
        srgb = false,
        gamma = false,
        chroma = false,
        idat = false;
      while (++chunks <= 65536) {
        const head = await read(pos, 8);
        if (!head) return false;
        const length = head.readUInt32BE(0),
          type = head.toString('ascii', 4, 8);
        if (!/^[A-Za-z]{4}$/.test(type) || pos + length + 12 > size) return false;
        if (chunks === 1 && (type !== 'IHDR' || length !== 13)) return false;
        if (type === 'iCCP' || type === 'cICP' || type === 'mDCV' || type === 'cLLI') return false;
        if (type === 'sRGB') {
          const value = length === 1 ? await read(pos + 8, 1) : undefined;
          if (srgb || !value || value[0] > 3) return false;
          srgb = true;
        }
        if (type === 'gAMA') {
          const value = length === 4 ? await read(pos + 8, 4) : undefined;
          if (gamma || !value || value.readUInt32BE(0) !== 45455) return false;
          gamma = true;
        }
        if (type === 'cHRM') {
          const value = length === 32 ? await read(pos + 8, 32) : undefined;
          const expected = [31270, 32900, 64000, 33000, 30000, 60000, 15000, 6000];
          if (chroma || !value || expected.some((n, i) => value.readUInt32BE(i * 4) !== n))
            return false;
          chroma = true;
        }
        if (type === 'IDAT') idat = true;
        pos += length + 12;
        if (type === 'IEND')
          return length === 0 && idat && pos === size && (srgb || (gamma && chroma));
      }
      return false;
    }
    if (!(await read(0, 2))?.equals(Buffer.from([0xff, 0xd8]))) return false;
    let pos = 2,
      jfif = false,
      exifSrgb = false;
    for (let segments = 0; segments < 4096; segments++) {
      const marker = await read(pos, 2);
      if (!marker || marker[0] !== 0xff || marker[1] === 0xff || marker[1] === 0x00) return false;
      pos += 2;
      if (marker[1] === 0xda) return jfif && exifSrgb;
      if (marker[1] === 0xd9 || marker[1] === 0x01 || (marker[1] >= 0xd0 && marker[1] <= 0xd7))
        return false;
      const lengthBytes = await read(pos, 2);
      if (!lengthBytes) return false;
      const length = lengthBytes.readUInt16BE();
      if (length < 2 || pos + length > size) return false;
      if (marker[1] === 0xe0) {
        const ident = await read(pos + 2, Math.min(5, length - 2));
        if (!ident?.equals(Buffer.from('JFIF\0', 'ascii'))) return false;
        jfif = true;
      } else if (marker[1] === 0xe1) {
        const payload = await read(pos + 2, length - 2);
        if (exifSrgb || !payload || !exifDeclaresSrgb(payload)) return false;
        exifSrgb = true;
      } else if (marker[1] >= 0xe2 && marker[1] <= 0xef) {
        // ICC, Adobe and other application extensions may alter color.
        return false;
      }
      pos += length;
    }
    return false;
  } catch {
    return false;
  } finally {
    await file.close();
  }
}
