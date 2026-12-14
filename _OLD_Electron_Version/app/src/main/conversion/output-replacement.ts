import { constants } from 'node:fs';
import { copyFile, open } from 'node:fs/promises';
import { dirname } from 'node:path';
import { statfs } from 'node:fs/promises';
import { runTool, ConversionCancelled } from './encoder';
import {
  identifyFile,
  sameIdentity,
  sameVerifiedOutput,
  type FileIdentity
} from './source-identity';
import { retryLocked } from './retry';

export interface VerifiedFile {
  path: string;
  identity: FileIdentity;
}

/** Delete only the file identified through the helper's exclusive handle. */
export async function removeVerifiedFile(
  helper: string,
  source: VerifiedFile,
  output: VerifiedFile,
  signal: AbortSignal,
  preserved?: VerifiedFile
): Promise<void> {
  const argumentsFor = (file: VerifiedFile): string[] => [
    file.path,
    file.identity.device,
    file.identity.inode,
    String(file.identity.size),
    file.identity.sha256
  ];
  await retryLocked(async () => {
    try {
      await runTool(
        helper,
        [
          ...argumentsFor(source),
          ...argumentsFor(output),
          ...(preserved ? argumentsFor(preserved) : [])
        ],
        signal
      );
    } catch (error) {
      if (
        error instanceof Error &&
        /Cannot exclusively open (?:source|verified output|preserved original) \((32|33)\)/.test(
          error.message
        )
      )
        (error as NodeJS.ErrnoException).code = 'EBUSY';
      throw error;
    }
  }, signal);
}

async function flush(path: string): Promise<void> {
  const handle = await open(path, 'r+');
  try {
    await handle.sync();
  } finally {
    await handle.close();
  }
}

/**
 * Keep a durable copy before removing the expected old output. The final publish
 * must be no-clobber: an external replacement is never rolled back or overwritten.
 */
export async function replaceVerifiedOutput(
  temporary: string,
  destination: string,
  expected: FileIdentity,
  verifiedOutput: FileIdentity,
  backup: string,
  helper: string,
  keepBackup: boolean,
  minFreeDiskMiB: number,
  signal: AbortSignal,
  publish: (temporary: string, destination: string) => Promise<void>
): Promise<string | undefined> {
  if (process.platform !== 'win32' || !helper)
    throw new Error('Safe output replacement is unavailable; existing output retained.');
  if (!sameIdentity(expected, await identifyFile(destination, signal)))
    throw new Error('Output destination changed since planning; existing file retained.');
  const output = { path: temporary, identity: verifiedOutput };
  if (!sameVerifiedOutput(verifiedOutput, await identifyFile(temporary, signal)))
    throw new Error('Verified output changed before replacement; existing output retained.');
  const volume = await statfs(dirname(backup));
  if (volume.bavail * volume.bsize < expected.size + minFreeDiskMiB * 1024 ** 2)
    throw new Error(
      'Insufficient free disk space to preserve the existing output before replacement.'
    );
  // COPYFILE_EXCL protects a backup created externally after planning.
  await retryLocked(() => copyFile(destination, backup, constants.COPYFILE_EXCL), signal);
  let preserved: VerifiedFile | undefined;
  let removalStarted = false;
  try {
    preserved = { path: backup, identity: await identifyFile(backup, signal) };
    if (preserved.identity.size !== expected.size || preserved.identity.sha256 !== expected.sha256)
      throw new Error('Existing output changed while its recovery copy was being written.');
    await flush(backup);
    await flush(temporary);
    if (signal.aborted) throw new ConversionCancelled();
    removalStarted = true;
    await removeVerifiedFile(
      helper,
      { path: destination, identity: expected },
      output,
      signal,
      preserved
    );
    if (signal.aborted) throw new ConversionCancelled();
    await publish(temporary, destination);
    if (keepBackup) return backup;
    // Cleanup is also identity checked; an externally replaced backup is retained.
    try {
      const published = { path: destination, identity: await identifyFile(destination, signal) };
      const fields = ['device', 'inode', 'size', 'modified', 'sha256'] as const;
      if (!fields.every((key) => published.identity[key] === output.identity[key])) return backup;
      await removeVerifiedFile(helper, preserved, published, signal);
      return undefined;
    } catch {
      return backup;
    }
  } catch (error) {
    let restored = false;
    if (removalStarted && preserved) {
      try {
        // Recovery must still run after user cancellation. The helper locks the
        // exact backup and refuses to overwrite any destination created since.
        await runTool(
          helper,
          [
            '--restore',
            preserved.path,
            preserved.identity.device,
            preserved.identity.inode,
            String(preserved.identity.size),
            preserved.identity.sha256,
            destination
          ],
          AbortSignal.timeout(30000)
        );
        restored = true;
      } catch {
        // Occupied destinations and uncertain backups remain untouched.
      }
    }
    throw new Error(
      `${error instanceof Error ? error.message : 'Output replacement failed.'} ` +
        (restored ? 'The previous output was restored to its original location. ' : '') +
        `The existing output recovery copy was retained at ${backup}.`,
      { cause: error }
    );
  }
}
