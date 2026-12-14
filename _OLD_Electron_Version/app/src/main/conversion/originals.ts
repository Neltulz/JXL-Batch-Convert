import { constants } from 'node:fs';
import { copyFile, open } from 'node:fs/promises';
import { basename, dirname, extname, join, parse } from 'node:path';
import { randomUUID } from 'node:crypto';
import type { InputFile, OriginalReview, Settings } from '../../shared/types';
import {
  SourceSnapshot,
  identifyFile,
  sameIdentity,
  sameVerifiedOutput,
  type FileIdentity
} from './source-identity';
import { OriginalJournal, reviewOf, type OriginalRecord } from './original-journal';
import { inspectSourceContent, protectionReasons, type SourceContent } from './original-protection';
import {
  verifyOriginalEligibility,
  verifyPreservedOutput,
  verifyArchivePreview,
  hasOutputAlpha,
  type OriginalValidationTools
} from './original-verification';
import { pathKey, prepareDirectory, uniquePath } from './output';
import { ConversionCancelled, runTool } from './encoder';
import { retryLocked } from './retry';
import { confirmSourceRemoval, markRetryableRemovalError } from './confirm-source-removal';
import { jxrDecoder } from './jxr';
import {
  recycleStagingPath,
  withRecycleStaging,
  recoverRecycleStagingDirectory
} from './recycle-staging';
import { createOriginalArchive } from './archive-original';
import { isSourceFullyOpaque } from './source-opacity';
import { archiveSettingsLabel } from '../../shared/archive-settings';
import type { CreatedDirectories } from './created-directories';

export interface OriginalServices {
  journalDirectory: string;
  /** Tests may inject shell-free behavior. Production recycles inside the guard. */
  recycle?: (path: string) => Promise<void>;
  /** Enable only with the native staging guard; shell receives a sealed staged path. */
  safeRecycle?: boolean;
  quiesceSource?: (fileId: string) => Promise<() => void>;
  sourceMoved?: (fileId: string, path: string) => void;
  sourceRemoved?: (fileId: string) => void;
  status?: (fileId: string, name: string, message: string) => void;
}
export interface OriginalContext {
  record: OriginalRecord;
  source?: SourceSnapshot;
  content?: SourceContent;
  journalReady: boolean;
}
export function originalDecision(
  settings: Settings,
  inputBytes: number,
  outputBytes: number,
  reasons: string[],
  sourcePath = ''
): OriginalRecord['action'] {
  if (settings.keepOriginalIfNotSmaller && outputBytes >= inputBytes) return 'keep';
  if (/\.(?:jpe?g|jpe|jfif)$/i.test(sourcePath) && settings.protectedOriginalAction === 'archive')
    return settings.originalAction;
  if (settings.protectOriginals && reasons.length) return settings.protectedOriginalAction;
  return settings.originalAction;
}
export class OriginalFileService {
  private journal?: OriginalJournal;
  private services?: OriginalServices;
  private reserved = new Set<string>();
  private reservationQueue: Promise<unknown> = Promise.resolve();
  private directories?: CreatedDirectories;
  setCreatedDirectories(directories?: CreatedDirectories): void {
    this.directories = directories;
  }
  private prepareDestination(path: string): Promise<void> {
    return this.directories ? this.directories.prepare(path) : prepareDirectory(path);
  }
  constructor(
    private readonly tools: OriginalValidationTools,
    private readonly imageDecoder?: string
  ) {}
  configure(services: OriginalServices): void {
    this.services = services;
    this.journal = new OriginalJournal(
      services.journalDirectory,
      this.imageDecoder && process.platform === 'win32'
        ? (source, destination) =>
            recoverRecycleStagingDirectory(
              join(dirname(dirname(this.imageDecoder!)), 'remove-original.exe'),
              source,
              destination
            )
        : undefined
    );
  }
  recovery(): Promise<OriginalReview[]> {
    return this.journal?.recover() ?? Promise.resolve([]);
  }
  async dismissReviews(ids: string[]): Promise<void> {
    if (!this.journal) throw new Error('Recovery journal is unavailable.');
    await this.journal.dismiss(ids);
  }
  async retry(
    id: string,
    signal: AbortSignal,
    choice?: 'move' | 'archive' | 'recycle' | 'delete'
  ): Promise<OriginalReview> {
    if (!this.journal) throw new Error('Recovery journal is unavailable.');
    const record = await this.journal.read(id, !!choice);
    if (
      choice &&
      (record.status !== 'kept' || record.phase !== 'complete' || !record.reasons.length)
    )
      throw new Error('Only a kept protected original can be reviewed with a new action.');
    if (!sameVerifiedOutput(record.outputIdentity!, await identifyFile(record.outputPath, signal)))
      throw new Error('Converted output changed; original retained.');
    let sourcePath = record.sourcePath;
    if (record.action === 'recycle' && record.destinationPath) {
      try {
        const staged = await identifyFile(record.destinationPath, signal);
        const expected = record.stagedIdentity ?? record.sourceIdentity!;
        if (
          !(['device', 'inode', 'size', 'sha256'] as const).every(
            (key) => staged[key] === expected[key]
          )
        )
          throw new Error('Staged original changed; no action was taken.');
        record.stagedIdentity = staged;
        sourcePath = record.destinationPath;
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error;
        if (record.stagedIdentity)
          throw new Error('Staged original is missing; no action was taken.');
      }
    }
    const source = await SourceSnapshot.capture(sourcePath, signal);
    try {
      if (!sameIdentity(record.stagedIdentity ?? record.sourceIdentity!, source.identity))
        throw new Error('Original changed; no action was taken.');
      const content = await inspectSourceContent(
        sourcePath,
        this.imageDecoder,
        AbortSignal.any([signal, AbortSignal.timeout(30000)])
      ).catch((error) => {
        if (signal.aborted) throw error;
        return undefined;
      });
      const freshReasons = protectionReasons(record.sourcePath, content, record.settings);
      record.reasons = [...new Set([...record.reasons, ...freshReasons])];
      const context: OriginalContext = { record, source, content, journalReady: true };
      return await this.finish(
        context,
        source.identity.size,
        record.outputIdentity!.size,
        signal,
        choice
      );
    } finally {
      await source.close();
    }
  }
  async reserve(paths: string[]): Promise<void> {
    this.reserved = new Set(await Promise.all(paths.map(pathKey)));
  }
  async begin(
    file: InputFile,
    output: string,
    settings: Settings,
    signal: AbortSignal
  ): Promise<OriginalContext> {
    const context: OriginalContext = {
      journalReady: false,
      record: {
        version: 1,
        id: randomUUID(),
        fileId: file.id,
        sourcePath: file.path,
        outputPath: output,
        status: 'pending',
        reasons: [],
        message: 'Conversion in progress; original untouched.',
        settings,
        archiveOriginalAction: settings.originalAction,
        conversion: 'encoding',
        action: settings.originalAction,
        phase: 'planned',
        updatedAt: new Date().toISOString()
      }
    };
    try {
      context.source = await SourceSnapshot.capture(file.path, signal);
      context.record.sourceIdentity = context.source.identity;
      const captured = file.sourceTimes;
      context.record.sourceTimes =
        captured &&
        captured.inode !== '0' &&
        captured.inode === context.source.identity.inode &&
        captured.modifiedNs === context.source.identity.modified &&
        captured.size === context.source.identity.size
          ? { accessNs: captured.accessNs, modifiedNs: captured.modifiedNs }
          : context.source.times;
    } catch (error) {
      if (signal.aborted) throw error;
      context.record.reasons.push(
        error instanceof Error ? error.message : 'Source identity is uncertain.'
      );
    }
    try {
      context.content = await inspectSourceContent(
        file.path,
        this.imageDecoder,
        AbortSignal.any([signal, AbortSignal.timeout(30000)])
      );
    } catch (error) {
      if (signal.aborted) {
        await context.source?.close();
        throw error;
      }
    }
    context.record.reasons.push(...protectionReasons(file.path, context.content, settings));
    if (this.journal) {
      try {
        await this.journal.write(context.record);
        context.journalReady = true;
      } catch {
        context.record.reasons.push('The recovery journal could not be durably written.');
      }
    }
    return context;
  }
  async finish(
    context: OriginalContext,
    inputBytes: number,
    outputBytes: number,
    signal: AbortSignal,
    choice?: 'move' | 'archive' | 'recycle' | 'delete'
  ): Promise<OriginalReview> {
    const { record, source, content } = context;
    record.conversion = 'committed';
    const notSmaller = record.settings.keepOriginalIfNotSmaller && outputBytes >= inputBytes;
    // Only scan when alpha-related protection would otherwise change the
    // action and the JXL actually omitted its alpha channel.
    const alphaReasons = [
      'RGB values under fully transparent pixels may be discarded.',
      'Alpha is encoded with a lossy distance.'
    ];
    if (
      !notSmaller &&
      source &&
      content?.alpha &&
      record.reasons.some((reason) => alphaReasons.includes(reason)) &&
      this.tools.inspector &&
      this.imageDecoder
    ) {
      try {
        const info = await runTool(
          this.tools.inspector,
          ['-v', record.outputPath],
          AbortSignal.any([signal, AbortSignal.timeout(30000)])
        );
        if (
          !hasOutputAlpha(info.stdout + info.stderr) &&
          (await isSourceFullyOpaque(record.sourcePath, this.imageDecoder, content, signal))
        ) {
          content.alphaOpaque = true;
          record.reasons = record.reasons.filter((reason) => !alphaReasons.includes(reason));
        }
      } catch (error) {
        if (signal.aborted) throw error;
      }
    }
    const jpeg = /\.(?:jpe?g|jpe|jfif)$/i.test(record.sourcePath);
    const normalJpegHandling =
      jpeg && !choice && record.settings.protectedOriginalAction === 'archive';
    record.action =
      choice ??
      originalDecision(record.settings, inputBytes, outputBytes, record.reasons, record.sourcePath);
    const keepProtectedInInput =
      record.action === 'move' &&
      record.settings.protectedOriginalDestination === 'input' &&
      (!!choice ||
        (!normalJpegHandling && record.settings.protectOriginals && record.reasons.length > 0));
    if (keepProtectedInInput) record.action = 'keep';
    if (record.action === 'keep') {
      try {
        const committedIdentity = await identifyFile(record.outputPath, signal);
        if (record.outputIdentity && !sameVerifiedOutput(record.outputIdentity, committedIdentity))
          throw new Error('Converted output changed.');
        record.outputIdentity = committedIdentity;
      } catch {
        record.outputIdentity = undefined;
        record.reasons.push(
          'Committed output identity could not be recorded; no original action is allowed.'
        );
      }
      record.status = 'kept';
      record.phase = 'complete';
      record.message = notSmaller
        ? 'Original kept because the output is not smaller.'
        : record.settings.protectOriginals && record.reasons.length
          ? 'Protected original kept in place.'
          : 'Original kept in place.';
      return this.persist(context);
    }
    let release: (() => void) | undefined;
    try {
      if (signal.aborted) throw new ConversionCancelled();
      if (!source) throw new Error('Source identity is uncertain; original left untouched.');
      if (!context.journalReady || !this.journal)
        throw new Error('A durable recovery journal is required for original-file actions.');
      const beforeVerification = await identifyFile(record.outputPath, signal);
      if (record.outputIdentity && !sameVerifiedOutput(record.outputIdentity, beforeVerification))
        throw new Error('Converted output changed; original retained.');
      const protectedMove =
        record.action === 'move' &&
        (!!choice ||
          (!normalJpegHandling && record.settings.protectOriginals && record.reasons.length > 0));
      const validation =
        record.action === 'archive' || (jpeg && record.action === 'move')
          ? await verifyArchivePreview(
              record.outputPath,
              content,
              this.tools,
              signal,
              record.sourcePath,
              this.imageDecoder ? jxrDecoder(this.imageDecoder) : undefined,
              this.imageDecoder
            )
          : protectedMove &&
              [
                '.exr',
                '.psd',
                '.psb',
                '.tif',
                '.tiff',
                '.tga',
                '.icb',
                '.vda',
                '.vst',
                '.ico',
                '.cur',
                '.jxr',
                '.wdp',
                '.hdp'
              ].includes(extname(record.sourcePath).toLowerCase())
            ? await verifyPreservedOutput(
                record.outputPath,
                record.sourcePath,
                content,
                record.settings,
                this.tools,
                signal,
                this.imageDecoder ? jxrDecoder(this.imageDecoder) : undefined
              )
            : await verifyOriginalEligibility(
                record.outputPath,
                content,
                record.settings,
                this.tools,
                signal,
                record.sourcePath,
                this.imageDecoder
              );
      if (!validation.verified) throw new Error(validation.reasons.join(' '));
      await source.assertUnchanged(signal);
      record.outputIdentity = await identifyFile(record.outputPath, signal);
      if (!sameVerifiedOutput(beforeVerification, record.outputIdentity))
        throw new Error('Output changed during verification; original left untouched.');
      // Flush the verified output before any operation that removes the source path.
      const output = await open(record.outputPath, 'r+');
      try {
        await output.sync();
      } finally {
        await output.close();
      }
      record.phase = 'verified';
      if (!this.services?.quiesceSource)
        throw new Error('Thumbnail coordination is unavailable; original kept.');
      release = await this.services.quiesceSource(record.fileId);
      if (signal.aborted) throw new ConversionCancelled();
      await source.assertUnchanged(signal);
      if (!sameVerifiedOutput(record.outputIdentity, await identifyFile(record.outputPath, signal)))
        throw new Error('Verified output changed; original left untouched.');
      if (record.action === 'move') {
        const protectedMove =
          !!choice ||
          (!normalJpegHandling && record.settings.protectOriginals && record.reasons.length > 0);
        record.destinationPath = await this.reserveDestination(
          record.sourcePath,
          record.settings,
          protectedMove
        );
      }
      if (record.action === 'archive') {
        if (!this.imageDecoder || process.platform !== 'win32')
          throw new Error('Safe 7-Zip archive handling is unavailable; original kept.');
        record.destinationPath = await this.reserveArchiveDestination(
          record.sourcePath,
          record.settings
        );
      }
      if (record.action === 'recycle') {
        if (!this.services?.safeRecycle || !this.imageDecoder || process.platform !== 'win32')
          throw new Error(
            'Safe Recycle Bin handling is unavailable on this system; original kept.'
          );
        record.destinationPath ??= recycleStagingPath(record.sourcePath);
      }
      record.phase = 'action-intent';
      await this.journal.write(record);
      if (signal.aborted) throw new ConversionCancelled();
      await source.assertUnchanged(signal);
      if (!sameVerifiedOutput(record.outputIdentity, await identifyFile(record.outputPath, signal)))
        throw new Error('Verified output changed; original left untouched.');
      if (record.action === 'delete') {
        await this.removeSource(source, record.outputPath, record.outputIdentity, signal);
        record.status = 'deleted';
        this.services.sourceRemoved?.(record.fileId);
        record.message = 'Original permanently deleted.';
      } else if (record.action === 'recycle') {
        await source.close();
        await withRecycleStaging(
          join(dirname(dirname(this.imageDecoder!)), 'remove-original.exe'),
          { path: source.path, identity: source.identity },
          { path: record.outputPath, identity: record.outputIdentity },
          record.destinationPath!,
          !!record.stagedIdentity,
          signal,
          async (assertGuardAlive, recycleNative) => {
            record.stagedIdentity = await identifyFile(record.destinationPath!, signal);
            record.phase = 'destination-written';
            // Never ask the shell to recycle until the staging identity is durable.
            await this.journal!.write(record);
            this.services!.sourceMoved?.(record.fileId, record.destinationPath!);
            if (signal.aborted) throw new ConversionCancelled();
            this.services!.status?.(
              record.fileId,
              basename(record.sourcePath),
              'Waiting for the active Recycle Bin operation. Stopping waits for Windows to finish; the original and verified output remain guarded.'
            );
            // Journal writes yield to the event loop. A native crash during them
            // must stop recycling before the now-unprotected output can change.
            assertGuardAlive();
            if (this.services!.recycle) await this.services!.recycle(record.destinationPath!);
            else await recycleNative();
            record.status = 'recycled';
            this.services!.sourceRemoved?.(record.fileId);
            record.message = `Original moved to the Recycle Bin. Restore returns it to staging: ${record.destinationPath}.`;
          }
        );
      } else if (record.action === 'archive') {
        const tool = join(dirname(dirname(this.imageDecoder!)), '7za.exe');
        const times = record.sourceTimes ?? source.times;
        if (times.modifiedNs !== source.identity.modified)
          throw new Error('Original modification time changed; original kept.');
        this.services!.status?.(
          record.fileId,
          basename(record.sourcePath),
          'Archiving original with 7-Zip Ultra…'
        );
        await retryLocked(() => this.prepareDestination(record.destinationPath!), signal);
        record.archiveIdentity = await createOriginalArchive(
          record.sourcePath,
          record.destinationPath!,
          tool,
          times,
          signal,
          record.settings,
          { outputPath: record.outputPath, decoder: this.imageDecoder! }
        );
        record.phase = 'destination-written';
        await this.journal.write(record);
        if (signal.aborted) throw new ConversionCancelled();
        await source.assertUnchanged(signal);
        if (
          !sameVerifiedOutput(record.outputIdentity, await identifyFile(record.outputPath, signal))
        )
          throw new Error('Verified output changed; original left untouched.');
        await this.removeSource(
          source,
          record.outputPath,
          record.outputIdentity,
          signal,
          { path: record.destinationPath!, identity: record.archiveIdentity },
          { tool, times }
        );
        record.status = 'archived';
        this.services!.sourceRemoved?.(record.fileId);
        record.message = `Original verified and archived to ${record.destinationPath}.`;
      } else {
        await this.prepareDestination(record.destinationPath!);
        // COPYFILE_EXCL cannot overwrite a destination created by another process.
        // Cross-volume moves deliberately copy, verify, flush, journal, then remove.
        await retryLocked(
          () => copyFile(record.sourcePath, record.destinationPath!, constants.COPYFILE_EXCL),
          signal
        );
        const preserved = await identifyFile(record.destinationPath!, signal);
        if (preserved.size !== source.identity.size || preserved.sha256 !== source.identity.sha256)
          throw new Error('Preserved copy did not match the original; source retained for review.');
        const destination = await open(record.destinationPath!, 'r+');
        try {
          await destination.sync();
        } finally {
          await destination.close();
        }
        record.phase = 'destination-written';
        await this.journal.write(record);
        if (signal.aborted) throw new ConversionCancelled();
        await source.assertUnchanged(signal);
        if (
          !sameVerifiedOutput(record.outputIdentity, await identifyFile(record.outputPath, signal))
        )
          throw new Error('Verified output changed; original left untouched.');
        await this.removeSource(source, record.outputPath, record.outputIdentity, signal, {
          path: record.destinationPath!,
          identity: preserved
        });
        record.status = 'moved';
        this.services.sourceMoved?.(record.fileId, record.destinationPath!);
        record.message = `Original moved to ${record.destinationPath}.`;
      }
      record.phase = 'complete';
      return await this.persist(context);
    } catch (error) {
      if (record.action === 'recycle' && record.status === 'recycled') {
        record.phase = 'complete';
        record.message += ` Staging recovery permissions could not be finalized: ${error instanceof Error ? error.message : 'unknown failure'}. The Recycle Bin operation already succeeded.`;
        return this.persist(context);
      }
      record.status = signal.aborted ? 'kept' : 'blocked';
      record.message = signal.aborted
        ? 'Original action cancelled; review any preserved copy before retrying.'
        : `Original action not completed: ${error instanceof Error ? error.message : 'unknown failure'}`;
      if (record.action === 'archive' && record.archiveIdentity && record.destinationPath)
        record.message += ` The verified archive is available at ${record.destinationPath}; review it and the original path before retrying.`;
      if (record.action === 'recycle' && record.destinationPath)
        record.message += ` Review recycle staging at ${record.destinationPath}; no permanent-deletion fallback was used. Recycle Bin Restore returns to that staging location.`;
      // Keep intermediate phases: a crash or failed completion write must stay reviewable.
      if (record.phase === 'planned' || record.phase === 'verified') record.phase = 'complete';
      return this.persist(context);
    } finally {
      release?.();
    }
  }
  async failed(context: OriginalContext, cancelled: boolean): Promise<void> {
    context.record.conversion = cancelled ? 'cancelled' : 'failed';
    context.record.status = 'kept';
    context.record.phase = 'complete';
    context.record.message = `${cancelled ? 'Cancelled' : 'Failed'} conversion; original left untouched.`;
    await this.persist(context);
  }
  private async persist(context: OriginalContext): Promise<OriginalReview> {
    if (context.journalReady && this.journal) {
      try {
        await this.journal.write(context.record);
      } catch {
        context.record.message += ' The journal update failed; recovery review is required.';
      }
    }
    return reviewOf(context.record);
  }
  private async removeSource(
    source: SourceSnapshot,
    outputPath: string,
    outputIdentity: FileIdentity,
    signal: AbortSignal,
    preserved?: { path: string; identity: FileIdentity },
    archive?: { tool: string; times: import('./source-identity').SourceTimes }
  ): Promise<void> {
    if (!this.imageDecoder || process.platform !== 'win32')
      throw new Error('Safe native file removal is unavailable; original kept.');
    const helper = join(dirname(dirname(this.imageDecoder)), 'remove-original.exe');
    const id = source.identity;
    // The helper revalidates the source under its own exclusive handle. Release
    // ours first so deletion completes before the helper releases its output lock.
    await source.close();
    await retryLocked(async () => {
      try {
        return await runTool(
          helper,
          [
            source.path,
            id.device,
            id.inode,
            String(id.size),
            id.sha256,
            outputPath,
            outputIdentity.device,
            outputIdentity.inode,
            String(outputIdentity.size),
            outputIdentity.sha256,
            ...(preserved
              ? [
                  preserved.path,
                  preserved.identity.device,
                  preserved.identity.inode,
                  String(preserved.identity.size),
                  preserved.identity.sha256
                ]
              : []),
            ...(archive
              ? [
                  '--verified-archive',
                  archive.tool,
                  archive.times.accessNs,
                  archive.times.modifiedNs
                ]
              : [])
          ],
          signal,
          archive ? 2 * 60 * 60_000 : undefined
        );
      } catch (error) {
        markRetryableRemovalError(error);
        throw error;
      }
    }, signal);
    // Once deletion has been requested, check even if cancellation arrives. The
    // journal must not claim success while a file remains at the source path.
    await confirmSourceRemoval(source.path);
  }
  private reserveDestination(
    source: string,
    settings: Settings,
    protectedMove: boolean
  ): Promise<string> {
    const result = this.reservationQueue.then(async () => {
      const extension = extname(source);
      const name = `${settings.originalPrefix}${parse(basename(source)).name}${settings.originalSuffix}${extension}`;
      if (
        name.length > 255 ||
        /[<>:"/\\|?*\x00-\x1f]/.test(name) ||
        /[. ]$/.test(name) ||
        /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(name)
      )
        throw new Error('The moved-original filename is not a valid Windows filename.');
      const destination = await uniquePath(
        join(
          parse(source).dir,
          protectedMove && settings.protectedOriginalDestination === 'custom'
            ? settings.protectedCustomSubfolder
            : settings.originalSubfolder,
          name
        ),
        this.reserved
      );
      this.reserved.add(await pathKey(destination));
      return destination;
    });
    this.reservationQueue = result.catch(() => {});
    return result;
  }
  private reserveArchiveDestination(source: string, settings: Settings): Promise<string> {
    const result = this.reservationQueue.then(async () => {
      const name = `${basename(source)} [${archiveSettingsLabel(settings)}].7z`;
      if (name.length > 255) throw new Error('The archive filename is too long; original kept.');
      const destination = await uniquePath(
        join(
          dirname(source),
          ...(settings.protectedOriginalDestination === 'input'
            ? []
            : [
                settings.protectedOriginalDestination === 'custom'
                  ? settings.protectedCustomSubfolder
                  : settings.originalSubfolder
              ]),
          name
        ),
        this.reserved
      );
      this.reserved.add(await pathKey(destination));
      return destination;
    });
    this.reservationQueue = result.catch(() => {});
    return result;
  }
}
