import type { ColorChoicePreview, InputFile, Settings } from '../../shared/types';

/** A single bounded worker; newer dialog requests abort older work before starting. */
export class ColorPreviewService {
  private jobs = new Set<{
    id: string;
    controller: AbortController;
    promise: Promise<ColorChoicePreview[]>;
  }>();
  private tail: Promise<unknown> = Promise.resolve();
  private blocked = new Set<string>();
  private disposed = false;
  constructor(
    private readonly resolve: (id: string) => InputFile,
    private readonly render: (
      file: InputFile,
      settings: Settings,
      signal: AbortSignal
    ) => Promise<ColorChoicePreview[]>,
    private readonly timeoutMs = 120000
  ) {}
  get(
    id: string,
    settings: Settings,
    selection?: InputFile['exrSelection']
  ): Promise<ColorChoicePreview[]> {
    const original = this.resolve(id);
    const file = { ...original, exrSelection: selection ?? original.exrSelection };
    if (this.disposed || this.blocked.has(id)) return Promise.resolve([]);
    for (const job of this.jobs) job.controller.abort();
    if (this.jobs.size >= 64) return Promise.reject(new Error('Color preview queue is full.'));
    const controller = new AbortController();
    const promise = this.tail
      .catch(() => {})
      .then(async () => {
        if (controller.signal.aborted || this.disposed || this.blocked.has(id)) return [];
        let timedOut = false;
        const timeout = setTimeout(() => {
          timedOut = true;
          controller.abort();
        }, this.timeoutMs);
        try {
          const previews = await this.render(file, settings, controller.signal);
          if (timedOut) {
            const choices: ColorChoicePreview['interpretation'][] =
              file.extension.toLowerCase() === '.iff'
                ? ['srgb', 'linear-srgb', 'acescg']
                : ['linear-srgb'];
            return choices.map((interpretation) => ({
              interpretation,
              preview: null,
              previewError: `Color preview timed out after ${this.timeoutMs / 1000} seconds.`
            }));
          }
          return controller.signal.aborted ? [] : previews;
        } finally {
          clearTimeout(timeout);
        }
      });
    const job = { id, controller, promise };
    this.jobs.add(job);
    this.tail = promise;
    void promise.finally(() => this.jobs.delete(job)).catch(() => {});
    return promise;
  }
  async cancel(id: string): Promise<void> {
    this.resolve(id);
    const jobs = [...this.jobs].filter((job) => job.id === id);
    for (const job of jobs) job.controller.abort();
    await Promise.allSettled(jobs.map((job) => job.promise));
  }
  async quiesce(id: string): Promise<() => void> {
    this.blocked.add(id);
    await this.cancel(id);
    return () => this.blocked.delete(id);
  }
  dispose(): void {
    this.disposed = true;
    for (const job of this.jobs) job.controller.abort();
  }
}
