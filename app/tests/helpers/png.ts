import { deflateSync, inflateSync } from 'node:zlib';

function crc32(data: Buffer): number {
  let value = 0xffffffff;
  for (const byte of data) {
    value ^= byte;
    for (let bit = 0; bit < 8; bit++) value = (value >>> 1) ^ (value & 1 ? 0xedb88320 : 0);
  }
  return (value ^ 0xffffffff) >>> 0;
}
function chunk(type: string, payload: Buffer): Buffer {
  const result = Buffer.alloc(payload.length + 12);
  result.writeUInt32BE(payload.length);
  result.write(type, 4, 'ascii');
  payload.copy(result, 8);
  result.writeUInt32BE(crc32(result.subarray(4, -4)), result.length - 4);
  return result;
}
export function hdrPng(transfer: number, alpha = false, primaries = 9): Buffer {
  const channels = alpha ? 4 : 3;
  const header = Buffer.alloc(13);
  header.writeUInt32BE(32);
  header.writeUInt32BE(32, 4);
  header[8] = 16;
  header[9] = alpha ? 6 : 2;
  const pixels = Buffer.alloc(32 * (1 + 32 * channels * 2));
  for (let y = 0; y < 32; y++)
    for (let x = 0; x < 32; x++) {
      const position = y * (1 + 32 * channels * 2) + 1 + x * channels * 2;
      pixels.writeUInt16BE(x * 2114, position);
      pixels.writeUInt16BE(y * 2114, position + 2);
      pixels.writeUInt16BE((x + y) * 1057, position + 4);
      if (alpha) pixels.writeUInt16BE(x * 2114, position + 6);
    }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', header),
    chunk('cICP', Buffer.from([primaries, transfer, 0, 1])),
    chunk('IDAT', deflateSync(pixels)),
    chunk('IEND', Buffer.alloc(0))
  ]);
}
export function solidColorPng(
  transfer: number,
  values: [number, number, number],
  depth = 16,
  alpha = 1
): Buffer {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(8);
  header.writeUInt32BE(8, 4);
  header[8] = depth;
  header[9] = 6;
  const bytes = depth === 16 ? 2 : 1;
  const row = Buffer.alloc(1 + 8 * 4 * bytes);
  for (let x = 0; x < 8; x++)
    for (let c = 0; c < 4; c++) {
      const value = Math.round((c === 3 ? alpha : values[c]) * (depth === 16 ? 65535 : 255));
      if (depth === 16) row.writeUInt16BE(value, 1 + (x * 4 + c) * 2);
      else row[1 + x * 4 + c] = value;
    }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', header),
    chunk('cICP', Buffer.from([transfer === 13 ? 1 : 9, transfer, 0, 1])),
    chunk('IDAT', deflateSync(Buffer.concat(Array.from({ length: 8 }, () => row)))),
    chunk('IEND', Buffer.alloc(0))
  ]);
}
// Decode the non-interlaced, 16-bit RGB(A) PNGs written by the two CLI tools.
// Comparing decoded samples avoids depending on compression or PNG filter choices.
export function pngSamples(png: Buffer): Buffer {
  const width = png.readUInt32BE(16);
  const height = png.readUInt32BE(20);
  if (png[24] !== 16 || ![2, 6].includes(png[25]) || png[28] !== 0)
    throw new Error('Expected non-interlaced 16-bit RGB(A) PNG.');
  const bytesPerPixel = png[25] === 6 ? 8 : 6;
  const stride = width * bytesPerPixel;
  const chunks: Buffer[] = [];
  for (let offset = 8; offset < png.length;) {
    const length = png.readUInt32BE(offset);
    if (png.toString('ascii', offset + 4, offset + 8) === 'IDAT')
      chunks.push(png.subarray(offset + 8, offset + 8 + length));
    offset += length + 12;
  }
  const filtered = inflateSync(Buffer.concat(chunks));
  const result = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    const filter = filtered[y * (stride + 1)];
    for (let x = 0; x < stride; x++) {
      const position = y * stride + x;
      const left = x >= bytesPerPixel ? result[position - bytesPerPixel] : 0;
      const up = y ? result[position - stride] : 0;
      const upperLeft = y && x >= bytesPerPixel ? result[position - stride - bytesPerPixel] : 0;
      const p = left + up - upperLeft;
      const distances = [Math.abs(p - left), Math.abs(p - up), Math.abs(p - upperLeft)];
      const paeth =
        distances[0] <= distances[1] && distances[0] <= distances[2]
          ? left
          : distances[1] <= distances[2]
            ? up
            : upperLeft;
      const predictors = [0, left, up, Math.floor((left + up) / 2), paeth];
      if (filter > 4) throw new Error('Invalid PNG filter');
      result[position] = (filtered[y * (stride + 1) + 1 + x] + predictors[filter]) & 255;
    }
  }
  return result;
}
