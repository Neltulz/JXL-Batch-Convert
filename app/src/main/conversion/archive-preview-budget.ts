import { statfs } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { runTool } from './encoder';
import { previewTools } from '../previews/color-metadata';

let previous: Promise<void> = Promise.resolve();
/** Bound archive-preview scratch use and prevent several large previews competing at once. */
export async function withArchivePreviewBudget<T>(
  output: string,
  decoder: string,
  reserveMiB: number,
  signal: AbortSignal,
  run: (diskMiB: number) => Promise<T>
): Promise<T> {
  const wait = previous;
  let release!: () => void;
  previous = new Promise<void>((resolve) => {
    release = resolve;
  });
  try {
    await wait;
    signal.throwIfAborted();
    const info = await runTool(previewTools(decoder).inspector, ['-v', output], signal);
    const dimensions = (info.stdout + info.stderr).match(
      /JPEG XL (?:image|animation)[^\n]*?\b(\d+)x(\d+)\b/i
    );
    const pixels = dimensions ? Number(dimensions[1]) * Number(dimensions[2]) : 0;
    const estimated =
      Number.isSafeInteger(pixels) && pixels > 0 ? Math.ceil((pixels * 80) / 1024 ** 2) : 8192;
    const diskMiB = Math.max(256, Math.min(8192, estimated));
    const volume = await statfs(tmpdir());
    if (volume.bavail * volume.bsize < (diskMiB + reserveMiB) * 1024 ** 2)
      throw new Error(
        `Not enough temporary disk space for the archive preview (${diskMiB} MiB scratch plus ${reserveMiB} MiB reserve).`
      );
    return await run(diskMiB);
  } finally {
    release();
  }
}
