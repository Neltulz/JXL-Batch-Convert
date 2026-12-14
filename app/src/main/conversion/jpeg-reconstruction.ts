import { rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { runTool } from './encoder';
import { identifyFile } from './source-identity';
import { createTemporaryDirectory } from './temporary-directory';

/** Only claim JPEG reconstruction after comparing the reconstructed original bytes. */
export async function verifyJpegReconstruction(
  jxl: string,
  decoder: string,
  expectedHash: string,
  signal: AbortSignal
): Promise<boolean> {
  const directory = await createTemporaryDirectory('jpeg');
  try {
    const reconstructed = join(directory, 'reconstructed.jpg');
    await runTool(decoder, [jxl, reconstructed], signal);
    return (await identifyFile(reconstructed, signal)).sha256 === expectedHash;
  } finally {
    if (
      dirname(resolve(directory)) !== resolve(tmpdir()) ||
      !basename(directory).startsWith('jxl-jpeg-')
    )
      throw new Error('Invalid temporary verification directory.');
    await rm(directory, { recursive: true, force: true });
  }
}
