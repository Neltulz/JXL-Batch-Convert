import { rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, resolve } from 'node:path';

export async function removeTestDirectory(directory: string): Promise<void> {
  if (dirname(resolve(directory)) !== resolve(tmpdir()) || !basename(directory).startsWith('jxl-'))
    throw new Error('Invalid test temporary directory.');
  await rm(directory, { recursive: true, force: true });
}
