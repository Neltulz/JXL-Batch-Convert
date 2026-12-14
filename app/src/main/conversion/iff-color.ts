import { open, rename, rm } from 'node:fs/promises';

export type IffColor = 'srgb' | 'linear-srgb' | 'acescg';
export const acescgChromaticities = [0.713, 0.293, 0.165, 0.83, 0.128, 0.044, 0.32168, 0.33767];
export function iffColorEncoding(color: IffColor): string {
  if (color === 'acescg') return 'RGB_0.32168;0.33767_0.713;0.293;0.165;0.830;0.128;0.044_Rel_Lin';
  return `RGB_D65_SRG_Rel_${color === 'srgb' ? 'SRG' : 'Lin'}`;
}

function pngChunk(type: string, data: Buffer): Buffer {
  const chunk = Buffer.alloc(data.length + 12);
  chunk.writeUInt32BE(data.length);
  chunk.write(type, 4, 'ascii');
  data.copy(chunk, 8);
  let crc = 0xffffffff;
  for (const byte of chunk.subarray(4, -4)) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  chunk.writeUInt32BE((crc ^ 0xffffffff) >>> 0, chunk.length - 4);
  return chunk;
}

/** Tag a generated intermediate, retaining its compressed pixels and straight alpha byte-for-byte. */
export async function tagIffPng(path: string, color: IffColor, signal: AbortSignal): Promise<void> {
  if (color !== 'acescg') return;
  const temporary = `${path}.color`;
  const input = await open(path, 'r');
  let output: Awaited<ReturnType<typeof open>> | undefined;
  let created = false;
  try {
    const header = Buffer.alloc(33);
    if (
      (await input.read(header, 0, header.length, 0)).bytesRead !== header.length ||
      !header.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])) ||
      header.readUInt32BE(8) !== 13 ||
      header.toString('ascii', 12, 16) !== 'IHDR'
    )
      throw new Error('Invalid IFF PNG intermediate.');
    output = await open(temporary, 'wx');
    created = true;
    await output.writeFile(header);
    const chroma = Buffer.alloc(32);
    // PNG orders white point before RGB primaries; EXR orders it last.
    const values = [...acescgChromaticities.slice(6), ...acescgChromaticities.slice(0, 6)];
    values.forEach((value, i) => chroma.writeUInt32BE(Math.round(value * 100000), i * 4));
    const gamma = Buffer.alloc(4);
    gamma.writeUInt32BE(100000);
    await output.writeFile(pngChunk('cHRM', chroma));
    await output.writeFile(pngChunk('gAMA', gamma));
    const size = (await input.stat()).size;
    const buffer = Buffer.alloc(256 * 1024);
    let position = 33;
    let imageData = false;
    while (position < size) {
      signal.throwIfAborted();
      const chunkHeader = Buffer.alloc(8);
      if ((await input.read(chunkHeader, 0, 8, position)).bytesRead !== 8)
        throw new Error('Truncated IFF PNG intermediate.');
      const length = chunkHeader.readUInt32BE(0) + 12;
      const type = chunkHeader.toString('ascii', 4);
      if (length > size - position) throw new Error('Invalid IFF PNG chunk size.');
      if (type === 'IDAT') imageData = true;
      if (imageData || !['cHRM', 'gAMA', 'sRGB', 'iCCP', 'cICP'].includes(type)) {
        for (let copied = 0; copied < length;) {
          signal.throwIfAborted();
          const count = Math.min(buffer.length, length - copied);
          if ((await input.read(buffer, 0, count, position + copied)).bytesRead !== count)
            throw new Error('Truncated IFF PNG pixels.');
          await output.writeFile(buffer.subarray(0, count));
          copied += count;
        }
      }
      position += length;
    }
    if (!imageData) throw new Error('IFF PNG has no image data.');
    await output.close();
    output = undefined;
    await input.close();
    await rename(temporary, path);
  } finally {
    await input.close();
    await output?.close();
    if (created) await rm(temporary, { force: true });
  }
}
