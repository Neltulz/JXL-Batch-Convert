import { afterEach, expect, it, vi } from 'vitest';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { restoreRendererSession } from '../../src/renderer/src/lib/restore-renderer-session';
import { saveSessionQueue } from '../../src/renderer/src/lib/preferences/session-queue';
import type { RendererSessionSnapshot, SequencedConversionEvent } from '../../src/shared/types';

const one = '01234567-89ab-4cde-8fab-0123456789ab';
const two = '01234567-89ab-4cde-8fab-0123456789ac';
const file = (id: string) => ({ id, name: `${id}.png`, path: `C:\\${id}.png`, directory: 'C:\\', extension: '.png', size: 1 });
const event = (value: Record<string, unknown>, sessionSequence: number) => ({ ...value, batchId: 1, sessionSequence }) as SequencedConversionEvent;
afterEach(() => { sessionStorage.clear(); Reflect.deleteProperty(window, 'desktop'); vi.restoreAllMocks(); });

it('subscribes before snapshot, replays buffered events once, and blocks unverified rows', async () => {
  saveSessionQueue([one, two], two);
  let receive!: (event: SequencedConversionEvent) => void;
  let resolve!: (value: RendererSessionSnapshot) => void;
  const snapshot = new Promise<RendererSessionSnapshot>((done) => { resolve = done; });
  const unsubscribe = vi.fn();
  const subscribeConversion = vi.fn(async (handler) => { receive = handler; return unsubscribe; });
  const restore = vi.fn(() => snapshot);
  Object.defineProperty(window, 'desktop', { configurable: true, value: { subscribeConversion, restoreRendererSession: restore } });
  const model = new AppController();
  const initialize = vi.fn(async () => { model.ready = true; });
  const ready = vi.fn();
  const error = vi.fn();
  const cursor = { sequence: 0, restored: false };
  const detach = restoreRendererSession(model, initialize, cursor, ready, error);
  await vi.waitFor(() => expect(restore).toHaveBeenCalledWith({ fileIds: [one, two] }));
  receive(event({ type: 'progress', completed: 1, total: 2 }, 4));
  resolve({ batchId: 1, batchFileIds: [one], sequence: 3, running: true, paused: false, cancelling: false, interrupted: false,
    files: [file(one), file(two)], events: [event({ type: 'started', total: 2 }, 1), event({ type: 'file', fileId: one, name: 'one.png', status: 'success', message: 'done' }, 2), event({ type: 'staging', completed: 1, total: 2 }, 3)] });
  await vi.waitFor(() => expect(ready).toHaveBeenCalledOnce());
  expect(error).not.toHaveBeenCalled();
  expect(model.files).toHaveLength(2);
  expect(model.selectedId).toBe(two);
  expect(model.running).toBe(true);
  expect(model.completed).toBe(1);
  expect(model.statuses[one]).toBe('success');
  expect(model.restoredReviewIds).toEqual([two]);
  expect(model.startableFiles.map((entry) => entry.id)).not.toContain(two);
  expect(cursor).toEqual({ sequence: 4, restored: true });
  detach();
  expect(unsubscribe).toHaveBeenCalledOnce();
});

it('keeps restoration incomplete on failure and restores on retry', async () => {
  const unsubscribe = vi.fn();
  const restore = vi.fn().mockRejectedValueOnce(new Error('busy')).mockResolvedValueOnce({ batchId: null, batchFileIds: [], sequence: 0, running: false, paused: false, cancelling: false, interrupted: false, files: [], events: [] });
  Object.defineProperty(window, 'desktop', { configurable: true, value: { subscribeConversion: vi.fn(async () => unsubscribe), restoreRendererSession: restore } });
  const model = new AppController();
  const cursor = { sequence: 0, restored: false };
  const initialize = vi.fn(async () => { model.ready = true; });
  const error = vi.fn();
  const ready = vi.fn();
  const stop = restoreRendererSession(model, initialize, cursor, ready, error);
  await vi.waitFor(() => expect(error).toHaveBeenCalledOnce());
  expect(cursor.restored).toBe(false);
  expect(ready).not.toHaveBeenCalled();
  stop();
  const stopRetry = restoreRendererSession(model, initialize, cursor, ready, error);
  await vi.waitFor(() => expect(ready).toHaveBeenCalledOnce());
  expect(cursor.restored).toBe(true);
  stopRetry();
});

it('keeps live in-memory state on remount and applies only events newer than its cursor', async () => {
  let receive!: (event: SequencedConversionEvent) => void;
  let resolve!: (value: RendererSessionSnapshot) => void;
  const snapshot = new Promise<RendererSessionSnapshot>((done) => { resolve = done; });
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    subscribeConversion: async (listener: (event: SequencedConversionEvent) => void) => { receive = listener; return () => {}; },
    restoreRendererSession: () => snapshot
  } });
  const model = new AppController();
  model.ready = true;
  model.files = [file(one)];
  model.logs = [{ id: 0, level: 'info', message: 'Existing log' }];
  const cursor = { sequence: 5, restored: true };
  const ready = vi.fn();
  const stop = restoreRendererSession(model, async () => {}, cursor, ready, vi.fn());
  await vi.waitFor(() => expect(receive).toBeDefined());
  receive(event({ type: 'progress', completed: 2, total: 3 }, 7));
  resolve({ batchId: 1, batchFileIds: [], sequence: 6, running: true, paused: false, cancelling: false, interrupted: false, files: [], events: [event({ type: 'started', total: 3 }, 4), event({ type: 'progress', completed: 1, total: 3 }, 6)] });
  await vi.waitFor(() => expect(ready).toHaveBeenCalledOnce());
  expect(model.files.map((entry) => entry.id)).toEqual([one]);
  expect(model.logs.map((entry) => entry.message)).toEqual(['Existing log']);
  expect(model.completed).toBe(2);
  expect(cursor.sequence).toBe(7);
  stop();
});

it('holds any file that has no terminal event when a reattached batch is interrupted', () => {
  const model = new AppController();
  model.files = [file(one), file(two)];
  model.running = true;
  model.sessionPendingIds = [one, two];
  model.handleConversion(event({ type: 'file', fileId: one, name: 'one.png', status: 'success', message: 'done' }, 1));
  model.handleConversion(event({ type: 'session-interrupted' }, 2));
  expect(model.running).toBe(false);
  expect(model.restoredReviewIds).toEqual([two]);
  expect(model.statuses[two]).toBe('needs-review');
  expect(model.startableFiles.map((entry) => entry.id)).not.toContain(two);
  expect(model.error).toContain('recovery');
  model.removeFile(two);
  expect(model.restoredReviewIds).toEqual([]);
});
