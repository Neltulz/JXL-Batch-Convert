import type { ConversionResult, InputFile, OriginalActionResult, RendererSessionSnapshot } from '../../../shared/types';
import type { AppController, LogEntry } from './controller.svelte';
import { appendOriginalAction, LOG_HISTORY_LIMIT, LogHistoryStore, type LogHistoryEntry } from './log-history';

type Current = Pick<LogHistoryEntry, 'id' | 'startedAt' | 'files' | 'sessionBatchIds' | 'sessionBatchId' | 'total' | 'sequence' | 'instanceId'>;

export class ConversionJournal {
  history = $state.raw<LogHistoryEntry[]>([]);
  private current?: Current;
  private olderRows: LogEntry[] = [];
  private retained = $state.raw<Record<string, ConversionResult>>({});
  private store?: LogHistoryStore;
  private unavailable = false;
  private instanceId: string = crypto.randomUUID();
  private queued?: Promise<boolean>;
  private committed: LogHistoryEntry[] = [];
  private timer?: ReturnType<typeof setTimeout>;
  private replayThrough = 0;
  private sequence = 0;
  private saving = Promise.resolve(true);
  private readonly owners = new Map<number, string>();

  constructor(private readonly model: AppController) {}

  get results(): Record<string, ConversionResult> {
    const results = { ...this.retained, ...this.model.results };
    for (const [id, result] of Object.entries(this.model.clearedLogResults)) {
      if (results[id] === result) delete results[id];
    }
    return results;
  }

  adopt(previous: AppController, sequence: number): void {
    if (!previous.logs.length && !previous.summary) return;
    this.current = {
      id: crypto.randomUUID(), instanceId: this.instanceId, startedAt: Date.now(), sequence,
      sessionBatchId: previous.sessionBatchId, sessionBatchIds: [...previous.sessionBatchIds],
      files: $state.snapshot(previous.files), total: previous.total
    };
    this.model.logs = $state.snapshot(previous.logs);
    this.model.summary = $state.snapshot(previous.summary);
    this.retained = $state.snapshot(Object.fromEntries(Object.entries(previous.results)
      .filter(([id, result]) => previous.clearedLogResults[id] !== result)));
  }

  async restore(snapshot: RendererSessionSnapshot): Promise<void> {
    try {
      if (typeof indexedDB === 'undefined') throw new Error('Log storage is unavailable.');
      const store = await LogHistoryStore.open();
      const { history, current } = await store.load();
      this.store = store;
      this.history = this.committed = history;
      const admitted = new Set(snapshot.batchFileIds);
      const beginRestoredBatch = () => {
        this.begin(snapshot.files.filter((file) => admitted.has(file.id)));
        this.current!.sessionBatchId = snapshot.batchId;
        this.current!.sessionBatchIds = [...snapshot.batchFileIds];
        this.current!.total = snapshot.batchFileIds.length;
      };
      if (!current) {
        if (this.current) {
          this.replayThrough = this.current.sequence ?? 0;
          await this.save();
        } else if (snapshot.batchId != null) beginRestoredBatch();
        return;
      }
      const { logs, results, summary, ...metadata } = current;
      this.current = metadata;
      this.model.logs = logs.slice(-1200);
      this.olderRows = logs.slice(0, -1200);
      this.retained = results;
      this.model.summary = summary;
      // Native batch numbers restart with the process. Only use the saved
      // sequence when reconnecting to the same backend session.
      if (snapshot.batchId != null && snapshot.batchId === current.sessionBatchId) {
        this.instanceId = current.instanceId ?? this.instanceId;
        this.replayThrough = current.sequence ?? 0;
        for (const entry of history) {
          if (entry.instanceId === this.instanceId && entry.sessionBatchId != null && !this.owners.has(entry.sessionBatchId))
            this.owners.set(entry.sessionBatchId, entry.id);
        }
      } else if (snapshot.batchId != null && current.sessionBatchId != null) {
        // A reload can race with the admission transaction.
        beginRestoredBatch();
      }
    } catch {
      this.unavailable = true;
      this.model.error = 'Could not load conversion logs. Restart the app to retry before beginning a conversion.';
    }
  }

  begin(files: InputFile[]): void {
    this.archiveCurrent();
    this.reset();
    this.current = {
      id: crypto.randomUUID(), instanceId: this.instanceId, startedAt: Date.now(), files: $state.snapshot(files),
      sessionBatchIds: files.map(({ id }) => id), sessionBatchId: null, total: files.length
    };
    this.sequence = this.replayThrough = 0;
    void this.save();
  }

  observe(batchId: number | undefined, sequence: number, total?: number): void {
    this.sequence = sequence;
    if (total === undefined) return;
    if (!this.current || (batchId !== undefined && this.current.sessionBatchId != null && this.current.sessionBatchId !== batchId)) {
      const admitted = new Set(this.model.sessionBatchIds);
      this.begin(admitted.size ? this.model.files.filter((file) => admitted.has(file.id)) : this.model.files);
    }
    this.current!.sessionBatchId = batchId ?? this.model.sessionBatchId;
    this.current!.total = total;
    if (this.model.sessionBatchIds.length && !this.current!.sessionBatchIds.length) this.current!.sessionBatchIds = [...this.model.sessionBatchIds];
    this.sequence = sequence;
  }

  endReplay(): void {
    this.replayThrough = this.sequence = 0;
  }

  get replaying(): boolean {
    return this.sequence > 0 && this.sequence <= this.replayThrough;
  }

  recordTrimmed(entries: LogEntry[]): void {
    this.olderRows.push(...$state.snapshot(entries));
  }

  recordResult(id: string): void {
    if (this.replaying) {
      // A cleared log still receives queue state from the backend. Keep those
      // results out of the log until a new outcome arrives for that file.
      if (!Object.hasOwn(this.retained, id)) this.model.clearedLogResults[id] = this.model.results[id];
      return;
    }
    this.retained[id] = this.model.results[id];
  }

  recordBackground(batchId: number | undefined, event: OriginalActionResult): boolean {
    if (batchId === undefined || batchId === this.current?.sessionBatchId) return false;
    const id = this.owners.get(batchId);
    if (!id || !this.history.some((entry) => entry.id === id)) {
      if (!id && this.current?.sessionBatchId == null) return false;
      if (!this.replaying && ['blocked', 'failed', 'uncertain'].includes(event.status))
        this.model.error = `Earlier conversion: ${event.sourcePath}: ${event.message}`;
      return true;
    }
    this.history = this.history.map((entry) => entry.id === id ? appendOriginalAction(entry, event, this.sequence) : entry);
    this.schedule();
    return true;
  }

  private reset(): void {
    this.olderRows = [];
    this.retained = {};
    this.model.logs = [];
    this.model.summary = null;
    this.model.clearedLogResults = { ...this.model.results };
  }

  clearCurrent(): void {
    this.archiveCurrent();
    this.reset();
    // Subsequent events from an active batch belong to a fresh current log,
    // not to the archived snapshot or its persistent storage key.
    if (this.current) this.current = { ...this.current, id: crypto.randomUUID(), startedAt: Date.now() };
    void this.save();
  }

  private archiveCurrent(): void {
    if (!this.current && (this.model.logs.length || this.model.summary || Object.keys(this.results).length)) {
      this.current = {
        id: crypto.randomUUID(), instanceId: this.instanceId, startedAt: Date.now(),
        files: $state.snapshot(this.model.files), sessionBatchIds: [...this.model.sessionBatchIds],
        sessionBatchId: this.model.sessionBatchId, total: this.model.total, sequence: this.sequence
      };
    }
    const previous = this.snapshot();
    if (!previous || !(previous.logs.length || previous.summary || Object.keys(previous.results).length)) return;
    this.history = [previous, ...this.history];
    if (!this.store) this.history = this.history.slice(0, LOG_HISTORY_LIMIT);
    if (previous.instanceId === this.instanceId && previous.sessionBatchId != null) this.owners.set(previous.sessionBatchId, previous.id);
  }

  remove(id?: string): void {
    const before = this.history;
    const after = id === undefined ? [] : before.filter((entry) => entry.id !== id);
    this.history = after;
    void this.save().then((saved) => {
      if (!saved && after === this.history) this.history = before;
    });
  }

  private snapshot(): LogHistoryEntry | undefined {
    if (!this.current) return;
    return {
      ...this.current, logs: [...this.olderRows, ...$state.snapshot(this.model.logs)],
      results: $state.snapshot(this.results), summary: $state.snapshot(this.model.summary)
    };
  }

  schedule(): void {
    if (this.current && this.sequence) this.current.sequence = Math.max(this.current.sequence ?? 0, this.sequence);
    if (!this.store || this.timer !== undefined) return;
    this.timer = setTimeout(() => this.save(), this.model.running ? 1000 : 0);
  }

  async beforeStart(): Promise<boolean> {
    if (this.unavailable) {
      this.model.error = 'Could not load conversion logs. Restart the app to retry before beginning a conversion.';
      return false;
    }
    if (!this.store || !this.current) return true;
    return this.save();
  }

  save(): Promise<boolean> {
    clearTimeout(this.timer);
    this.timer = undefined;
    if (!this.store) return Promise.resolve(true);
    // At most one transaction in flight and one pending checkpoint. Capture
    // the latest state when its turn arrives, even on a slow disk.
    if (this.queued) return this.queued;
    const store = this.store;
    this.queued = this.saving = this.saving.then(async () => {
      this.queued = undefined;
      const pending = this.history;
      const history = pending.slice(0, LOG_HISTORY_LIMIT);
      const current = this.snapshot();
      await store.save(current, history, history.filter((entry) => !this.committed.includes(entry)));
      this.committed = history;
      if (pending === this.history && pending.length > LOG_HISTORY_LIMIT) this.history = history;
      return true;
    }).catch(() => {
      this.model.error = 'Could not save conversion logs. Changes are kept in memory. Check available disk space and try again.';
      return false;
    });
    return this.saving;
  }
}
