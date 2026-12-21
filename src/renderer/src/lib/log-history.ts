import type { BatchSummary, ConversionResult, InputFile, OriginalActionResult } from '../../../shared/types';
import type { LogEntry } from './controller.svelte';

export function logPathKey(path: string): string {
  return path.replace(/^\\\\\?\\UNC\\/i, '\\\\').replace(/^\\\\\?\\/, '').replace(/\//g, '\\').toLowerCase();
}

export const LOG_HISTORY_LIMIT = 20;
export interface LogHistoryEntry {
  id: string;
  startedAt: number;
  logs: LogEntry[];
  results: Record<string, ConversionResult>;
  files: InputFile[];
  summary: BatchSummary | null;
  sessionBatchIds: string[];
  sessionBatchId: number | null;
  total: number;
  sequence?: number;
  instanceId?: string;
}

export function appendOriginalAction(entry: LogHistoryEntry, event: OriginalActionResult, sequence: number): LogHistoryEntry {
  if (sequence && sequence <= (entry.sequence ?? 0)) return entry;
  const result = entry.results[event.fileId];
  const matches = result?.status === 'success' && result.outputPath &&
    (!event.publicationId || event.publicationId === (result.publicationId ?? result.original?.publicationId)) &&
    (!event.outputPath || logPathKey(event.outputPath) === logPathKey(result.outputPath));
  const updated: LogHistoryEntry = { ...entry, sequence: sequence || entry.sequence, logs: [...entry.logs, {
    id: (entry.logs.at(-1)?.id ?? -1) + 1,
    level: ['blocked', 'failed', 'uncertain'].includes(event.status) ? 'warning' : 'info',
    message: `${matches ? result.name : event.sourcePath}: ${event.message}`,
    batchId: entry.sessionBatchId ?? undefined, batchTotal: entry.total
  }] };
  if (matches && result.outputPath) {
    updated.results = { ...entry.results, [event.fileId]: { ...result, original: {
      id: result.original?.id ?? event.fileId, publicationId: event.publicationId ?? result.publicationId,
      fileId: event.fileId, sourcePath: event.sourcePath, outputPath: result.outputPath,
      destinationPath: event.destinationPath, stagingPath: event.stagingPath,
      status: event.status, message: event.message, reasons: result.original?.reasons ?? []
    } } };
  }
  return updated;
}

// Each batch has its own key. Rotation, pruning and the new current log commit
// together, so a failed write cannot evict the oldest retained conversion.
export class LogHistoryStore {
  private constructor(private readonly db: IDBDatabase) {}

  static open(): Promise<LogHistoryStore> {
    return new Promise((resolve, reject) => {
      const request = indexedDB.open('jxl-batch-convert.logs', 1);
      request.onupgradeneeded = () => request.result.createObjectStore('batches');
      request.onerror = () => reject(request.error);
      request.onsuccess = () => {
        const db = request.result;
        db.onversionchange = () => db.close();
        resolve(new LogHistoryStore(db));
      };
    });
  }

  load(): Promise<{ current?: LogHistoryEntry; history: LogHistoryEntry[] }> {
    return new Promise((resolve, reject) => {
      const tx = this.db.transaction('batches');
      const store = tx.objectStore('batches');
      const current = store.get('current');
      const order = store.get('order');
      const history: LogHistoryEntry[] = [];
      order.onsuccess = () => {
        for (const id of (order.result ?? []).slice(0, LOG_HISTORY_LIMIT)) {
          const item = store.get(id);
          item.onsuccess = () => { if (item.result) history.push(item.result); };
        }
      };
      tx.oncomplete = () => resolve({ current: current.result, history });
      tx.onabort = () => reject(tx.error);
    });
  }

  save(current: LogHistoryEntry | undefined, history: LogHistoryEntry[], changed: LogHistoryEntry[]): Promise<void> {
    return new Promise((resolve, reject) => {
      const tx = this.db.transaction('batches', 'readwrite');
      const store = tx.objectStore('batches');
      const ids = history.map(({ id }) => id);
      tx.oncomplete = () => resolve();
      tx.onabort = () => reject(tx.error);
      try {
        if (current) store.put(current, 'current');
        else store.delete('current');
        for (const entry of changed) store.put(entry, entry.id);
        const order = store.get('order');
        order.onsuccess = () => {
          for (const id of order.result ?? []) if (!ids.includes(id)) store.delete(id);
          store.put(ids, 'order');
        };
      } catch (error) {
        tx.abort();
        reject(error);
      }
    });
  }
}
