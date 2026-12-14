import { join, dirname } from 'node:path';
import { runTool } from './encoder';
import { identifyFile, type FileIdentity, type SourceSnapshot } from './source-identity';
import { retryLocked } from './retry';

/** Set requested filesystem dates only on the verified output, with both files guarded. */
export async function copyOutputTimes(
  source: SourceSnapshot,
  output: string,
  expected: FileIdentity,
  encoder: string,
  imageDecoder: string | undefined,
  creation: boolean,
  modified: boolean,
  signal: AbortSignal
): Promise<FileIdentity> {
  if (!creation && !modified) return expected;
  if (process.platform !== 'win32')
    throw new Error('Copying creation dates is unavailable on this platform.');
  const helper = join(
    imageDecoder ? dirname(dirname(imageDecoder)) : dirname(encoder),
    'remove-original.exe'
  );
  const id = source.identity;
  await retryLocked(async () => {
    try {
      await runTool(
        helper,
        [
          '--copy-output-times',
          source.path,
          id.device,
          id.inode,
          String(id.size),
          id.sha256,
          output,
          expected.device,
          expected.inode,
          String(expected.size),
          expected.sha256,
          creation && modified ? 'both' : creation ? 'creation' : 'modified'
        ],
        signal
      );
    } catch (error) {
      if (
        error instanceof Error &&
        /Cannot open (?:source|output) for dates \((?:5|32|33)\)/.test(error.message)
      )
        (error as NodeJS.ErrnoException).code = 'EBUSY';
      throw error;
    }
  }, signal);
  const result = await identifyFile(output, signal);
  if (
    !(['device', 'inode', 'size', 'sha256'] as const).every((key) => result[key] === expected[key])
  )
    throw new Error('Output changed while copying file dates; original retained.');
  return result;
}
