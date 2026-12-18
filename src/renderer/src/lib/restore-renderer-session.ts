import type { AppController } from './controller.svelte';
import type { SequencedConversionEvent } from '../../../shared/types';
import { readSessionQueue } from './preferences/session-queue';
import { createConversionEventBatcher } from './conversion-event-batcher';

/** Attach before taking a backend snapshot, then replay only events after its watermark. */
export function restoreRendererSession(
  model: AppController,
  initialize: () => Promise<void>,
  cursor: { sequence: number; restored?: boolean },
  onready: () => void,
  onerror: (error: unknown) => void
): () => void {
  let disposed = false;
  let unsubscribe: (() => void) | undefined;
  let buffering = true;
  const pending: SequencedConversionEvent[] = [];
  const apply = (event: SequencedConversionEvent): void => {
    if (event.sessionSequence <= cursor.sequence) return;
    model.handleConversion(event);
    cursor.sequence = event.sessionSequence;
  };
  const batcher = createConversionEventBatcher((event) => apply(event as SequencedConversionEvent));
  const fresh = !cursor.restored;
  void (async () => {
    try {
      const detach = await window.desktop.subscribeConversion((event) => {
        if (disposed) return;
        if (buffering) pending.push(event);
        else batcher.push(event);
      });
      if (disposed) { detach(); return; }
      unsubscribe = detach;
      await initialize();
      if (disposed) return;
      if (!model.ready) throw new Error('Application initialization failed.');
      const saved = readSessionQueue();
      const snapshot = await window.desktop.restoreRendererSession({ fileIds: saved.fileIds });
      if (disposed) return;
      if (fresh) {
        model.statuses = {};
        model.results = {};
        model.files = snapshot.files;
        model.selectedId = saved.selectedId && snapshot.files.some((file) => file.id === saved.selectedId)
          ? saved.selectedId : '';
        const batchIds = new Set(snapshot.batchFileIds);
        const terminalIds = new Set(snapshot.events.filter((event) => event.type === 'file' && event.status !== 'running').map((event) => event.type === 'file' ? event.fileId : ''));
        model.restoredReviewIds = snapshot.files.filter((file) => !batchIds.has(file.id) || !terminalIds.has(file.id)).map((file) => file.id);
        for (const file of snapshot.files) {
          if (model.restoredReviewIds.includes(file.id)) {
            model.statuses[file.id] = 'needs-review';
            model.results[file.id] = { name: file.name, status: 'needs-review', message: 'Reloaded without a verified outcome. Review recovery information, then remove and re-add this file if appropriate.' };
          }
        }
      }
      model.running = snapshot.running;
      model.paused = snapshot.paused;
      model.cancelling = snapshot.cancelling;
      if (snapshot.running) {
        const terminal = new Set(snapshot.events.filter((event) => event.type === 'file' && event.status !== 'running').map((event) => event.type === 'file' ? event.fileId : ''));
        model.sessionPendingIds = snapshot.batchFileIds.filter((id) => !terminal.has(id));
      }
      for (const event of snapshot.events) apply(event);
      cursor.sequence = Math.max(cursor.sequence, snapshot.sequence);
      pending.sort((a, b) => a.sessionSequence - b.sessionSequence);
      for (const event of pending) apply(event);
      pending.length = 0;
      buffering = false;
      cursor.restored = true;
      if (!model.running && model.restoredReviewIds.length && !model.error)
        model.error = 'Some reloaded files have no verified outcome. Review recovery information, then remove and re-add them if appropriate.';
      onready();
    } catch (error) {
      if (!disposed) {
        if (fresh) cursor.sequence = 0;
        disposed = true;
        unsubscribe?.();
        unsubscribe = undefined;
        pending.length = 0;
        onerror(error);
      }
    }
  })();
  return () => { disposed = true; unsubscribe?.(); batcher.dispose(); };
}
