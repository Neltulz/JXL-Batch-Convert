import {
  lstat,
  mkdir,
  open,
  readdir,
  readFile,
  rename,
  stat,
  unlink,
  writeFile
} from 'node:fs/promises';
import { join } from 'node:path';
import { randomUUID } from 'node:crypto';
import type { OriginalReview, Settings } from '../../shared/types';
import { identifyFile, sameIdentity, type FileIdentity, type SourceTimes } from './source-identity';
import { settingsSchema } from '../../shared/settings-schema';
import { migrateSettings } from '../settings/migrate';

export interface OriginalRecord extends OriginalReview {
  version: 1;
  settings: Settings;
  sourceIdentity?: FileIdentity;
  outputIdentity?: FileIdentity;
  stagedIdentity?: FileIdentity;
  archiveIdentity?: FileIdentity;
  sourceTimes?: SourceTimes;
  conversion: 'encoding' | 'committed' | 'failed' | 'cancelled';
  action: 'keep' | 'move' | 'archive' | 'recycle' | 'delete';
  /** User's chosen normal action before safety overrides, used only to place archives. */
  archiveOriginalAction?: Settings['originalAction'];
  phase: 'planned' | 'verified' | 'action-intent' | 'destination-written' | 'complete';
  updatedAt: string;
}
export function reviewOf(record: OriginalRecord): OriginalReview {
  return {
    id: record.id,
    fileId: record.fileId,
    sourcePath: record.sourcePath,
    outputPath: record.outputPath,
    destinationPath: record.destinationPath,
    ...(record.action === 'recycle' && record.stagedIdentity
      ? { stagingPath: record.destinationPath }
      : {}),
    status: record.status,
    reasons: record.reasons,
    message: record.message
  };
}
/** One atomic, fsynced record per file; interrupted originals actions are never replayed. */
export class OriginalJournal {
  constructor(
    private readonly directory: string,
    private readonly recoverStagingDirectory?: (
      source: string,
      destination: string
    ) => Promise<void>
  ) {}
  async read(id: string, reviewKept = false): Promise<OriginalRecord> {
    if (!/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(id))
      throw new Error('Invalid conversion journal identifier.');
    const path = join(this.directory, `${id}.json`);
    if ((await stat(path)).size > 1024 * 1024) throw new Error('Invalid recovery record.');
    const record = JSON.parse(await readFile(path, 'utf8')) as OriginalRecord;
    if (
      record.version !== 1 ||
      record.id !== id ||
      typeof record.fileId !== 'string' ||
      typeof record.sourcePath !== 'string' ||
      typeof record.outputPath !== 'string' ||
      record.conversion !== 'committed' ||
      !record.sourceIdentity ||
      !record.outputIdentity ||
      !Array.isArray(record.reasons) ||
      !record.reasons.every((item) => typeof item === 'string') ||
      (!['move', 'archive', 'recycle', 'delete'].includes(record.action) &&
        !(
          reviewKept &&
          record.action === 'keep' &&
          record.status === 'kept' &&
          record.reasons.length > 0
        )) ||
      (record.phase === 'complete' &&
        ['moved', 'archived', 'recycled', 'deleted'].includes(record.status))
    )
      throw new Error('This record cannot authorize an original-file retry.');
    const migrated = migrateSettings({
      ...record.settings,
      originalAction: record.archiveOriginalAction ?? record.settings.originalAction
    }) as Settings;
    record.settings = settingsSchema.parse({
      ...migrated,
      originalAction: record.settings.originalAction
    });
    return record;
  }
  async write(record: OriginalRecord): Promise<void> {
    if (!/^[0-9a-f-]{36}$/i.test(record.id))
      throw new Error('Invalid conversion journal identifier.');
    await mkdir(this.directory, { recursive: true });
    const temporary = join(this.directory, `${record.id}.${randomUUID()}.tmp`);
    const handle = await open(temporary, 'wx');
    try {
      await handle.writeFile(JSON.stringify({ ...record, updatedAt: new Date().toISOString() }));
      await handle.sync();
    } finally {
      await handle.close();
    }
    await rename(temporary, join(this.directory, `${record.id}.json`));
    // Windows cannot fsync a directory. The file is flushed before the atomic rename.
    const directory = await open(this.directory, 'r').catch(() => undefined);
    if (directory) {
      try {
        await directory.sync().catch(() => {});
      } finally {
        await directory.close();
      }
    }
  }
  /** Record acknowledgement separately; the recovery journal and source files remain intact. */
  async dismiss(ids: string[]): Promise<void> {
    if (
      !ids.every((id) => /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(id))
    )
      throw new Error('Invalid conversion journal identifier.');
    await mkdir(this.directory, { recursive: true });
    for (const id of ids) {
      try {
        await writeFile(join(this.directory, `${id}.dismissed`), 'dismissed', { flag: 'wx' });
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error;
      }
    }
  }
  async recover(): Promise<OriginalReview[]> {
    let names: string[];
    try {
      names = await readdir(this.directory);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return [];
      throw error;
    }
    await this.cleanupSupersededTemps(names);
    const reviews: OriginalReview[] = [];
    for (const name of names.filter((name) => /^[0-9a-f-]{36}\.json$/i.test(name))) {
      try {
        const path = join(this.directory, name);
        if ((await stat(path)).size > 1024 * 1024) continue;
        const record: OriginalRecord = JSON.parse(await readFile(path, 'utf8'));
        if (
          record.version !== 1 ||
          typeof record.id !== 'string' ||
          typeof record.fileId !== 'string' ||
          typeof record.sourcePath !== 'string' ||
          typeof record.outputPath !== 'string' ||
          !Array.isArray(record.reasons) ||
          !record.reasons.every((item) => typeof item === 'string') ||
          typeof record.message !== 'string'
        )
          continue;
        let stagingRecoveryWarning = '';
        if (
          record.action === 'recycle' &&
          record.conversion === 'committed' &&
          typeof record.destinationPath === 'string' &&
          this.recoverStagingDirectory
        ) {
          try {
            await this.recoverStagingDirectory(record.sourcePath, record.destinationPath);
          } catch {
            stagingRecoveryWarning =
              ' Staging directory permissions could not be recovered automatically; retained all files for review.';
          }
        }
        if (record.phase === 'complete' && record.status === 'kept' && !record.reasons.length)
          continue;
        if (names.includes(`${record.id}.dismissed`)) continue;
        const review = reviewOf(record);
        if (record.phase !== 'complete') {
          review.status = 'pending';
          const source = await matches(record.sourcePath, record.sourceIdentity);
          const destination =
            record.destinationPath &&
            (await matches(
              record.destinationPath,
              record.action === 'archive' ? record.archiveIdentity : record.sourceIdentity,
              true
            ));
          if (record.action === 'recycle' && record.destinationPath && record.sourceIdentity) {
            try {
              const staged = await identifyFile(record.destinationPath, AbortSignal.timeout(30000));
              if (
                (['device', 'inode', 'size', 'sha256'] as const).every(
                  (key) => staged[key] === record.sourceIdentity![key]
                )
              )
                review.stagingPath = record.destinationPath;
            } catch {
              /* An uncertain staging path cannot update queue locations. */
            }
          }
          const output = await matches(record.outputPath, record.outputIdentity);
          review.message =
            `Recovery review: source ${source ? 'matches' : 'missing or changed'}; ` +
            `output ${output ? 'matches' : 'unverified'}${record.destinationPath ? `; preserved destination ${destination ? 'matches' : 'missing or changed'}` : ''}. ` +
            'No original-file action was resumed. Revalidate files before any manual retry.';
        }
        review.message += stagingRecoveryWarning;
        reviews.push(review);
      } catch {
        /* An unreadable record cannot authorize any filesystem action. */
      }
    }
    return reviews;
  }
  /** Remove only stale journal fragments superseded by a completed, matching record. */
  private async cleanupSupersededTemps(names: string[]): Promise<void> {
    const uuid = '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}';
    const pattern = new RegExp(`^(${uuid})\\.(${uuid})\\.tmp$`, 'i');
    const cutoff = Date.now() - 7 * 24 * 60 * 60 * 1000;
    for (const name of names) {
      const match = pattern.exec(name);
      if (!match) continue;
      try {
        const temp = join(this.directory, name);
        const tempInfo = await lstat(temp);
        if (
          !tempInfo.isFile() ||
          tempInfo.isSymbolicLink() ||
          tempInfo.size > 1024 * 1024 ||
          tempInfo.mtimeMs > cutoff
        )
          continue;
        const final = join(this.directory, `${match[1]}.json`);
        const finalInfo = await lstat(final);
        if (!finalInfo.isFile() || finalInfo.isSymbolicLink() || finalInfo.size > 1024 * 1024)
          continue;
        const old = JSON.parse(await readFile(temp, 'utf8')) as OriginalRecord;
        const current = JSON.parse(await readFile(final, 'utf8')) as OriginalRecord;
        if (
          old.version !== 1 ||
          current.version !== 1 ||
          old.id !== match[1] ||
          current.id !== match[1] ||
          current.phase !== 'complete'
        )
          continue;
        await unlink(temp);
      } catch {
        // Retain unrecognized, active, missing, or unreadable fragments for review.
      }
    }
  }
}
async function matches(
  path: string,
  expected: FileIdentity | undefined,
  contentOnly = false
): Promise<boolean> {
  if (!expected) return false;
  try {
    const actual = await identifyFile(path, AbortSignal.timeout(30000));
    return contentOnly
      ? actual.size === expected.size && actual.sha256 === expected.sha256
      : sameIdentity(actual, expected);
  } catch {
    return false;
  }
}
