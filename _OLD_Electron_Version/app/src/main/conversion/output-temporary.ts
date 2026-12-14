import { lstat, mkdir, open, readdir, readFile, rename, unlink } from 'node:fs/promises';
import { basename, dirname, isAbsolute, join } from 'node:path';
import { randomUUID } from 'node:crypto';
import { runTool } from './encoder';

interface OwnedRecord {
  version: 1;
  id: string;
  path: string;
  pid: number;
  device: string;
  inode: string;
  createdMs: string;
  recordedAt: number;
}
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** Ownership is recorded before the encoder starts; cleanup never searches output folders. */
export class OutputTemporaryStore {
  constructor(
    private readonly directory: string,
    private readonly helper: string
  ) {}

  async create(destinationDirectory: string): Promise<OwnedOutputTemporary> {
    const id = randomUUID();
    const path = join(destinationDirectory, `.jxl-${id}.tmp.jxl`);
    const file = await open(path, 'wx');
    try {
      const info = await file.stat({ bigint: true });
      if (!info.isFile() || info.ino === 0n || info.dev === 0n)
        throw new Error('Output temporary file identity is unavailable.');
      const record: OwnedRecord = {
        version: 1,
        id,
        path,
        pid: process.pid,
        device: String(info.dev),
        inode: String(info.ino),
        createdMs: String(info.birthtimeNs / 1000000n),
        recordedAt: Date.now()
      };
      await mkdir(this.directory, { recursive: true });
      const fragment = join(this.directory, `${id}.new`);
      const journal = await open(fragment, 'wx');
      try {
        await journal.writeFile(JSON.stringify(record));
        await journal.sync();
      } finally {
        await journal.close();
      }
      await rename(fragment, join(this.directory, `${id}.json`));
      const directory = await open(this.directory, 'r').catch(() => undefined);
      if (directory) {
        try {
          await directory.sync().catch(() => {});
        } finally {
          await directory.close();
        }
      }
      return new OwnedOutputTemporary(record, this.directory, this.helper);
    } finally {
      await file.close().catch(() => {});
    }
  }

  async cleanup(): Promise<void> {
    let names: string[];
    try {
      names = await readdir(this.directory);
    } catch {
      return;
    }
    for (const name of names) {
      const id = name.endsWith('.json') ? name.slice(0, -5) : '';
      if (!uuid.test(id)) continue;
      try {
        const recordPath = join(this.directory, name);
        const info = await lstat(recordPath);
        if (!info.isFile() || info.isSymbolicLink() || info.size > 4096) continue;
        const data = await readFile(recordPath, 'utf8');
        if (data.length > 4096) continue;
        const record = JSON.parse(data) as OwnedRecord;
        if (
          record.version !== 1 ||
          record.id !== id ||
          !isAbsolute(record.path) ||
          basename(record.path) !== `.jxl-${id}.tmp.jxl` ||
          !Number.isInteger(record.pid) ||
          record.pid <= 0 ||
          !Number.isFinite(record.recordedAt) ||
          record.recordedAt > Date.now() - 7 * 86400000 ||
          !/^\d+$/.test(record.device) ||
          record.device === '0' ||
          !/^\d+$/.test(record.inode) ||
          record.inode === '0' ||
          !/^\d+$/.test(record.createdMs)
        )
          continue;
        try {
          process.kill(record.pid, 0);
          continue;
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code !== 'ESRCH') continue;
        }
        await new OwnedOutputTemporary(record, this.directory, this.helper).dispose();
      } catch {
        /* Retain uncertain records and files. */
      }
    }
  }
}
export class OwnedOutputTemporary {
  constructor(
    private readonly record: OwnedRecord,
    private readonly directory: string,
    private readonly helper: string
  ) {}
  get path(): string {
    return this.record.path;
  }
  async dispose(): Promise<void> {
    try {
      await runTool(
        this.helper,
        [this.path, this.record.device, this.record.inode, this.record.createdMs],
        AbortSignal.timeout(30000)
      );
    } catch (error) {
      // A committed output no longer has a temporary name. Never delete by path
      // if the identity helper cannot prove ownership.
      try {
        await lstat(this.path);
        throw error;
      } catch (check) {
        if ((check as NodeJS.ErrnoException).code !== 'ENOENT') throw check;
      }
    }
    await unlink(join(this.directory, `${this.record.id}.json`));
  }
}
