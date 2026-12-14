export function pngChunk(type: string, payload: Buffer): Buffer {
  const result = Buffer.alloc(payload.length + 12);
  result.writeUInt32BE(payload.length);
  result.write(type, 4, 'ascii');
  payload.copy(result, 8);
  let crc = 0xffffffff;
  for (const byte of result.subarray(4, -4)) {
    crc ^= byte;
    for (let i = 0; i < 8; i++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  result.writeUInt32BE((crc ^ 0xffffffff) >>> 0, result.length - 4);
  return result;
}
export function withSrgbChunk(png: Buffer): Buffer {
  return Buffer.concat([png.subarray(0, 33), pngChunk('sRGB', Buffer.from([0])), png.subarray(33)]);
}
