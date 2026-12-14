import {
  closeSync,
  existsSync,
  fsyncSync,
  mkdirSync,
  lstatSync,
  openSync,
  readFileSync,
  readdirSync,
  renameSync,
  statSync,
  writeFileSync,
  unlinkSync
} from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { mkdir, open, rename, unlink, stat, lstat } from 'node:fs/promises';
import { randomUUID } from 'node:crypto';
import type { ArchivedQueue, ConversionResult, InputFile, Settings } from '../../shared/types';
import { settingsSchema } from '../../shared/settings-schema';
import { migrateSettings } from '../settings/migrate';
import { conversionResultsSchema } from '../../shared/results-schema';
import { colorInterpretationSchema } from '../../shared/color-interpretation';
import { fileEncodingSettingsSchema } from '../../shared/file-encoding-settings';
import { sourceIdentitySchema } from '../../shared/reviewed-source';
import { exrChannelSelectionSchema } from '../../shared/exr-selection';
import { z } from 'zod';

const schema = z
  .object({
    version: z.literal(1),
    settings: z.preprocess(migrateSettings, settingsSchema),
    files: z
      .array(
        z
          .object({
            id: z.string().uuid(),
            path: z.string().min(1).max(32767),
            name: z.string(),
            directory: z.string(),
            extension: z.string(),
            size: z.number().nonnegative(),
            relativeDirectory: z.string().optional(),
            alphaChannel: z.enum(['none', 'present']).optional(),
            colorInterpretation: colorInterpretationSchema.optional(),
            encodingOverrides: fileEncodingSettingsSchema.optional(),
            exrSelection: exrChannelSelectionSchema.optional(),
            reviewedSourceIdentity: sourceIdentitySchema.optional(),
            sourceTimes: z
              .object({
                accessNs: z.string(),
                modifiedNs: z.string(),
                inode: z.string(),
                size: z.number().nonnegative()
              })
              .strict()
              .optional()
          })
          .strict()
      )
      .max(10000),
    states: z.record(
      z.string(),
      z.enum(['pending', 'active', 'finished', 'succeeded', 'failed', 'skipped'])
    ),
    modified: z.record(z.string(), z.number()),
    results: z.record(z.string().uuid(), conversionResultsSchema.element).optional(),
    identities: z
      .record(
        z.string(),
        z
          .object({
            device: z.string(),
            inode: z.string(),
            size: z.string(),
            modified: z.string(),
            changed: z.string()
          })
          .strict()
      )
      .optional()
  })
  .strict();
type Checkpoint = z.infer<typeof schema>;

function identity(path: string) {
  const info = lstatSync(path, { bigint: true });
  if (!info.isFile() || info.isSymbolicLink() || info.ino === 0n)
    throw new Error('File identity is unavailable.');
  return {
    device: String(info.dev),
    inode: String(info.ino),
    size: String(info.size),
    modified: String(info.mtimeNs),
    changed: String(info.ctimeNs)
  };
}

/** A structured review outcome can be restored for review, never ordinary failed/active work. */
export function checkpointReviewResult(checkpoint: Checkpoint, id: string) {
  const result = checkpoint.results?.[id];
  return checkpoint.states[id] === 'failed' &&
    result?.status === 'needs-review' &&
    result.reviewIssue
    ? { ...result, reviewIssue: result.reviewIssue }
    : undefined;
}

function checkpointFileMatches(checkpoint: Checkpoint, file: InputFile): boolean {
  const saved = checkpoint.identities?.[file.id];
  if (!saved) return false;
  try {
    const current = identity(file.path);
    return (Object.keys(current) as (keyof typeof current)[]).every(
      (key) => current[key] === saved[key]
    );
  } catch {
    return false;
  }
}

/** Older checkpoints lack identity and must not automatically restore pending files. */
export function pendingFileMatches(checkpoint: Checkpoint, file: InputFile): boolean {
  return checkpoint.states[file.id] === 'pending' && checkpointFileMatches(checkpoint, file);
}

/** Interrupted entries are offered only after explicit user action and identity validation. */
export function interruptedFileMatches(checkpoint: Checkpoint, file: InputFile): boolean {
  return checkpoint.states[file.id] === 'active' && checkpointFileMatches(checkpoint, file);
}

/** Used only by explicit recovery; changed sources require renewed user approval. */
export function reviewFileMatches(checkpoint: Checkpoint, file: InputFile): boolean {
  return !!checkpointReviewResult(checkpoint, file.id) && checkpointFileMatches(checkpoint, file);
}

/** A queued file becomes active durably before work starts; active files never auto-resume. */
export class QueueCheckpoint {
  private current?: Checkpoint;
  private mutations: {
    apply: () => void;
    resolve: () => void;
    reject: (error: unknown) => void;
  }[] = [];
  private draining = false;
  private beginning = false;
  constructor(
    private readonly file: string,
    private readonly renameFile: typeof renameSync = renameSync,
    private readonly renameFileAsync: typeof rename = rename
  ) {}
  begin(files: InputFile[], settings: Settings): void {
    this.assertIdle();
    this.prepare(files, settings);
    this.write();
  }
  async beginDurably(files: InputFile[], settings: Settings): Promise<void> {
    this.assertIdle();
    this.preparePrevious(files);
    this.beginning = true;
    try {
      await this.prepareAsync(files, settings);
      await this.writeAsync();
    } finally {
      this.beginning = false;
    }
  }
  private assertIdle(): void {
    if (this.beginning || this.draining || this.mutations.length)
      throw new Error('Checkpoint writes are still in progress.');
  }
  private prepare(files: InputFile[], settings: Settings): void {
    this.preparePrevious(files);
    this.current = {
      version: 1,
      files: files.map((file) => ({ ...file })),
      settings: { ...settings },
      states: Object.fromEntries(files.map((file) => [file.id, 'pending'])),
      results: {},
      modified: Object.fromEntries(
        files.map((file) => {
          try {
            return [file.id, statSync(file.path).mtimeMs];
          } catch {
            return [file.id, -1];
          }
        })
      ),
      identities: Object.fromEntries(
        files.flatMap((file) => {
          try {
            return [[file.id, identity(file.path)]];
          } catch {
            return [];
          }
        })
      )
    };
  }
  private preparePrevious(files: InputFile[]): void {
    const previous = this.read();
    if (
      previous &&
      Object.values(previous.states).some((state) => state === 'pending' || state === 'active')
    )
      throw new Error(
        'Recover any not-started files, then archive the previous batch record before starting a new batch.'
      );
    if (!previous && existsSync(this.file))
      throw new Error(
        'The previous queue checkpoint cannot be read; preserve or remove it before starting a new batch.'
      );
    if (previous) {
      const incomingIds = new Set(files.map((file) => file.id));
      const unresolved = previous.files.filter((file) => checkpointReviewResult(previous, file.id));
      if (unresolved.some((file) => !incomingIds.has(file.id)))
        throw new Error(
          'Recover the files needing review, then archive the previous batch record before starting a different batch.'
        );
    }
    if (previous) this.archive();
  }
  /** Capture source identities with bounded asynchronous I/O, not main-thread filesystem calls. */
  private async prepareAsync(files: InputFile[], settings: Settings): Promise<void> {
    const modified: Record<string, number> = {};
    const identities: NonNullable<Checkpoint['identities']> = {};
    let next = 0;
    await Promise.all(
      Array.from({ length: Math.min(16, files.length) }, async () => {
        while (next < files.length) {
          const file = files[next++];
          try {
            modified[file.id] = (await stat(file.path)).mtimeMs;
          } catch {
            modified[file.id] = -1;
          }
          try {
            const info = await lstat(file.path, { bigint: true });
            if (!info.isFile() || info.isSymbolicLink() || info.ino === 0n) continue;
            identities[file.id] = {
              device: String(info.dev),
              inode: String(info.ino),
              size: String(info.size),
              modified: String(info.mtimeNs),
              changed: String(info.ctimeNs)
            };
          } catch {
            /* Unavailable identities must not be automatically recovered. */
          }
        }
      })
    );
    this.current = {
      version: 1,
      files: files.map((file) => ({ ...file })),
      settings: { ...settings },
      states: Object.fromEntries(files.map((file) => [file.id, 'pending'])),
      results: {},
      modified,
      identities
    };
  }

  set(id: string, state: 'active' | 'finished' | 'succeeded' | 'failed' | 'skipped'): void {
    this.assertIdle();
    if (!this.current || !(id in this.current.states)) return;
    this.current.states[id] = state;
    this.write();
  }
  record(id: string, result: ConversionResult, state?: 'succeeded' | 'failed' | 'skipped'): void {
    this.assertIdle();
    if (!this.current || !(id in this.current.states)) return;
    const validated = conversionResultsSchema.element.parse(result);
    this.current.results ??= {};
    this.current.results[id] = validated;
    if (state) this.current.states[id] = state;
    this.write();
  }
  /** Batch concurrent state updates, acknowledging each only after the snapshot is durable. */
  setDurably(
    id: string,
    state: 'active' | 'finished' | 'succeeded' | 'failed' | 'skipped'
  ): Promise<void> {
    return this.enqueue(() => {
      if (this.current && Object.hasOwn(this.current.states, id)) this.current.states[id] = state;
    });
  }
  recordDurably(
    id: string,
    result: ConversionResult,
    state?: 'succeeded' | 'failed' | 'skipped'
  ): Promise<void> {
    const validated = conversionResultsSchema.element.parse(result);
    return this.enqueue(() => {
      if (!this.current || !Object.hasOwn(this.current.states, id)) return;
      this.current.results ??= {};
      this.current.results[id] = validated;
      if (state) this.current.states[id] = state;
    });
  }
  private enqueue(apply: () => void): Promise<void> {
    if (this.beginning)
      return Promise.reject(new Error('Checkpoint writes are still in progress.'));
    return new Promise((resolve, reject) => {
      this.mutations.push({ apply, resolve, reject });
      if (!this.draining) {
        this.draining = true;
        setImmediate(() => void this.drain());
      }
    });
  }
  private async drain(): Promise<void> {
    try {
      while (this.mutations.length) {
        const batch = this.mutations.splice(0);
        try {
          for (const mutation of batch) mutation.apply();
          await this.writeAsync();
          for (const mutation of batch) mutation.resolve();
        } catch (error) {
          for (const mutation of batch) mutation.reject(error);
        }
      }
    } finally {
      this.draining = false;
      if (this.mutations.length) {
        this.draining = true;
        setImmediate(() => void this.drain());
      }
    }
  }
  private async writeAsync(): Promise<void> {
    if (!this.current) return;
    // Serialize a point-in-time snapshot before yielding; queued mutations are not
    // applied until this exact snapshot has either committed or failed.
    const snapshot = JSON.stringify(this.current);
    await mkdir(dirname(this.file), { recursive: true });
    const temp = `${this.file}.${randomUUID()}.tmp`;
    let created = false;
    try {
      const handle = await open(temp, 'wx');
      created = true;
      try {
        await handle.writeFile(snapshot);
        await handle.sync();
      } finally {
        await handle.close();
      }
      if (this.renameFile === renameSync) await this.renameFileAsync(temp, this.file);
      else this.renameFile(temp, this.file);
      created = false;
    } finally {
      if (created) await unlink(temp).catch(() => {});
    }
  }
  read(): Checkpoint | undefined {
    if (!existsSync(this.file)) return undefined;
    try {
      return schema.parse(JSON.parse(readFileSync(this.file, 'utf8')));
    } catch {
      return undefined;
    }
  }
  /** Report why a checkpoint is unreadable without exposing its file contents. */
  inspect(issuesOnly = false): {
    path: string;
    status: 'missing' | 'valid' | 'invalid';
    sizeBytes?: number;
    detail?: string;
    stateCounts?: Record<string, number>;
    recentResults?: { name: string; status: string; message?: string }[];
  } {
    if (!existsSync(this.file)) return { path: this.file, status: 'missing' };
    try {
      const sizeBytes = statSync(this.file).size;
      const parsed = schema.safeParse(JSON.parse(readFileSync(this.file, 'utf8')));
      if (!parsed.success)
        return {
          path: this.file,
          status: 'invalid',
          sizeBytes,
          detail: parsed.error.issues
            .slice(0, 20)
            .map((issue) => `${issue.path.join('.') || 'root'}: ${issue.message}`)
            .join('; ')
        };
      const stateCounts: Record<string, number> = {};
      for (const state of Object.values(parsed.data.states))
        stateCounts[state] = (stateCounts[state] ?? 0) + 1;
      const recentResults = Object.values(parsed.data.results ?? {})
        .filter(
          (result) =>
            !issuesOnly ||
            ['error', 'needs-review'].includes(result.status) ||
            ['blocked', 'failed'].includes(result.original?.status ?? '')
        )
        .slice(-20)
        .map((result) => ({
          name: result.name.slice(0, 300),
          status: issuesOnly && result.status === 'success' ? 'warning' : result.status,
          ...((
            issuesOnly && result.status === 'success' ? result.original?.message : result.message
          )
            ? {
                message: (issuesOnly && result.status === 'success'
                  ? result.original!.message
                  : result.message)!.slice(0, 1000)
              }
            : {})
        }));
      return { path: this.file, status: 'valid', sizeBytes, stateCounts, recentResults };
    } catch (error) {
      return {
        path: this.file,
        status: 'invalid',
        detail: error instanceof Error ? error.message : 'Unable to read checkpoint.'
      };
    }
  }
  archives(): ArchivedQueue[] {
    const directory = dirname(this.file);
    if (!existsSync(directory)) return [];
    const prefix = `${basename(this.file)}.archived-`;
    return readdirSync(directory, { withFileTypes: true })
      .filter(
        (entry) => entry.isFile() && entry.name.startsWith(prefix) && entry.name.endsWith('.json')
      )
      .map((entry) => {
        const path = join(directory, entry.name);
        try {
          const checkpoint = schema.parse(JSON.parse(readFileSync(path, 'utf8')));
          return {
            path,
            results: Object.values(checkpoint.results ?? {}),
            files: checkpoint.files.flatMap((file) => {
              const state = checkpoint.states[file.id];
              return state === 'pending' || state === 'active' ? [{ path: file.path, state }] : [];
            })
          };
        } catch {
          return { path, files: [], unreadable: true };
        }
      });
  }
  archive(): string | undefined {
    this.assertIdle();
    if (!existsSync(this.file)) return undefined;
    const archived = `${this.file}.archived-${randomUUID()}.json`;
    this.renameFile(this.file, archived);
    this.current = undefined;
    return archived;
  }
  private write(): void {
    if (!this.current) return;
    mkdirSync(dirname(this.file), { recursive: true });
    const temp = `${this.file}.${randomUUID()}.tmp`;
    const fd = openSync(temp, 'wx');
    try {
      writeFileSync(fd, JSON.stringify(this.current));
      fsyncSync(fd);
    } finally {
      closeSync(fd);
    }
    try {
      this.renameFile(temp, this.file);
    } catch (error) {
      // This exact temporary file was created by this write; the previous checkpoint stays intact.
      try {
        unlinkSync(temp);
      } catch {
        /* Preserve uncertain files. */
      }
      throw error;
    }
  }
}
