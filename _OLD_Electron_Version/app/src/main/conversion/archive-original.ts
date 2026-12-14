import { link, mkdtemp, open, rmdir, unlink, utimes, writeFile } from 'node:fs/promises';
import { basename, dirname, join } from 'node:path';
import { runTool } from './encoder';
import { archiveArguments, type ArchiveSettings } from '../../shared/archive-settings';
import { renderThumbnail } from '../previews/render-thumbnail';
import { withArchivePreviewBudget } from './archive-preview-budget';
import { previewTools } from '../previews/color-metadata';
import { identifyFile, type FileIdentity, type SourceTimes } from './source-identity';
import { retryLocked } from './retry';

/** Create one archive at the selected destination without overwriting an existing file.
 * The native removal guard independently decompresses it before removing the source. */
export async function createOriginalArchive(
  source: string,
  destination: string,
  tool: string,
  times: SourceTimes,
  signal: AbortSignal,
  settings: ArchiveSettings & { archiveThumbnail: boolean; minFreeDiskMiB?: number },
  preview?: { outputPath: string; decoder: string }
): Promise<FileIdentity> {
  for (const value of [times.accessNs, times.modifiedNs]) {
    if (
      !/^-?\d{1,19}$/.test(value) ||
      BigInt(value) < -(1n << 63n) ||
      BigInt(value) > (1n << 63n) - 1n
    )
      throw new Error('Original timestamps could not be validated; original kept.');
  }
  const directory = await mkdtemp(join(dirname(destination), '.jxl-archive-'));
  const temporary = join(directory, 'original.7z');
  const thumbnailName =
    basename(source).toLowerCase() === 'preview.jxl' ? 'image-preview.jxl' : 'preview.jxl';
  const thumbnail = join(directory, thumbnailName);
  const png = join(directory, 'thumbnail.png');
  try {
    if (settings.archiveThumbnail) {
      if (!preview) throw new Error('A JXL preview could not be generated; original kept.');
      try {
        const outputPath = preview.outputPath;
        const image = await withArchivePreviewBudget(
          outputPath,
          preview.decoder,
          settings.minFreeDiskMiB ?? 256,
          signal,
          (scratchDiskMiB) =>
            renderThumbnail(
              {
                id: 'archive-preview',
                path: outputPath,
                name: basename(outputPath),
                directory: dirname(outputPath),
                extension: '.jxl',
                size: 0
              },
              preview.decoder,
              signal,
              { maxDimension: 1600, maxBytes: 16 * 1024 * 1024, scratchDiskMiB }
            )
        );
        await writeFile(
          png,
          Buffer.from(image.dataUrl.slice('data:image/png;base64,'.length), 'base64')
        );
        await runTool(
          previewTools(preview.decoder).encoder,
          [png, thumbnail, '--distance=1', '--effort=3', '--num_threads=1'],
          signal
        );
      } catch (error) {
        if (signal.aborted) throw error;
        throw new Error(
          `Archive preview generation failed; original kept: ${error instanceof Error ? error.message : 'unknown error'}`
        );
      }
    }
    await runTool(
      tool,
      [
        'a',
        '-t7z',
        ...archiveArguments(settings),
        '-bd',
        '-sse',
        '-ssp',
        '-spd',
        temporary,
        '--',
        source,
        ...(settings.archiveThumbnail ? [thumbnail] : [])
      ],
      signal,
      2 * 60 * 60_000
    );
    await runTool(tool, ['t', '-bd', '--', temporary], signal, 2 * 60 * 60_000);
    const listing = await runTool(tool, ['l', '-slt', '-ba', '-sccUTF-8', '--', temporary], signal);
    const names = [...listing.stdout.matchAll(/^Path = (.*)\r?$/gm)].map((match) => match[1]);
    const expected = [
      basename(source),
      ...(settings.archiveThumbnail ? [thumbnailName] : [])
    ].sort();
    if (names.sort().join('\0') !== expected.join('\0'))
      throw new Error('The archive does not contain the expected files.');
    const handle = await open(temporary, 'r+');
    try {
      await handle.sync();
    } finally {
      await handle.close();
    }
    await utimes(
      temporary,
      Number(BigInt(times.accessNs)) / 1e9,
      Number(BigInt(times.modifiedNs)) / 1e9
    );
    // Hard-link publication is atomic and never replaces an occupied destination.
    await link(temporary, destination);
    return await identifyFile(destination, signal);
  } finally {
    // A cancelled conversion must still attempt cleanup. Retry transient locks,
    // but never remove unexpected files or conceal a leftover thumbnail.
    const cleanupSignal = AbortSignal.timeout(10000);
    let cleanupError: unknown;
    for (const path of [temporary, thumbnail, png]) {
      try {
        await retryLocked(() => unlink(path), cleanupSignal);
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT') cleanupError ??= error;
      }
    }
    try {
      await retryLocked(() => rmdir(directory), cleanupSignal);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') cleanupError ??= error;
    }
    if (cleanupError)
      throw new Error(
        `Archive temporary files could not be cleaned up at ${directory}; original kept.`
      );
  }
}
