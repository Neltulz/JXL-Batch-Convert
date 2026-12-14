import { createHash } from 'node:crypto';
import { lstat, open, realpath, type FileHandle } from 'node:fs/promises';
import type { BigIntStats } from 'node:fs';
import { resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { ConversionCancelled } from './encoder';
import type { SourceIdentity } from '../../shared/types';

export type FileIdentity = SourceIdentity;
export interface SourceTimes {
  accessNs: string;
  modifiedNs: string;
}
function attributes(info: BigIntStats): Omit<FileIdentity, 'sha256'> {
  return {
    device: String(info.dev),
    inode: String(info.ino),
    size: Number(info.size),
    modified: String(info.mtimeNs),
    changed: String(info.ctimeNs)
  };
}
export function sameIdentity(a: FileIdentity, b: FileIdentity): boolean {
  return (
    a.device === b.device &&
    a.inode === b.inode &&
    a.size === b.size &&
    a.modified === b.modified &&
    a.changed === b.changed &&
    a.sha256 === b.sha256
  );
}
/** Compare verified output content and identity while allowing metadata-only change-time updates. */
export function sameVerifiedOutput(a: FileIdentity, b: FileIdentity): boolean {
  return (
    a.device === b.device &&
    a.inode === b.inode &&
    a.size === b.size &&
    a.modified === b.modified &&
    a.sha256 === b.sha256
  );
}
/** Keep this handle open throughout conversion; a pathname alone cannot identify an original. */
export class SourceSnapshot {
  private constructor(
    readonly path: string,
    readonly identity: FileIdentity,
    readonly times: SourceTimes,
    private readonly handle: FileHandle
  ) {}
  static async capture(path: string, signal: AbortSignal): Promise<SourceSnapshot> {
    const canonical = await realpath(path);
    if (
      canonical.toLowerCase() !== resolve(path).toLowerCase() ||
      (await lstat(path)).isSymbolicLink()
    )
      throw new Error('Source identity is uncertain: add the actual file instead of an alias.');
    const handle = await open(path, 'r');
    try {
      const before = await handle.stat({ bigint: true });
      const identity = await fingerprintFile(handle, signal);
      if (!identity.inode || identity.inode === '0')
        throw new Error('Source file identity is unavailable.');
      return new SourceSnapshot(
        path,
        identity,
        { accessNs: String(before.atimeNs), modifiedNs: identity.modified },
        handle
      );
    } catch (error) {
      await handle.close();
      throw error;
    }
  }
  async assertUnchanged(signal: AbortSignal): Promise<void> {
    if (signal.aborted) throw new ConversionCancelled();
    const held = await fingerprintFile(this.handle, signal);
    if (!sameIdentity(this.identity, held))
      throw new Error('Source changed during conversion; original left untouched.');
    const current = await SourceSnapshot.capture(this.path, signal);
    try {
      if (!sameIdentity(this.identity, current.identity))
        throw new Error('Source was replaced during conversion; original left untouched.');
    } finally {
      await current.close();
    }
  }
  close(): Promise<void> {
    return this.handle.close();
  }
}
export async function fingerprintFile(
  handle: FileHandle,
  signal: AbortSignal
): Promise<FileIdentity> {
  const buffer = Buffer.allocUnsafe(256 * 1024);
  for (let attempt = 0; attempt < 3; attempt++) {
    if (signal.aborted) throw new ConversionCancelled();
    const before = await handle.stat({ bigint: true });
    if (!before.isFile()) throw new Error('The source is not a regular file.');
    const hash = createHash('sha256');
    let position = 0;
    while (true) {
      if (signal.aborted) throw new ConversionCancelled();
      const { bytesRead } = await handle.read(buffer, 0, buffer.length, position);
      if (!bytesRead) break;
      hash.update(buffer.subarray(0, bytesRead));
      position += bytesRead;
    }
    const after = await handle.stat({ bigint: true });
    if (
      JSON.stringify(attributes(before)) === JSON.stringify(attributes(after)) &&
      BigInt(position) === after.size
    )
      return { ...attributes(after), sha256: hash.digest('hex') };
    if (attempt < 2) {
      try {
        await delay(100 * (attempt + 1), undefined, { signal });
      } catch (error) {
        if (signal.aborted) throw new ConversionCancelled();
        throw error;
      }
    }
  }
  throw new Error('File changed while its identity was being checked after 3 attempts.');
}
export async function identifyFile(path: string, signal: AbortSignal): Promise<FileIdentity> {
  const snapshot = await SourceSnapshot.capture(path, signal);
  try {
    return snapshot.identity;
  } finally {
    await snapshot.close();
  }
}
