import {
  app,
  clipboard,
  dialog,
  ipcMain,
  shell,
  type BrowserWindow,
  type IpcMainInvokeEvent
} from 'electron';
import { access, readFile, stat, writeFile } from 'node:fs/promises';
import { isAbsolute, join } from 'node:path';
import { availableParallelism, cpus } from 'node:os';
import JSON5 from 'json5';
import { z } from 'zod';
import { retryLocked } from '../conversion/retry';
import { channels } from '../../shared/channels';
import { settingsSchema } from '../../shared/settings-schema';
import {
  applyReviewedSourceIdentities,
  reviewedSourceIdentitiesSchema
} from '../../shared/reviewed-source';
import {
  applyFileEncodingOverrides,
  encodingOverridesSchema
} from '../../shared/file-encoding-settings';
import {
  applyColorInterpretations,
  colorInterpretationsSchema,
  validateColorInterpretation
} from '../../shared/color-interpretation';
import { recommendedJobCount } from '../../shared/cpu-recommendations';
import { conversionResultsSchema } from '../../shared/results-schema';
import { EncoderCapabilities } from '../conversion/encoder-capabilities';
import type { FileDetails, Result } from '../../shared/types';
import { FileCatalog, imageExtensions } from '../files/catalog';
import { GeneratedOutputs } from '../files/generated-outputs';
import { createSavedQueue, savedFileMatches, savedQueueSchema } from '../files/saved-queue';
import type { SettingsStore } from '../settings/store';
import { importLegacySettings } from '../settings/legacy';
import type { BatchService } from '../conversion/batch';
import { toggleMaximize } from '../window/controls';
import { ThumbnailService } from '../previews/thumbnail-service';
import { renderThumbnail } from '../previews/render-thumbnail';
import { ColorPreviewService } from '../previews/color-preview-service';
import { renderColorPreviews } from '../previews/render-color-previews';
import { inspectColorReview } from '../previews/color-review';
import { SourceInspectionService } from '../previews/source-inspection-service';
import { inspectImageMetadata } from '../previews/image-metadata';
import {
  checkpointReviewResult,
  pendingFileMatches,
  interruptedFileMatches,
  reviewFileMatches
} from '../conversion/queue-checkpoint';
import { DiagnosticLog } from '../conversion/diagnostics';
import { QueueHistoryVisibility } from '../conversion/queue-history-visibility';
import {
  applyExrSelections,
  exrChannelSelectionSchema,
  exrSelectionsSchema
} from '../../shared/exr-selection';
import { inspectExrChannels } from '../conversion/exr-channel-discovery';

interface Services {
  window: BrowserWindow;
  settings: SettingsStore;
  batch: BatchService;
  setBatchPromise: (promise: Promise<void>) => void;
  thumbnailDecoder?: string;
}
export function registerIpc({
  window,
  settings,
  batch,
  setBatchPromise,
  thumbnailDecoder
}: Services): void {
  const diagnostics = new DiagnosticLog();
  batch.configureDiagnostics((context, error) => diagnostics.record(context, error));
  const checkpointPath = join(app.getPath('userData'), 'batch-queue.json');
  const historyVisibility = new QueueHistoryVisibility(
    join(app.getPath('userData'), 'queue-history-visibility.json')
  );
  const catalog = new FileCatalog();
  const generatedOutputs = new GeneratedOutputs(
    join(app.getPath('userData'), 'generated-outputs.jsonl')
  );
  batch.configureGeneratedOutputs(generatedOutputs);
  const thumbnails = new ThumbnailService(
    (id) => catalog.resolve([id])[0],
    async (file, signal) => {
      if (!thumbnailDecoder) throw new Error('Thumbnail decoder unavailable.');
      return renderThumbnail(file, thumbnailDecoder, signal);
    }
  );
  const colorPreviews = new ColorPreviewService(
    (id) => catalog.resolve([id])[0],
    (file, current, signal) => {
      if (!thumbnailDecoder) throw new Error('Preview decoder unavailable.');
      return renderColorPreviews(file, current, thumbnailDecoder, signal);
    }
  );
  // Metadata runs only for explicit hover/focus details, never visible thumbnail rows.
  const metadata = new SourceInspectionService<FileDetails>(
    (id) => catalog.resolve([id])[0],
    async (file, signal) => {
      const [metadata, reviewIssue] = await Promise.all([
        inspectImageMetadata(file, thumbnailDecoder, signal),
        inspectColorReview(file, thumbnailDecoder, signal)
      ]);
      return { metadata, reviewIssue };
    },
    1,
    'Metadata',
    5000
  );
  batch.configureOriginals({
    journalDirectory: join(app.getPath('userData'), 'original-actions'),
    safeRecycle: process.platform === 'win32' && !!thumbnailDecoder,
    status: (fileId, name, message) => {
      if (!window.isDestroyed())
        window.webContents.send(channels.conversion, {
          type: 'file',
          fileId,
          name,
          status: 'running',
          message
        });
    },
    quiesceSource: async (id) => {
      const release = await Promise.all([
        thumbnails.quiesce(id),
        metadata.quiesce(id),
        colorPreviews.quiesce(id)
      ]);
      return () => release.forEach((resume) => resume());
    },
    sourceMoved: (id, path) => {
      catalog.relocate(id, path);
    },
    sourceRemoved: (id) => {
      catalog.remove(id);
    }
  });
  batch.configureCheckpoint(checkpointPath);
  window.once('closed', () => {
    thumbnails.dispose();
    metadata.dispose();
    colorPreviews.dispose();
  });
  const handle = (channel: string, action: (payload: unknown) => unknown): void => {
    ipcMain.handle(
      channel,
      async (event: IpcMainInvokeEvent, payload: unknown): Promise<Result<unknown>> => {
        try {
          if (
            event.sender !== window.webContents ||
            event.senderFrame !== window.webContents.mainFrame
          )
            throw new Error('Untrusted IPC sender.');
          return { ok: true, value: await action(payload) };
        } catch (error) {
          diagnostics.record(channel, error);
          const message =
            error instanceof z.ZodError
              ? error.issues.map((issue) => `${issue.path.join('.')}: ${issue.message}`).join('; ')
              : error instanceof Error
                ? error.message
                : 'Operation failed.';
          return { ok: false, error: message };
        }
      }
    );
  };
  const chooseFile = async (extensions: string[]): Promise<string | null> => {
    const result = await dialog.showOpenDialog(window, {
      properties: ['openFile'],
      filters: [{ name: 'Files', extensions }]
    });
    return result.canceled ? null : (result.filePaths[0] ?? null);
  };
  handle(channels.copyDiagnostics, (value) => {
    const request = z
      .object({
        kind: z.enum(['short', 'verbose']),
        issuesOnly: z.boolean().optional(),
        entries: z
          .array(z.object({ level: z.string().max(32), message: z.string().max(4000) }).strict())
          .max(200),
        error: z.string().max(4000).optional()
      })
      .strict()
      .parse(value);
    clipboard.writeText(
      diagnostics.report(request, {
        version: app.getVersion(),
        checkpointPath,
        settings: settings.get()
      })
    );
  });
  handle(channels.bootstrap, async () => {
    const current = settings.get();
    window.webContents.setZoomFactor(current.zoomPercent / 100);
    let encoderExists = true;
    try {
      await access(current.cjxlPath);
    } catch {
      encoderExists = false;
    }
    const checkpoint = batch.recoverQueue();
    const counts = checkpoint ? Object.values(checkpoint.states) : [];
    const reviewCount = checkpoint
      ? checkpoint.files.filter((file) => checkpointReviewResult(checkpoint, file.id)).length
      : 0;
    const logicalThreads = Math.max(1, availableParallelism());
    return {
      info: {
        title: 'JXL Batch Convert',
        version: app.getVersion(),
        settingsPath: settings.file,
        encoderExists,
        cpu: {
          model: cpus()[0]?.model?.trim() || 'Unknown CPU',
          logicalThreads,
          recommendedJobs: recommendedJobCount(logicalThreads)
        },
        warning: settings.warning
      },
      settings: current,
      originalReviews: await batch.recovery(),
      archivedQueues: historyVisibility.visibleArchives(batch.archivedQueues()),
      previousResults: historyVisibility.visibleResults(checkpoint?.results ?? {}),
      recoverableQueue:
        counts.includes('pending') || counts.includes('active') || reviewCount > 0
          ? {
              pending: counts.filter((state) => state === 'pending').length,
              uncertain: counts.filter((state) => state === 'active').length,
              needsReview: reviewCount,
              finished:
                counts.filter((state) =>
                  ['finished', 'succeeded', 'failed', 'skipped'].includes(state)
                ).length - reviewCount
            }
          : undefined,
      window: { maximized: window.isMaximized() }
    };
  });
  handle(channels.saveSettings, async (value) => {
    const saved = await settings.save(value);
    window.webContents.setZoomFactor(saved.zoomPercent / 100);
    return saved;
  });
  handle(channels.resetSettings, async () => {
    const saved = await settings.reset();
    window.webContents.setZoomFactor(saved.zoomPercent / 100);
    return saved;
  });
  handle(channels.importSettings, async () => {
    const file = await chooseFile(['json', 'json5']);
    return file
      ? settings.save(
          importLegacySettings(JSON5.parse(await readFile(file, 'utf8')), settings.get().cjxlPath)
        )
      : null;
  });
  handle(channels.openSettings, async () => {
    try {
      await access(settings.file);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
      await settings.save(settings.get());
    }
    const error = await shell.openPath(settings.file);
    if (error) throw new Error(error);
  });
  handle(channels.openUserData, async () => {
    const error = await shell.openPath(app.getPath('userData'));
    if (error) throw new Error(error);
  });
  handle(channels.selectEncoder, () => chooseFile(['exe']));
  handle(channels.encoderCapabilities, (value) => {
    z.undefined().parse(value);
    return new EncoderCapabilities(settings.get().cjxlPath).describe(AbortSignal.timeout(15000));
  });
  handle(channels.selectOutput, async () => {
    const result = await dialog.showOpenDialog(window, {
      properties: ['openDirectory', 'createDirectory']
    });
    return result.canceled ? null : (result.filePaths[0] ?? null);
  });
  let intakeController: AbortController | undefined;
  const intake = async (paths: string[]) => {
    if (intakeController) throw new Error('A folder scan is already running.');
    intakeController = new AbortController();
    const current = settings.get();
    const exclude =
      current.outputMode === 'specific' && current.outputDir ? [current.outputDir] : [];
    if (current.outputMode === 'subfolder')
      exclude.push(...paths.map((path) => join(path, current.subfolder)));
    try {
      return await catalog.intake(paths, {
        signal: intakeController.signal,
        exclude,
        excludeNames: [
          current.subfolder,
          current.originalSubfolder,
          current.protectedCustomSubfolder,
          '_JXLBC_Originals',
          '_JXLBC_Out',
          '_JXLBC_Output',
          '_Originals',
          '_JXL_Output',
          'Originals [preserved]',
          'jxl_output',
          'Originals'
        ],
        isGenerated: (path) => generatedOutputs.contains(path)
      });
    } finally {
      intakeController = undefined;
    }
  };
  handle(channels.cancelIntake, () => intakeController?.abort());
  handle(channels.archiveQueue, async () => {
    if (batch.running) throw new Error('Stop the batch before archiving its queue.');
    return retryLocked(async () => batch.archiveQueue(), AbortSignal.timeout(10000));
  });
  handle(channels.recoverQueue, async (value) => {
    const includeInterrupted = z.boolean().optional().parse(value) ?? false;
    if (batch.running) throw new Error('Stop the batch before recovering its queue.');
    const checkpoint = batch.recoverQueue();
    if (!checkpoint) return null;
    const recoverable = checkpoint.files.filter(
      (file) =>
        checkpoint.states[file.id] === 'pending' ||
        (includeInterrupted && checkpoint.states[file.id] === 'active') ||
        checkpointReviewResult(checkpoint, file.id)
    );
    const loaded = await intake(recoverable.map((file) => file.path));
    const needsReview: NonNullable<import('../../shared/types').QueueRecovery['needsReview']> = [];
    for (const item of loaded.files) {
      const original = recoverable.find(
        (file) => file.path.toLowerCase() === item.path.toLowerCase()
      );
      const review = original ? checkpointReviewResult(checkpoint, original.id) : undefined;
      const unchanged = original
        ? review
          ? reviewFileMatches(checkpoint, original)
          : pendingFileMatches(checkpoint, original) ||
            (includeInterrupted && interruptedFileMatches(checkpoint, original))
        : false;
      if (!original || (!review && !unchanged)) {
        loaded.errors.push({
          path: item.path,
          message: 'File changed since the queue was saved; add it manually to convert.'
        });
        continue;
      }
      if (
        original?.relativeDirectory &&
        !isAbsolute(original.relativeDirectory) &&
        !original.relativeDirectory.split(/[\\/]/).includes('..')
      ) {
        item.relativeDirectory = original.relativeDirectory;
        catalog.setRelativeDirectory(item.id, original.relativeDirectory);
      }
      if (
        original?.colorInterpretation &&
        !loaded.errors.some((error) => error.path === item.path)
      ) {
        validateColorInterpretation(item.path, original.colorInterpretation);
        item.colorInterpretation = original.colorInterpretation;
        catalog.setColorInterpretation(item.id, original.colorInterpretation);
      }
      if (original?.encodingOverrides && !loaded.errors.some((error) => error.path === item.path)) {
        item.encodingOverrides = original.encodingOverrides;
        catalog.setEncodingOverrides(item.id, original.encodingOverrides);
      }
      if (original?.exrSelection && !loaded.errors.some((error) => error.path === item.path)) {
        item.exrSelection = original.exrSelection;
        catalog.setExrSelection(item.id, original.exrSelection);
      }
      if (
        original?.reviewedSourceIdentity &&
        !loaded.errors.some((error) => error.path === item.path)
      ) {
        item.reviewedSourceIdentity = original.reviewedSourceIdentity;
        catalog.setReviewedSourceIdentity(item.id, original.reviewedSourceIdentity);
      }
      if (review) {
        if (!unchanged) {
          delete item.reviewedSourceIdentity;
          catalog.setReviewedSourceIdentity(item.id, undefined);
        }
        needsReview.push({
          fileId: item.id,
          reviewIssue: unchanged ? review.reviewIssue : 'source-changed',
          message: unchanged
            ? (review.message ?? 'Review this file before converting.')
            : 'Source changed since this review was saved. Review the current file again before converting.'
        });
      }
    }
    const changed = new Set(loaded.errors.map((error) => error.path.toLowerCase()));
    // A rejected recovery entry may already be in the user's current queue.
    // Exclude it from recovery without invalidating its existing catalog ID.
    loaded.files = loaded.files.filter((file) => !changed.has(file.path.toLowerCase()));
    return {
      intake: loaded,
      settings: includeInterrupted
        ? {
            ...checkpoint.settings,
            existingAction: 'rename-new' as const,
            originalAction: 'keep' as const,
            protectOriginals: true,
            protectedOriginalAction: 'keep' as const
          }
        : checkpoint.settings,
      ...(needsReview.length ? { needsReview } : {})
    };
  });
  handle(channels.saveQueue, async (value) => {
    if (batch.running) throw new Error('Stop the batch before saving its queue.');
    const request = z
      .object({
        fileIds: z.array(z.string().uuid()).max(10000),
        settings: settingsSchema,
        colorInterpretations: colorInterpretationsSchema.optional(),
        encodingOverrides: encodingOverridesSchema.optional(),
        exrSelections: exrSelectionsSchema.optional(),
        reviewedSourceIdentities: reviewedSourceIdentitiesSchema.optional()
      })
      .strict()
      .parse(value);
    const files = applyReviewedSourceIdentities(
      applyFileEncodingOverrides(
        applyExrSelections(
          applyColorInterpretations(catalog.resolve(request.fileIds), request.colorInterpretations),
          request.exrSelections
        ),
        request.encodingOverrides
      ),
      request.reviewedSourceIdentities
    );
    const result = await dialog.showSaveDialog(window, {
      title: 'Save remaining queue',
      filters: [{ name: 'JXL queue', extensions: ['json'] }]
    });
    if (result.canceled || !result.filePath) return false;
    await writeFile(
      result.filePath,
      JSON.stringify(await createSavedQueue(files, request.settings), null, 2),
      { encoding: 'utf8', flag: 'wx' }
    );
    for (const file of files) {
      catalog.setColorInterpretation(file.id, file.colorInterpretation);
      catalog.setEncodingOverrides(file.id, file.encodingOverrides);
      catalog.setExrSelection(file.id, file.exrSelection);
      catalog.setReviewedSourceIdentity(file.id, file.reviewedSourceIdentity);
    }
    return true;
  });
  handle(channels.loadQueue, async () => {
    if (batch.running) throw new Error('Stop the batch before loading a queue.');
    const file = await chooseFile(['json']);
    if (!file) return null;
    const saved = savedQueueSchema.parse(JSON.parse(await readFile(file, 'utf8')));
    if (saved.version === 2)
      return {
        intake: {
          files: [],
          cancelled: false,
          errors: saved.files.map((entry) => ({
            path: entry.path,
            message: 'Older saved queues do not contain file identities; add this file manually.'
          }))
        },
        settings: saved.settings
      };
    const loaded = await intake(saved.files.map((entry) => entry.path));
    const accepted = [];
    for (const item of loaded.files) {
      const savedItem = saved.files.find(
        (entry) => entry.path.toLowerCase() === item.path.toLowerCase()
      );
      if (!savedItem || !(await savedFileMatches(item.path, savedItem.identity))) {
        loaded.errors.push({
          path: item.path,
          message: 'File changed since the queue was saved; add it manually.'
        });
        continue;
      }
      item.relativeDirectory = savedItem.relativeDirectory;
      catalog.setRelativeDirectory(item.id, savedItem.relativeDirectory);
      if (savedItem.colorInterpretation) {
        validateColorInterpretation(item.path, savedItem.colorInterpretation);
        item.colorInterpretation = savedItem.colorInterpretation;
        catalog.setColorInterpretation(item.id, savedItem.colorInterpretation);
      }
      if (savedItem.encodingOverrides) {
        item.encodingOverrides = savedItem.encodingOverrides;
        catalog.setEncodingOverrides(item.id, savedItem.encodingOverrides);
      }
      if (savedItem.exrSelection) {
        item.exrSelection = savedItem.exrSelection;
        catalog.setExrSelection(item.id, savedItem.exrSelection);
      }
      if (savedItem.reviewedSourceIdentity) {
        item.reviewedSourceIdentity = savedItem.reviewedSourceIdentity;
        catalog.setReviewedSourceIdentity(item.id, savedItem.reviewedSourceIdentity);
      }
      accepted.push(item);
    }
    loaded.files = accepted;
    return { intake: loaded, settings: saved.settings };
  });
  handle(channels.selectFolder, async () => {
    const result = await dialog.showOpenDialog(window, { properties: ['openDirectory'] });
    return result.canceled ? { files: [], errors: [], cancelled: true } : intake(result.filePaths);
  });
  handle(channels.selectFiles, async () => {
    const result = await dialog.showOpenDialog(window, {
      properties: ['openFile', 'multiSelections'],
      filters: [{ name: 'Supported images', extensions: imageExtensions }]
    });
    return result.canceled ? { files: [], errors: [], cancelled: true } : intake(result.filePaths);
  });
  handle(channels.addDroppedFiles, (paths) =>
    intake(z.array(z.string().min(1).max(32767)).max(10000).parse(paths))
  );
  handle(channels.thumbnail, (id) => thumbnails.get(z.string().uuid().parse(id)));
  handle(channels.fileDetails, async (value) => {
    const id = z.string().uuid().parse(value);
    const info = await metadata.get(id);
    return {
      metadata: info.value?.metadata ?? {},
      reviewIssue: info.value?.reviewIssue,
      metadataError: info.error
    };
  });
  handle(channels.previewDetails, async (value) => {
    const preview = await thumbnails.getResult(z.string().uuid().parse(value));
    return { preview: preview.value, previewError: preview.error };
  });
  handle(channels.colorPreviews, (value) => {
    const request = z
      .object({
        fileId: z.string().uuid(),
        settings: settingsSchema,
        exrSelection: exrChannelSelectionSchema.optional()
      })
      .strict()
      .parse(value);
    if (request.settings.cjxlPath !== settings.get().cjxlPath)
      throw new Error(
        'Color preview must use the saved encoder. Save the encoder selection first.'
      );
    const file = catalog.resolve([request.fileId])[0];
    applyExrSelections(
      [file],
      request.exrSelection ? { [file.id]: request.exrSelection } : undefined
    );
    return colorPreviews.get(request.fileId, request.settings, request.exrSelection);
  });
  handle(channels.exrChannels, (value) => {
    const file = catalog.resolve([z.string().uuid().parse(value)])[0];
    return inspectExrChannels(file.path);
  });
  handle(channels.cancelColorPreviews, (value) =>
    colorPreviews.cancel(z.string().uuid().parse(value))
  );
  handle(channels.startBatch, async (value) => {
    const request = z
      .object({
        fileIds: z.array(z.string().uuid()).min(1).max(10000),
        settings: settingsSchema,
        colorInterpretations: colorInterpretationsSchema.optional(),
        encodingOverrides: encodingOverridesSchema.optional(),
        exrSelections: exrSelectionsSchema.optional(),
        reviewedSourceIdentities: reviewedSourceIdentitiesSchema.optional()
      })
      .strict()
      .parse(value);
    const files = applyReviewedSourceIdentities(
      applyFileEncodingOverrides(
        applyExrSelections(
          applyColorInterpretations(catalog.resolve(request.fileIds), request.colorInterpretations),
          request.exrSelections
        ),
        request.encodingOverrides
      ),
      request.reviewedSourceIdentities
    );
    await access(request.settings.cjxlPath);
    if (batch.running) throw new Error('A batch is already running.');
    for (const file of files) {
      catalog.setColorInterpretation(file.id, file.colorInterpretation);
      catalog.setEncodingOverrides(file.id, file.encodingOverrides);
      catalog.setExrSelection(file.id, file.exrSelection);
      catalog.setReviewedSourceIdentity(file.id, file.reviewedSourceIdentity);
    }
    const promise = batch.run(files, request.settings);
    setBatchPromise(
      promise.catch((error) => {
        diagnostics.record('Batch planning', error);
        // File-level failures are events. Planning failures are reported here.
        if (!window.isDestroyed())
          window.webContents.send(channels.conversion, {
            type: 'file',
            fileId: '',
            name: 'Batch',
            status: 'error',
            message: error instanceof Error ? error.message : 'Batch failed.'
          });
      })
    );
  });
  handle(channels.cancelBatch, () => batch.cancel());
  handle(channels.clearPreviousResults, () => {
    if (batch.running) throw new Error('Wait for the current batch to finish.');
    historyVisibility.clearResults(batch.recoverQueue()?.results ?? {});
  });
  handle(channels.clearArchivedQueues, () => {
    if (batch.running) throw new Error('Wait for the current batch to finish.');
    historyVisibility.clearArchives(batch.archivedQueues());
  });
  handle(channels.pauseBatch, (value) => batch.setPaused(z.boolean().parse(value)));
  handle(channels.dismissOriginalReviews, async (value) => {
    await batch.dismissOriginalReviews(z.array(z.string().uuid()).min(1).max(10000).parse(value));
  });
  handle(channels.retryOriginal, async (value) => {
    const review = await batch.retryOriginal(z.string().uuid().parse(value));
    catalog.applyOriginalReview(review);
    return review;
  });
  handle(channels.reviewOriginal, async (value) => {
    const request = z
      .object({ id: z.string().uuid(), action: z.enum(['move', 'archive', 'recycle', 'delete']) })
      .strict()
      .parse(value);
    const review = await batch.retryOriginal(request.id, request.action);
    catalog.applyOriginalReview(review);
    return review;
  });
  handle(channels.exportResults, async (value) => {
    const rows = conversionResultsSchema.parse(value);
    const result = await dialog.showSaveDialog(window, {
      title: 'Export conversion results',
      filters: [{ name: 'JSON', extensions: ['json'] }]
    });
    if (result.canceled || !result.filePath) return false;
    await writeFile(result.filePath, JSON.stringify(rows, null, 2), {
      encoding: 'utf8',
      flag: 'wx'
    });
    return true;
  });
  handle(channels.revealOutput, async (value) => {
    const id = z.string().uuid().parse(value);
    const path = batch.outputFor(id);
    if (!path) throw new Error('No output is available for this file.');
    await access(path);
    shell.showItemInFolder(path);
  });
  handle(channels.revealSavedOutput, async (value) => {
    const request = z
      .object({
        archivePath: z.string().min(1).max(32767).optional(),
        resultIndex: z.number().int().min(0).max(9999),
        expectedOutputPath: z.string().min(1).max(32767)
      })
      .strict()
      .parse(value);
    // An archive path is only a record selector. Never open a renderer-supplied
    // output path or read an archive outside the main process's own inventory.
    const results = request.archivePath
      ? batch.archivedQueues().find((archive) => archive.path === request.archivePath)?.results
      : historyVisibility.visibleResults(batch.recoverQueue()?.results ?? {});
    const result = results?.[request.resultIndex];
    const path = result?.status === 'success' ? result.outputPath : undefined;
    if (
      !path ||
      path !== request.expectedOutputPath ||
      !isAbsolute(path) ||
      !(await stat(path)).isFile()
    )
      throw new Error('No saved output is available for this result.');
    shell.showItemInFolder(path);
  });
  handle(channels.minimize, () => window.minimize());
  handle(channels.toggleMaximize, () => toggleMaximize(window));
  handle(channels.close, () => {
    setImmediate(() => {
      if (!window.isDestroyed()) window.close();
    });
  });
}
