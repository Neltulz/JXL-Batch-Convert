import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { IDBFactory } from 'fake-indexeddb';
import { AppController } from '../../src/renderer/src/lib/controller.svelte';
import { LogHistoryStore } from '../../src/renderer/src/lib/log-history';
import type { RendererSessionSnapshot, SequencedConversionEvent } from '../../src/shared/types';

const empty: RendererSessionSnapshot = {
  batchId: null, sequence: 0, running: false, interrupted: false, paused: false, cancelling: false,
  files: [], events: [], batchFileIds: []
};
const file = { id: 'one', path: 'C:/one.jpg', directory: 'C:/', name: 'one.jpg', extension: '.jpg', size: 10 };
const summary = { succeeded: 1, failed: 0, skipped: 0, cancelled: false, inputBytes: 10, outputBytes: 7, elapsedMs: 45 };
const startBatch = vi.fn(async () => {});
beforeEach(() => {
  vi.stubGlobal('indexedDB', new IDBFactory());
  Object.defineProperty(window, 'desktop', { configurable: true, value: {
    startBatch, outputPublicationBlocked: async () => false, listRetryOriginals: async () => [],
    bootstrap: async () => ({})
  } });
});
afterEach(() => {
  Reflect.deleteProperty(window, 'desktop');
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  startBatch.mockClear();
});
async function open(snapshot = empty) {
  const model = new AppController();
  await model.restoreLogs(snapshot);
  model.clearSuccessful = false;
  model.files = [file];
  return model;
}
async function start(model: AppController) {
  await model.start();
  await model.continueBatch();
}
function events(id: number): SequencedConversionEvent[] {
  return [
    { type: 'started', total: 1, batchId: id, sessionSequence: id * 10 },
    { type: 'file', name: file.name, status: 'success', message: 'Converted', fileId: 'one',
      sourcePath: file.path, publicationId: 'publication-' + id, outputPath: 'C:/one.jxl',
      batchId: id, sessionSequence: id * 10 + 1 },
    { type: 'finished', summary, batchId: id, sessionSequence: id * 10 + 2 }
  ];
}
it('retains truncated rows, original file details, results and the summary across restart and rotation', async () => {
  const model = await open();
  await start(model);
  const [first, result, finished] = events(1);
  model.handleConversion(first);
  for (let n = 0; n < 1500; n++) model.handleConversion({ type: 'warning', name: file.name, message: 'warning ' + n });
  model.handleConversion(result);
  model.handleConversion(finished);
  expect(model.logs.length).toBeLessThanOrEqual(1200);
  expect(await model.flushLogs()).toBe(true);
  const restored = await open();
  expect(restored.summary).toEqual(summary);
  expect(restored.results).toEqual({});
  expect(restored.logResults.one.publicationId).toBe('publication-1');
  await start(restored);
  expect(restored.logHistory).toHaveLength(1);
  const entry = restored.logHistory[0];
  expect(entry.summary).toEqual(summary);
  expect(entry.files).toEqual([file]);
  expect(entry.results.one.publicationId).toBe('publication-1');
  expect(entry.logs.filter(({ level }) => level === 'warning')).toHaveLength(1500);
  expect(entry.logs[0].message).toContain('Preparing batch');
  expect(entry.logs.at(-1)?.message).toContain('Finished');
  expect(restored.summary).toBeNull();
  expect(restored.logResults).toEqual({});
  await restored.flushLogs();
  expect((await open()).logHistory).toEqual(restored.logHistory);
});

it('does not rotate on rejected admission or a failed checkpoint', async () => {
  const model = await open();
  await start(model);
  events(1).forEach((event) => model.handleConversion(event));
  await model.flushLogs();
  startBatch.mockRejectedValueOnce(new Error('busy'));
  await start(model);
  expect(model.summary).toEqual(summary);
  expect(model.logHistory).toHaveLength(0);
  const failure = vi.spyOn(LogHistoryStore.prototype, 'save').mockRejectedValue(new Error('disk full'));
  await start(model);
  expect(startBatch).toHaveBeenCalledTimes(2);
  expect(model.error).toContain('Could not save conversion logs');
  expect(model.summary).toEqual(summary);
  failure.mockRestore();
  await model.flushLogs();
});

it('deduplicates replay and appends a delayed original move only to its owning batch', async () => {
  const model = await open();
  await start(model);
  events(1).forEach((event) => model.handleConversion(event));
  await model.flushLogs();
  const restored = await open({ ...empty, batchId: 1, sequence: 12, events: events(1), batchFileIds: ['one'] });
  restored.restoreSessionBatch(['one'], ['one'], false, 1);
  events(1).forEach((event) => restored.handleConversion(event));
  restored.endLogReplay();
  expect(restored.logs).toEqual(model.logs);
  await start(restored);
  events(2).forEach((event) => restored.handleConversion(event));
  const move: SequencedConversionEvent = { type: 'original-action-result', batchId: 1, sessionSequence: 23,
    fileId: 'one', publicationId: 'publication-1', sourcePath: file.path, outputPath: 'C:/one.jxl',
    message: 'Moved into originals', status: 'moved', canMove: false };
  restored.handleConversion(move);
  expect(restored.logs.at(-1)?.message).toContain('Finished');
  expect(restored.results.one.original).toBeUndefined();
  expect(restored.logHistory[0].results.one.original?.status).toBe('moved');
  await restored.flushLogs();
  expect((await open()).logHistory[0].logs.at(-1)?.message).toContain(move.message);
});

it('atomically retains only 20 newest logs and deletes one or all without losing the current log', async () => {
  const model = await open();
  for (let id = 1; id <= 23; id++) {
    await start(model);
    events(id).forEach((event) => model.handleConversion(event));
  }
  await model.flushLogs();
  const restored = await open();
  expect(restored.logHistory.map((entry) => entry.sessionBatchId)).toEqual(Array.from({ length: 20 }, (_, n) => 22 - n));
  restored.deleteLogHistory(restored.logHistory[1].id);
  await restored.flushLogs();
  const remaining = await open();
  expect(remaining.logHistory).toHaveLength(19);
  expect(remaining.logHistory.some((entry) => entry.sessionBatchId === 21)).toBe(false);
  remaining.clearLogHistory();
  await remaining.flushLogs();
  const final = await open();
  expect(final.logHistory).toHaveLength(0);
  expect(final.summary).toEqual(summary);
  final.clearCurrentLog();
  await final.flushLogs();
  const cleared = await open();
  expect(cleared.summary).toBeNull();
  expect(cleared.logs).toEqual([]);
  expect(cleared.logHistory).toHaveLength(1);
  expect(cleared.logHistory[0].summary).toEqual(summary);
  await start(cleared);
  expect(cleared.logHistory).toHaveLength(1);
  await cleared.flushLogs();
});

it('moves a cleared log, its complete rows, results and summary to history across restart', async () => {
  const model = await open();
  await start(model);
  const [first, result, finished] = events(1);
  model.handleConversion(first);
  for (let n = 0; n < 1300; n++) model.handleConversion({ type: 'warning', name: file.name, message: 'warning ' + n });
  model.handleConversion(result);
  model.handleConversion(finished);
  model.clearCurrentLog();
  expect(model.logs).toEqual([]);
  expect(model.logResults).toEqual({});
  expect(model.summary).toBeNull();
  expect(model.logHistory).toHaveLength(1);
  expect(model.logHistory[0].logs.filter(({ level }) => level === 'warning')).toHaveLength(1300);
  expect(model.logHistory[0].results.one.publicationId).toBe('publication-1');
  expect(model.logHistory[0].summary).toEqual(summary);
  model.clearCurrentLog();
  expect(model.logHistory).toHaveLength(1);
  expect(await model.flushLogs()).toBe(true);
  const restored = await open();
  expect(restored.logHistory).toEqual(model.logHistory);
  expect(restored.logs).toEqual([]);
  await start(restored);
  expect(restored.logHistory).toHaveLength(1);
});

it('keeps new events in a separate current log when cleared during a batch', async () => {
  const model = await open();
  await start(model);
  const [first, result, finished] = events(1);
  model.handleConversion(first);
  model.clearCurrentLog();
  model.handleConversion(result);
  model.handleConversion(finished);
  expect(model.logHistory).toHaveLength(1);
  expect(model.logHistory[0].summary).toBeNull();
  expect(model.summary).toEqual(summary);
  await model.flushLogs();
  const restored = await open();
  expect(restored.logHistory).toHaveLength(1);
  expect(restored.summary).toEqual(summary);
  expect(restored.logResults.one.publicationId).toBe('publication-1');
});

it('migrates the available live log from a pre-history controller without duplicating replay', async () => {
  const legacy = new AppController();
  legacy.logs = [{ id: 25, level: 'info', message: 'Legacy conversion' }];
  legacy.summary = summary;
  legacy.total = 1;
  legacy.results.one = { name: file.name, status: 'success', outputBytes: 7 };
  legacy.files = [file];
  legacy.restoreSessionBatch(['one'], ['one'], false, 1);
  const model = new AppController();
  model.adoptPreviousLog(legacy, 12);
  await model.restoreLogs({ ...empty, batchId: 1, sequence: 12, events: events(1) });
  model.files = [file];
  model.restoreSessionBatch(['one'], ['one'], false, 1);
  events(1).forEach((event) => model.handleConversion(event));
  model.endLogReplay();
  expect(model.logs).toEqual(legacy.logs);
  await start(model);
  expect(model.logHistory[0]).toMatchObject({ logs: legacy.logs, files: [file], summary, sessionBatchId: 1 });
  await model.flushLogs();
});

it('keeps a cleared current log empty when native state is replayed', async () => {
  const model = await open();
  await start(model);
  events(1).forEach((event) => model.handleConversion(event));
  model.clearCurrentLog();
  await model.flushLogs();
  const restored = await open({ ...empty, batchId: 1, sequence: 12, events: events(1) });
  events(1).forEach((event) => restored.handleConversion(event));
  restored.endLogReplay();
  expect(restored.logs).toEqual([]);
  expect(restored.logResults).toEqual({});
  expect(restored.summary).toBeNull();
  expect(restored.results.one.status).toBe('success');
});

it('does not begin a batch when storage cannot be opened', async () => {
  vi.stubGlobal('indexedDB', undefined);
  const model = await open();
  await start(model);
  expect(startBatch).not.toHaveBeenCalled();
  expect(model.error).toContain('Could not load conversion logs');
});

it('rolls back a failed deletion and keeps existing saved batches intact', async () => {
  const model = await open();
  await start(model);
  events(1).forEach((event) => model.handleConversion(event));
  await start(model);
  await model.flushLogs();
  const saved = model.logHistory[0];
  vi.spyOn(LogHistoryStore.prototype, 'save').mockRejectedValueOnce(new Error('Disk full'));
  model.deleteLogHistory(saved.id);
  expect(await model.flushLogs()).toBe(false);
  expect(model.logHistory).toEqual([saved]);
  expect((await open()).logHistory).toEqual([saved]);
});

it('keeps only admitted file metadata when a reload races with native admission', async () => {
  const model = await open();
  await start(model);
  events(1).forEach((event) => model.handleConversion(event));
  await model.flushLogs();
  const extra = { ...file, id: 'two', name: 'two.jpg', path: 'C:/two.jpg' };
  const restored = await open({ ...empty, batchId: 2, sequence: 22, events: events(2),
    batchFileIds: ['one'], files: [extra, file] });
  restored.restoreSessionBatch(['one'], ['one'], false, 2);
  events(2).forEach((event) => restored.handleConversion(event));
  restored.endLogReplay();
  await start(restored);
  expect(restored.logHistory[0]).toMatchObject({ files: [file], sessionBatchIds: ['one'], sessionBatchId: 2 });
  expect(restored.logHistory[1].sessionBatchId).toBe(1);
  await restored.flushLogs();
});
