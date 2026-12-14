/** Attach explicit color signaling to a small, full-range RGB preview. */
export function tagHdrPng(png: Buffer, primaries: number, transfer: number): Buffer {
  if (png.length < 33 || png.toString('ascii', 12, 16) !== 'IHDR' || png[24] !== 16)
    throw new Error('Expected 16-bit preview PNG.');
  const payload = Buffer.from([primaries, transfer, 0, 1]);
  const chunk = Buffer.alloc(16);
  chunk.writeUInt32BE(4);
  chunk.write('cICP', 4);
  payload.copy(chunk, 8);
  let crc = 0xffffffff;
  for (const byte of chunk.subarray(4, 12)) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  chunk.writeUInt32BE((crc ^ 0xffffffff) >>> 0, 12);
  const parts = [png.subarray(0, 33), chunk];
  for (let offset = 33; offset < png.length;) {
    const length = png.readUInt32BE(offset);
    const end = offset + length + 12;
    if (end > png.length) throw new Error('Truncated preview PNG.');
    const type = png.toString('ascii', offset + 4, offset + 8);
    if (!['cICP', 'iCCP', 'sRGB', 'gAMA', 'cHRM'].includes(type))
      parts.push(png.subarray(offset, end));
    offset = end;
  }
  return Buffer.concat(parts);
}
