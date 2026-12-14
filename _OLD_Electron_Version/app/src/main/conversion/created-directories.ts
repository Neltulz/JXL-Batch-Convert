import { lstat, mkdir, readdir, rmdir, stat } from 'node:fs/promises';
import { dirname, resolve } from 'node:path';
import { retryLocked } from './retry';

/** Tracks only directories this operation created; cleanup never recurses into contents. */
export class CreatedDirectories {
  private readonly created = new Map<string, { dev: bigint; ino: bigint }>();
  async prepare(destination: string): Promise<void> {
    await this.ensure(resolve(dirname(destination)));
  }
  private async ensure(path: string): Promise<void> {
    try {
      const info = await stat(path);
      if (!info.isDirectory()) throw new Error(`Not a directory: ${path}`);
      return;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
    }
    const parent = dirname(path);
    if (parent === path) throw new Error(`Cannot create directory: ${path}`);
    await this.ensure(parent);
    try {
      await mkdir(path);
      const info = await lstat(path, { bigint: true });
      if (info.isDirectory() && !info.isSymbolicLink() && info.ino !== 0n)
        this.created.set(path, { dev: info.dev, ino: info.ino });
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'EEXIST' || !(await stat(path)).isDirectory())
        throw error;
    }
  }
  async cleanup(): Promise<void> {
    const entries = [...this.created.entries()].sort(([a], [b]) => b.length - a.length);
    const failures: string[] = [];
    for (const [path, identity] of entries) {
      try {
        const info = await lstat(path, { bigint: true });
        if (
          info.isDirectory() &&
          !info.isSymbolicLink() &&
          info.dev === identity.dev &&
          info.ino === identity.ino
        ) {
          if ((await readdir(path)).length) continue;
          await retryLocked(() => rmdir(path), new AbortController().signal);
        }
      } catch (error) {
        if (
          !['ENOENT', 'ENOTEMPTY', 'EEXIST'].includes((error as NodeJS.ErrnoException).code ?? '')
        )
          failures.push(`${path}: ${error instanceof Error ? error.message : 'unknown error'}`);
      }
    }
    this.created.clear();
    if (failures.length) throw new Error(`Could not remove empty folders: ${failures.join('; ')}`);
  }
}
