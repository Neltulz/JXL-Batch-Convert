import { open } from 'node:fs/promises';

export interface PngMetadata {
  depth: number;
  primaries?: number;
  transfer?: number;
  hasIcc: boolean;
}
export async function readPngMetadata(file: string, signal?: AbortSignal): Promise<PngMetadata> {
  signal?.throwIfAborted();
  const handle = await open(file, 'r');
  try {
    const header = Buffer.alloc(33);
    if (
      (await handle.read(header, 0, 33, 0)).bytesRead !== 33 ||
      !header.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
    )
      throw new Error('AVIF decoder did not produce a valid PNG.');
    const result: PngMetadata = { depth: header[24], hasIcc: false };
    let position = 8;
    // Color metadata precedes image data. Seek past chunks without loading image pixels.
    for (let count = 0; count < 10000; count++) {
      signal?.throwIfAborted();
      const chunk = Buffer.alloc(8);
      if ((await handle.read(chunk, 0, 8, position)).bytesRead !== 8)
        throw new Error('Truncated PNG metadata.');
      const length = chunk.readUInt32BE(0);
      const type = chunk.toString('ascii', 4, 8);
      if (type === 'IDAT' || type === 'IEND') return result;
      if (type === 'iCCP') result.hasIcc = true;
      if (type === 'cICP') {
        if (length !== 4) throw new Error('Invalid PNG CICP metadata.');
        const color = Buffer.alloc(4);
        if (
          (await handle.read(color, 0, 4, position + 8)).bytesRead !== 4 ||
          color[2] !== 0 ||
          color[3] !== 1
        )
          throw new Error('Expected full-range RGB in the AVIF intermediate.');
        result.primaries = color[0];
        result.transfer = color[1];
      }
      position += length + 12;
    }
    throw new Error('Too many PNG metadata chunks.');
  } finally {
    await handle.close();
  }
}
