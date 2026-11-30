import { realpath, stat } from 'node:fs/promises';
import type { InputFile, ThumbnailPreview } from '../../shared/types';

type Render = (file: InputFile, signal: AbortSignal) => Promise<ThumbnailPreview>;
interface Work {
  file: InputFile;
  key: string;
  finish: (preview: ThumbnailPreview | null) => void;
}
export class ThumbnailService {
  private cache = new Map<string, { preview: ThumbnailPreview | null; expires: number }>();
  private pending = new Map<string, Promise<ThumbnailPreview | null>>();
  private queue: Work[] = [];
  private controllers = new Set<AbortController>();
  private disposed = false;
  constructor(
    private readonly resolve: (id: string) => InputFile,
    private readonly render: Render
  ) {}
  async get(id: string): Promise<ThumbnailPreview | null> {
    // Authorization is performed even for cached results. No renderer-supplied paths.
    const file = this.resolve(id);
    if (this.disposed) return null;
    let key: string;
    try {
      if ((await realpath(file.path)).toLowerCase() !== file.path.toLowerCase()) return null;
      const info = await stat(file.path);
      if (!info.isFile() || info.size > 1024 ** 3) return null;
      key = `${id}:${info.size}:${info.mtimeMs}`;
    } catch {
      return null;
    }
    if (this.disposed) return null;
    const cached = this.cache.get(key);
    if (cached && cached.expires > Date.now()) {
      this.cache.delete(key);
      this.cache.set(key, cached);
      return cached.preview;
    }
    const pending = this.pending.get(key);
    if (pending) return pending;
    if (this.pending.size >= 64) return null;
    const result = new Promise<ThumbnailPreview | null>((finish) => {
      this.queue.push({ file, key, finish });
    });
    this.pending.set(key, result);
    this.drain();
    return result;
  }
  private drain(): void {
    while (!this.disposed && this.controllers.size < 2 && this.queue.length) {
      const work = this.queue.shift()!;
      const controller = new AbortController();
      this.controllers.add(controller);
      const timeout = setTimeout(() => controller.abort(), 12000);
      void Promise.resolve()
        .then(() => this.render(work.file, controller.signal))
        .catch(() => null)
        .then((preview) => {
          if (!this.disposed) {
            this.cache.set(work.key, { preview, expires: Date.now() + (preview ? 300000 : 30000) });
            while (this.cache.size > 128) this.cache.delete(this.cache.keys().next().value!);
          }
          work.finish(this.disposed ? null : preview);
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
    for (const controller of this.controllers) controller.abort();
    for (const work of this.queue.splice(0)) work.finish(null);
    this.pending.clear();
    this.cache.clear();
  }
}
