import { realpath, stat } from 'node:fs/promises';
import type { InputFile } from '../../shared/types';
import { inspectionFailure } from './failure-message';

export interface InspectionResult<T> {
  value: T | null;
  error?: string;
}
interface Work<T> {
  file: InputFile;
  key: string;
  finish: (result: InspectionResult<T>) => void;
}
/** Catalog-only, bounded source reads shared by thumbnail and metadata workers. */
export class SourceInspectionService<T> {
  private cache = new Map<string, { result: InspectionResult<T>; expires: number }>();
  private pending = new Map<string, Promise<InspectionResult<T>>>();
  private queue: Work<T>[] = [];
  private controllers = new Map<AbortController, Work<T>>();
  private disposed = false;
  private blocked = new Set<string>();
  private active = new Map<string, Set<Promise<InspectionResult<T>>>>();
  constructor(
    private readonly resolve: (id: string) => InputFile,
    private readonly inspect: (file: InputFile, signal: AbortSignal) => Promise<T>,
    private readonly concurrency: number,
    private readonly kind: 'Preview' | 'Metadata',
    private readonly timeoutMs = 12000
  ) {}
  private unavailable(reason: string): InspectionResult<T> {
    return { value: null, error: `${this.kind} ${reason}` };
  }
  async quiesce(id: string): Promise<() => void> {
    this.blocked.add(id);
    for (const [controller, work] of this.controllers) if (work.file.id === id) controller.abort();
    this.queue = this.queue.filter((work) => {
      if (work.file.id !== id) return true;
      work.finish(this.unavailable('paused while the original is being handled.'));
      this.pending.delete(work.key);
      return false;
    });
    await Promise.allSettled([...(this.active.get(id) ?? [])]);
    for (const key of this.cache.keys()) if (key.startsWith(`${id}:`)) this.cache.delete(key);
    return () => this.blocked.delete(id);
  }
  async get(id: string): Promise<InspectionResult<T>> {
    // Resolve before every lookup, including blocked and cached responses.
    const file = this.resolve(id);
    if (this.blocked.has(id))
      return this.unavailable('paused while the original is being handled.');
    const promise = this.getUnblocked(file);
    const active = this.active.get(id) ?? new Set();
    active.add(promise);
    this.active.set(id, active);
    try {
      return await promise;
    } finally {
      active.delete(promise);
      if (!active.size) this.active.delete(id);
    }
  }
  private async getUnblocked(file: InputFile): Promise<InspectionResult<T>> {
    if (this.disposed) return this.unavailable('stopped because the window closed.');
    let key: string;
    try {
      if ((await realpath(file.path)).toLowerCase() !== file.path.toLowerCase())
        return this.unavailable('unavailable: the source path has changed. Add the file again.');
      const info = await stat(file.path);
      if (!info.isFile()) return this.unavailable('unavailable: the source is no longer a file.');
      if (info.size > 1024 ** 3)
        return this.unavailable('unavailable: the source exceeds the 1 GiB inspection limit.');
      key = `${file.id}:${file.path}:${info.size}:${info.mtimeMs}`;
    } catch (error) {
      return { value: null, error: inspectionFailure(error, this.kind) };
    }
    if (this.disposed) return this.unavailable('stopped because the window closed.');
    if (this.blocked.has(file.id))
      return this.unavailable('paused while the original is being handled.');
    const cached = this.cache.get(key);
    if (cached && cached.expires > Date.now()) {
      this.cache.delete(key);
      this.cache.set(key, cached);
      return cached.result;
    }
    const pending = this.pending.get(key);
    if (pending) return pending;
    if (this.pending.size >= 64) return this.unavailable('waiting: the inspection queue is full.');
    const result = new Promise<InspectionResult<T>>((finish) => {
      this.queue.push({ file, key, finish });
    });
    this.pending.set(key, result);
    this.drain();
    return result;
  }
  private drain(): void {
    while (!this.disposed && this.controllers.size < this.concurrency && this.queue.length) {
      const work = this.queue.shift()!;
      const controller = new AbortController();
      this.controllers.set(controller, work);
      const timeout = setTimeout(() => controller.abort(), this.timeoutMs);
      void Promise.resolve()
        .then(() => this.inspect(work.file, controller.signal))
        .then<InspectionResult<T>>((value) => ({ value }))
        .catch((error): InspectionResult<T> => ({
          value: null,
          error: this.blocked.has(work.file.id)
            ? `${this.kind} paused while the original is being handled.`
            : controller.signal.aborted
              ? `${this.kind} timed out after ${this.timeoutMs / 1000} seconds.`
              : inspectionFailure(error, this.kind)
        }))
        .then((result) => {
          if (!this.disposed) {
            this.cache.set(work.key, {
              result,
              expires: Date.now() + (result.value ? 300000 : 30000)
            });
            while (this.cache.size > 128) this.cache.delete(this.cache.keys().next().value!);
          }
          work.finish(
            this.disposed ? this.unavailable('stopped because the window closed.') : result
          );
        })
        .finally(() => {
          clearTimeout(timeout);
          this.controllers.delete(controller);
          this.pending.delete(work.key);
          this.drain();
        });
    }
  }
  dispose(): void {
    this.disposed = true;
    for (const controller of this.controllers.keys()) controller.abort();
    for (const work of this.queue.splice(0))
      work.finish(this.unavailable('stopped because the window closed.'));
    this.pending.clear();
    this.cache.clear();
  }
}
