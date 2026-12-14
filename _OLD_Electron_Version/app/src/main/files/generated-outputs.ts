import {
  closeSync,
  existsSync,
  fstatSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  writeFileSync
} from 'node:fs';
import { dirname, isAbsolute, resolve } from 'node:path';
import type { FileIdentity } from '../conversion/source-identity';

type Attributes = Pick<FileIdentity, 'device' | 'inode' | 'size' | 'modified' | 'changed'>;
/** The inventory is advisory: uncertain, replaced, or unreadable files remain eligible inputs. */
export class GeneratedOutputs {
  private entries = new Map<string, Attributes>();
  constructor(private readonly file: string) {
    if (!existsSync(file)) return;
    let contents: string;
    try {
      contents = readFileSync(file, 'utf8');
    } catch {
      return;
    }
    for (const line of contents.split('\n')) {
      try {
        const item: unknown = JSON.parse(line);
        if (!item || typeof item !== 'object') continue;
        const record = item as Record<string, unknown>;
        if (
          typeof record.path !== 'string' ||
          !isAbsolute(record.path) ||
          typeof record.device !== 'string' ||
          typeof record.inode !== 'string' ||
          record.inode === '0' ||
          typeof record.size !== 'number' ||
          typeof record.modified !== 'string' ||
          typeof record.changed !== 'string'
        )
          continue;
        this.entries.set(resolve(record.path).toLowerCase(), {
          device: record.device,
          inode: record.inode,
          size: record.size,
          modified: record.modified,
          changed: record.changed
        });
      } catch {
        /* Ignore an incomplete or invalid record. */
      }
    }
  }
  record(path: string, identity: FileIdentity): void {
    if (!isAbsolute(path) || !identity.inode || identity.inode === '0')
      throw new Error('Output identity is unavailable.');
    const key = resolve(path).toLowerCase();
    mkdirSync(dirname(this.file), { recursive: true });
    const fd = openSync(this.file, 'a');
    try {
      writeFileSync(fd, '\n' + JSON.stringify({ path: key, ...identity }) + '\n');
      fsyncSync(fd);
    } finally {
      closeSync(fd);
    }
    this.entries.set(key, identity);
  }
  contains(path: string): boolean {
    const saved = this.entries.get(resolve(path).toLowerCase());
    if (!saved) return false;
    try {
      if (lstatSync(path).isSymbolicLink()) return false;
      const fd = openSync(path, 'r');
      let current;
      try {
        current = fstatSync(fd, { bigint: true });
      } finally {
        closeSync(fd);
      }
      return (
        current.isFile() &&
        current.ino !== 0n &&
        String(current.dev) === saved.device &&
        String(current.ino) === saved.inode &&
        Number(current.size) === saved.size &&
        String(current.mtimeNs) === saved.modified &&
        String(current.ctimeNs) === saved.changed
      );
    } catch {
      return false;
    }
  }
}
