import { verifyHighDepthOutput, verifyOutputBitDepth } from './verification';
import { iffTool, prepareIff, verifyIffColor, verifyIffLossless } from './iff';
import { isUntaggedSrgbCandidate } from './source-untagged';
import { copyOutputTimes } from './output-times';
import { CreatedDirectories } from './created-directories';
import { availableParallelism, freemem } from 'node:os';
import { balancedEncoderThreads, recommendedJobCount } from '../../shared/cpu-recommendations';
import { randomUUID } from 'node:crypto';
import { rm, stat } from 'node:fs/promises';
import type {
  BatchSummary,
  ConversionEvent,
  InputFile,
  OriginalReview,
  Settings
} from '../../shared/types';
import { encoderArguments } from './arguments';
import { EncoderCapabilities } from './encoder-capabilities';
import { ConversionCancelled, runEncoder, runTool } from './encoder';
import { commitOutput, commitUniqueOutput, planOutputs, type OutputPlan } from './output';
import { prepareAvif, type AvifTools, type PreparedAvif } from './avif';
import { prepareRaster, type PreparedRaster } from './raster';
import { rasterCoders } from '../../shared/formats';
import { dirname, extname, join } from 'node:path';
import { inspectImageProperties, type ImageProperties } from './image-properties';
import { prepareJxr, jxrDecoder, verifyJxrOutput } from './jxr';
import { exrFloatEncodingArguments, prepareExr, verifyExrAlphaOutput } from './exr';
import { verifyExrColorOutput, exrLinearColors } from './exr-color';
import { OriginalFileService, type OriginalContext, type OriginalServices } from './originals';
import { verifyDecodableOutput } from './original-verification';
import { checkResourceHeadroom, ResourceBudget } from './resources';
import { retryLocked } from './retry';
import { QueueCheckpoint } from './queue-checkpoint';
import { verifyJpegReconstruction } from './jpeg-reconstruction';
import type { GeneratedOutputs } from '../files/generated-outputs';
import { OutputTemporaryStore, type OwnedOutputTemporary } from './output-temporary';
import { identifyFile, sameIdentity, sameVerifiedOutput } from './source-identity';
import { withResourceMonitoring } from './resource-monitor';
import { prepareDuplicatePngEnd } from './png-duplicate-end';
import {
  applyColorInterpretations,
  effectiveExrColorAssumption
} from '../../shared/color-interpretation';
import {
  applyFileEncodingOverrides,
  effectiveFileSettings
} from '../../shared/file-encoding-settings';
import { ColorInterpretationRequired } from './color-interpretation-error';
import { applyReviewedSourceIdentities, hasFileOverrides } from '../../shared/reviewed-source';

type Encoder = typeof runEncoder;

/** Retry transient checkpoint locks without blocking the main process. */
async function writeCheckpoint(action: () => Promise<void>): Promise<void> {
  try {
    await retryLocked(action, AbortSignal.timeout(10000));
  } catch (error) {
    if (['EPERM', 'EBUSY', 'EACCES'].includes((error as NodeJS.ErrnoException)?.code ?? ''))
      throw new Error(
        'Could not save the batch recovery checkpoint because it is locked. The batch stopped safely; close programs holding the checkpoint and recover the queue.',
        { cause: error }
      );
    throw error;
  }
}
export class BatchService {
  private controller?: AbortController;
  private paused = false;
  private pauseWaiters = new Set<() => void>();
  private readonly originals: OriginalFileService;
  private reviews: OriginalReview[] = [];
  private outputs = new Map<string, string>();
  private checkpoint?: QueueCheckpoint;
  private generatedOutputs?: GeneratedOutputs;
  private temporaryStore?: OutputTemporaryStore;
  private originalActionRunning = false;
  private directories?: CreatedDirectories;
  private diagnostic?: (context: string, error: unknown) => void;
  get running(): boolean {
    return !!this.controller;
  }
  constructor(
    private readonly emit: (event: ConversionEvent) => void,
    private readonly encode: Encoder = runEncoder,
    private readonly avifTools?: AvifTools,
    private readonly imageDecoder?: string
  ) {
    this.originals = new OriginalFileService(
      {
        inspector: avifTools?.inspector,
        decoder: avifTools ? join(dirname(avifTools.inspector), 'djxl.exe') : undefined
      },
      imageDecoder
    );
  }
  configureOriginals(services: OriginalServices): void {
    if (this.running) throw new Error('Cannot change original-file services during a batch.');
    this.originals.configure(services);
    if (this.imageDecoder && process.platform === 'win32')
      this.temporaryStore = new OutputTemporaryStore(
        join(services.journalDirectory, 'output-temporaries'),
        join(dirname(dirname(this.imageDecoder)), 'remove-owned-temp.exe')
      );
  }
  configureDiagnostics(record: (context: string, error: unknown) => void): void {
    this.diagnostic = record;
  }
  configureGeneratedOutputs(inventory: GeneratedOutputs): void {
    this.generatedOutputs = inventory;
  }
  configureCheckpoint(file: string): void {
    this.checkpoint = new QueueCheckpoint(file);
  }
  recoverQueue() {
    return this.checkpoint?.read();
  }
  archivedQueues() {
    return this.checkpoint?.archives() ?? [];
  }
  archiveQueue(): string | undefined {
    return this.checkpoint?.archive();
  }
  async recovery(): Promise<OriginalReview[]> {
    await this.temporaryStore?.cleanup();
    return this.originals.recovery();
  }
  async dismissOriginalReviews(ids: string[]): Promise<void> {
    if (this.running || this.originalActionRunning)
      throw new Error('Another batch or original action is running.');
    this.originalActionRunning = true;
    try {
      await this.originals.dismissReviews(ids);
    } finally {
      this.originalActionRunning = false;
    }
  }
  async retryOriginal(
    id: string,
    choice?: 'move' | 'archive' | 'recycle' | 'delete'
  ): Promise<OriginalReview> {
    if (this.running || this.originalActionRunning)
      throw new Error('Another batch or original action is running.');
    this.originalActionRunning = true;
    const directories = new CreatedDirectories();
    this.originals.setCreatedDirectories(directories);
    try {
      return await this.originals.retry(id, AbortSignal.timeout(120000), choice);
    } finally {
      await directories
        .cleanup()
        .catch((error) => this.diagnostic?.('Empty folder cleanup', error));
      this.originals.setCreatedDirectories(undefined);
      this.originalActionRunning = false;
    }
  }
  outputFor(id: string): string | undefined {
    return this.outputs.get(id);
  }
  cancel(): void {
    this.controller?.abort();
    this.setPaused(false);
  }
  setPaused(paused: boolean): void {
    if (!this.running || this.paused === paused) return;
    this.paused = paused;
    this.emit({ type: 'pause-state', paused });
    if (!paused) {
      for (const wake of this.pauseWaiters) wake();
      this.pauseWaiters.clear();
    }
  }
  private async waitUntilResumed(): Promise<void> {
    while (this.paused) await new Promise<void>((resolve) => this.pauseWaiters.add(resolve));
  }
  async run(files: InputFile[], settings: Settings): Promise<void> {
    if (this.originalActionRunning) throw new Error('An original action is running.');
    if (this.running) throw new Error('A conversion batch is already running.');
    if (!files.length) throw new Error('Add at least one image.');
    files = applyReviewedSourceIdentities(
      applyFileEncodingOverrides(applyColorInterpretations(files))
    );
    const controller = new AbortController();
    this.controller = controller;
    const directories = new CreatedDirectories();
    this.directories = directories;
    this.originals.setCreatedDirectories(directories);
    this.reviews = [];
    const started = Date.now();
    const summary: BatchSummary = {
      succeeded: 0,
      failed: 0,
      needsReview: 0,
      skipped: 0,
      cancelled: false,
      inputBytes: 0,
      outputBytes: 0,
      elapsedMs: 0
    };
    let workerFailure: { error: unknown } | undefined;
    try {
      if (this.checkpoint)
        await writeCheckpoint(() => this.checkpoint!.beginDurably(files, settings));
      this.emit({ type: 'started', total: files.length });
      const properties = new Map<string, ImageProperties>();
      const sourceTimes = new Map<string, NonNullable<InputFile['sourceTimes']>>();
      for (const file of files) {
        if (controller.signal.aborted) throw new ConversionCancelled();
        if (!file.sourceTimes) {
          try {
            const info = await stat(file.path, { bigint: true });
            sourceTimes.set(file.id, {
              accessNs: String(info.atimeNs),
              modifiedNs: String(info.mtimeNs),
              inode: String(info.ino),
              size: Number(info.size)
            });
          } catch {
            /* Normal source validation reports unreadable files. */
          }
        }
        try {
          properties.set(
            file.id,
            await inspectImageProperties(
              file.path,
              {
                avifDecoder: this.avifTools?.decoder,
                jxlInspector: this.avifTools?.inspector,
                imageDecoder: this.imageDecoder
              },
              controller.signal
            )
          );
        } catch (error) {
          if (controller.signal.aborted) throw error;
          // Naming annotations must not prevent a conversion that the encoder
          // supports. Unknown metadata never becomes a guessed HDR/depth tag.
          this.emit({
            type: 'file',
            fileId: file.id,
            name: file.name,
            status: 'running',
            message: 'Image properties could not be inspected; filename metadata tags are omitted.'
          });
        }
      }
      const plans = await planOutputs(files, settings, properties, controller.signal);
      const capabilities =
        this.encode === runEncoder ? new EncoderCapabilities(settings.cjxlPath) : undefined;
      const resources = new ResourceBudget();
      await this.originals.reserve(
        plans.flatMap((plan) => [
          plan.file.path,
          plan.destination,
          ...(plan.fallbackDestination ? [plan.fallbackDestination] : []),
          ...(plan.backup ? [plan.backup] : [])
        ])
      );
      // This estimate limits concurrency; decoders may use more than the estimate.
      const memoryWorkers = Math.max(
        1,
        Math.floor(
          (freemem() - settings.minFreeMemoryMiB * 1024 ** 2) /
            (settings.estimatedJobMemoryMiB * 1024 ** 2)
        )
      );
      const logicalThreads = availableParallelism();
      const jobLimit =
        settings.encoderThreads === 'auto' ? recommendedJobCount(logicalThreads) : settings.maxJobs;
      const workers = Math.min(jobLimit, plans.length, memoryWorkers);
      const threads =
        settings.encoderThreads === 'auto'
          ? balancedEncoderThreads(logicalThreads, workers)
          : settings.encoderThreads;
      let next = 0;
      let completed = 0;
      const worker = async (): Promise<void> => {
        while (!controller.signal.aborted && next < plans.length) {
          await this.waitUntilResumed();
          if (controller.signal.aborted || next >= plans.length) break;
          const plan = plans[next++];
          if (this.checkpoint)
            await writeCheckpoint(() => this.checkpoint!.setDurably(plan.file.id, 'active'));
          if (plan.preparationError) {
            summary.failed++;
            if (this.checkpoint)
              await writeCheckpoint(() =>
                this.checkpoint!.recordDurably(
                  plan.file.id,
                  {
                    name: plan.file.name,
                    status: 'error',
                    message: plan.preparationError
                  },
                  'failed'
                )
              );
            this.emit({
              type: 'file',
              fileId: plan.file.id,
              name: plan.file.name,
              status: 'error',
              message: plan.preparationError
            });
          } else if (plan.skip) {
            summary.skipped++;
            if (this.checkpoint)
              await writeCheckpoint(() =>
                this.checkpoint!.recordDurably(
                  plan.file.id,
                  { name: plan.file.name, status: 'skipped', message: 'Output already exists.' },
                  'skipped'
                )
              );
            this.emit({
              type: 'file',
              fileId: plan.file.id,
              name: plan.file.name,
              status: 'skipped',
              message: 'Output already exists.'
            });
          } else
            await this.convert(
              plan,
              effectiveFileSettings(plan.file, settings),
              threads,
              controller.signal,
              summary,
              resources,
              capabilities,
              sourceTimes.get(plan.file.id)
            );
          this.emit({ type: 'progress', completed: ++completed, total: files.length });
        }
      };
      // A failed checkpoint or worker must stop its peers and await their cleanup.
      // Otherwise a fail-fast rejection can advertise an idle batch while another
      // encoder or original-file action is still running.
      await Promise.allSettled(
        Array.from({ length: workers }, async () => {
          try {
            await worker();
          } catch (error) {
            workerFailure ??= { error };
            controller.abort();
            this.setPaused(false);
          }
        })
      );
      if (workerFailure) throw workerFailure.error;
    } catch (error) {
      if (!workerFailure && (controller.signal.aborted || error instanceof ConversionCancelled))
        return;
      this.diagnostic?.('Batch', error);
      // Preserve completed outcomes when bookkeeping fails after some workers
      // have already committed outputs.
      summary.failed = Math.max(
        summary.failed,
        files.length - summary.succeeded - summary.skipped - (summary.needsReview ?? 0)
      );
      this.emit({
        type: 'file',
        fileId: '',
        name: 'Batch',
        status: 'error',
        message: error instanceof Error ? error.message : 'Could not prepare output files.'
      });
    } finally {
      await directories
        .cleanup()
        .catch((error) => this.diagnostic?.('Empty folder cleanup', error));
      this.originals.setCreatedDirectories(undefined);
      this.directories = undefined;
      summary.cancelled = controller.signal.aborted;
      summary.elapsedMs = Date.now() - started;
      this.controller = undefined;
      this.paused = false;
      if (this.reviews.length) this.emit({ type: 'original-review', entries: this.reviews });
      this.emit({ type: 'finished', summary });
    }
  }
  private async convert(
    plan: OutputPlan,
    settings: Settings,
    threads: number,
    signal: AbortSignal,
    summary: BatchSummary,
    resources: ResourceBudget,
    capabilities?: EncoderCapabilities,
    initialTimes?: InputFile['sourceTimes']
  ): Promise<void> {
    const { file } = plan;
    let destination = plan.destination;
    let temporary = join(dirname(destination), `.jxl-${randomUUID()}.tmp.jxl`);
    let ownedTemporary: OwnedOutputTemporary | undefined;
    let avif: PreparedAvif | undefined;
    let raster: PreparedRaster | undefined;
    let jxr: Awaited<ReturnType<typeof prepareJxr>> | undefined;
    let exr: Awaited<ReturnType<typeof prepareExr>> | undefined;
    let iff: Awaited<ReturnType<typeof prepareIff>> | undefined;
    let repairedPng: Awaited<ReturnType<typeof prepareDuplicatePngEnd>>;
    let original: OriginalContext | undefined;
    let releaseResources: (() => void) | undefined;
    let committedSizes: { inputBytes: number; outputBytes: number } | undefined;
    let completedOriginalReview: OriginalReview | undefined;
    let assumedUntaggedSrgb = false;
    const report = async (
      status: 'running' | 'success' | 'error' | 'needs-review' | 'cancelled',
      message: string,
      sizes?: { inputBytes: number; outputBytes: number },
      originalReview?: OriginalReview,
      persistOutcome = true,
      reviewIssue?: import('../../shared/types').ColorReviewIssue
    ): Promise<void> => {
      if (this.checkpoint && persistOutcome && status !== 'running')
        await writeCheckpoint(() =>
          this.checkpoint!.recordDurably(
            file.id,
            {
              name: file.name,
              status,
              message,
              outputPath: destination,
              ...(reviewIssue ? { reviewIssue } : {}),
              ...(originalReview ? { original: originalReview } : {}),
              ...sizes
            },
            persistOutcome && status === 'success'
              ? 'succeeded'
              : persistOutcome && (status === 'error' || status === 'needs-review')
                ? 'failed'
                : undefined
          )
        );
      this.emit({
        type: 'file',
        fileId: file.id,
        name: file.name,
        status,
        message,
        outputPath: destination,
        ...(reviewIssue ? { reviewIssue } : {}),
        ...(originalReview ? { original: originalReview } : {}),
        ...sizes
      });
    };
    try {
      original = await this.originals.begin(
        file.sourceTimes ? file : { ...file, sourceTimes: initialTimes },
        destination,
        settings,
        signal
      );
      if (
        settings.assumeUntaggedSrgb &&
        original.source &&
        original.content &&
        !original.content.sourceSrgb &&
        (await isUntaggedSrgbCandidate(file.path))
      ) {
        assumedUntaggedSrgb = true;
        const jpegMove =
          /\.(?:jpe?g|jpe|jfif)$/i.test(file.path) && settings.originalAction === 'move';
        original.record.settings = {
          ...original.record.settings,
          originalAction: 'keep',
          protectOriginals: true,
          ...(jpegMove ? { protectedOriginalDestination: 'configured' as const } : {}),
          protectedOriginalAction: jpegMove
            ? 'move'
            : !/\.(?:jpe?g|jpe|jfif)$/i.test(file.path) &&
                settings.protectOriginals &&
                settings.protectedOriginalAction === 'archive'
              ? 'archive'
              : 'keep'
        };
        original.record.reasons.push(
          'The untagged source was interpreted as sRGB; the original must be preserved.'
        );
        await report('running', 'Untagged image: assuming sRGB; original preserved.');
      }
      if (
        hasFileOverrides(file) &&
        (!file.reviewedSourceIdentity ||
          !original.source ||
          !sameIdentity(file.reviewedSourceIdentity, original.source.identity))
      )
        throw new ColorInterpretationRequired(
          'source-changed',
          'Preview and review this source again before applying its per-file settings; the reviewed source is missing or has changed.'
        );
      if (/\.iff$/i.test(file.path)) {
        if (settings.iffColor === 'unknown')
          throw new ColorInterpretationRequired(
            'iff-unknown-color',
            'Choose the IFF source color space before conversion.'
          );
      }
      if (/\.iff$/i.test(file.path)) {
        // A user interpretation cannot establish that discarded source metadata
        // was redundant. Keep the source bytes unless verified archiving is chosen.
        original.record.settings = {
          ...original.record.settings,
          originalAction: 'keep',
          protectOriginals: true,
          protectedOriginalAction:
            settings.protectOriginals && settings.protectedOriginalAction === 'archive'
              ? 'archive'
              : 'keep'
        };
      }
      await report('running', 'Encoding…');
      if (settings.outputBitDepth !== 'auto' && !this.avifTools)
        throw new Error('Output bit-depth verification tools are missing. Run tools:install.');
      await retryLocked(() => this.directories!.prepare(destination), signal);
      if (this.temporaryStore) {
        ownedTemporary = await this.temporaryStore.create(dirname(destination));
        temporary = ownedTemporary.path;
      }
      releaseResources = await resources.reserve(
        destination,
        (await retryLocked(() => stat(file.path), signal)).size,
        settings,
        original.content,
        signal
      );
      if (/\.exr$/i.test(file.path)) {
        if (!this.imageDecoder || !this.avifTools)
          throw new Error('EXR conversion tools are missing.');
        if (settings.outputBitDepth !== 'auto')
          throw new ColorInterpretationRequired(
            'floating-point-bit-depth',
            'EXR requires Output bit depth Auto to preserve floating-point samples.'
          );
        exr = await prepareExr(
          file.path,
          this.imageDecoder,
          Math.max(1, threads),
          signal,
          effectiveExrColorAssumption(file, settings),
          file.exrSelection
        );
        if (exr.info.normalizedPixelAspect !== undefined) {
          original.record.settings = {
            ...original.record.settings,
            originalAction: 'keep',
            protectOriginals: true,
            protectedOriginalAction:
              settings.protectOriginals && settings.protectedOriginalAction === 'archive'
                ? 'archive'
                : 'keep'
          };
          original.record.reasons.push(
            `EXR pixel aspect ratio ${exr.info.normalizedPixelAspect} was treated as square; the original must be preserved.`
          );
          await report(
            'running',
            `EXR pixel aspect ratio ${exr.info.normalizedPixelAspect} treated as square; original preserved.`
          );
        }
        if (exr.info.singleChannel) {
          original.record.settings = {
            ...original.record.settings,
            originalAction: 'keep',
            protectOriginals: true,
            protectedOriginalAction:
              settings.protectOriginals && settings.protectedOriginalAction === 'archive'
                ? 'archive'
                : 'keep'
          };
          original.record.reasons.push(
            'Single-channel EXR samples are replicated into linear RGB; the original channel and metadata must be preserved.'
          );
          await report(
            'running',
            'Single-channel EXR: replicating the R channel into linear RGB; original preserved.'
          );
        }
        if (exr.alphaClamped) {
          original.record.settings = {
            ...original.record.settings,
            originalAction: 'keep',
            protectOriginals: true,
            protectedOriginalAction:
              settings.protectOriginals && settings.protectedOriginalAction === 'archive'
                ? 'archive'
                : 'keep'
          };
          original.record.reasons.push(
            'EXR alpha values slightly outside 0–1 were clamped; the original must be preserved.'
          );
          await report(
            'running',
            'EXR alpha had tiny out-of-range values and was clamped; the original will be preserved.'
          );
        }
        if (file.exrSelection) {
          original.record.settings = {
            ...original.record.settings,
            originalAction: 'keep',
            protectOriginals: true,
            protectedOriginalAction:
              settings.protectOriginals && settings.protectedOriginalAction === 'archive'
                ? 'archive'
                : 'keep'
          };
          original.record.reasons.push(
            'EXR channel selection and document metadata require preserving the source.'
          );
        }
        if (exr.info.assumedColor) {
          original.record.settings = {
            ...original.record.settings,
            originalAction: 'keep',
            protectOriginals: true,
            protectedOriginalAction:
              settings.protectOriginals && settings.protectedOriginalAction === 'archive'
                ? 'archive'
                : 'keep'
          };
          await report(
            'running',
            `EXR: ${exrLinearColors[exr.info.colorSpace].label} assumed; original retained because source color metadata is missing.`
          );
        }
      }
      if (/\.iff$/i.test(file.path)) {
        if (!this.imageDecoder || !this.avifTools)
          throw new Error('IFF conversion tools are missing.');
        iff = await prepareIff(
          file.path,
          iffTool(this.imageDecoder),
          threads,
          signal,
          settings.iffColor === 'unknown' ? 'srgb' : settings.iffColor
        );
        await report(
          'running',
          `IFF → ${iff.info.depth}-bit RGB${iff.info.channels === 4 ? 'A' : ''}; alpha is treated as unassociated. Original retained because source interpretation and metadata may be unverified.`
        );
      }
      if (/\.(jxr|wdp|hdp)$/i.test(file.path)) {
        if (!this.imageDecoder || !this.avifTools)
          throw new Error('JPEG XR tools are missing. Run tools:install.');
        jxr = await prepareJxr(file.path, jxrDecoder(this.imageDecoder), signal);
        if (jxr.info.linear && settings.outputBitDepth !== 'auto')
          throw new Error(
            'Floating-point JPEG XR requires Output bit depth Auto to preserve HDR and extended-range samples.'
          );
        await report(
          'running',
          jxr.info.linear
            ? 'JPEG XR → 32-bit floating point; retaining extended range and color encoding.'
            : 'JPEG XR → 16-bit RGBA; retaining color profile and alpha.'
        );
      }
      if (/\.avif$/i.test(file.path)) {
        if (!this.avifTools)
          throw new Error('AVIF tools are missing. Run the tools:install script.');
        avif = await prepareAvif(file.path, this.avifTools, Math.max(1, threads), signal);
        await report('running', avif.description);
      }
      if (rasterCoders[extname(file.path).slice(1).toLowerCase()]) {
        if (!this.imageDecoder)
          throw new Error('Image decoder is missing. Run the tools:install script.');
        raster = await prepareRaster(file.path, this.imageDecoder, Math.max(1, threads), signal);
        await report('running', raster.description);
      }
      if (/\.png$/i.test(file.path) && original.source) {
        repairedPng = await prepareDuplicatePngEnd(file.path, signal);
        if (repairedPng) {
          await original.source.assertUnchanged(signal);
          original.record.reasons.push(
            'The source PNG contained a redundant end marker; the original bytes need preservation.'
          );
          original.record.settings = {
            ...original.record.settings,
            protectOriginals: true,
            protectedOriginalAction: settings.protectOriginals
              ? settings.protectedOriginalAction
              : 'keep'
          };
          await report(
            'running',
            'Validated a temporary PNG copy with the redundant end marker removed.'
          );
        }
      }
      const args = [
        ...encoderArguments(
          exr?.path ??
            iff?.path ??
            jxr?.path ??
            avif?.path ??
            raster?.path ??
            repairedPng?.path ??
            file.path,
          temporary,
          iff ? { ...settings, keepInvisible: true, alphaDistance: 0 } : settings,
          threads
        ),
        ...(exr?.args ?? jxr?.args ?? [])
      ];
      await capabilities?.assertSupported(args, signal);
      // These expert flags are accepted by cjxl but omitted from its help output.
      // An incompatible custom encoder fails before any output is committed.
      if (exr) args.push(...exrFloatEncodingArguments(settings));
      await retryLocked(async () => {
        if (!ownedTemporary) await rm(temporary, { force: true });
        return withResourceMonitoring(destination, settings, signal, (activeSignal) =>
          this.encode(
            settings.cjxlPath,
            args,
            activeSignal,
            settings.encoderTimeoutMinutes * 60_000
          )
        );
      }, signal);
      const inputBytes = original.source?.identity.size ?? (await stat(file.path)).size;
      let outputBytes = (await stat(temporary)).size;
      let retried = false;
      if (
        settings.jpegFallback &&
        settings.outputBitDepth === 'auto' &&
        settings.forceVardct &&
        settings.distance > 0 &&
        /\.(?:jpe?g|jpe|jfif)$/i.test(file.path) &&
        outputBytes >= inputBytes
      ) {
        const previousBytes = outputBytes;
        await report(
          'running',
          `Output is not smaller than the original (${previousBytes} vs ${inputBytes} bytes); trying lossless JPEG transcoding.`
        );
        if (!ownedTemporary) await rm(temporary, { force: true });
        const fallbackArgs = encoderArguments(file.path, temporary, settings, threads, true);
        await capabilities?.assertSupported(fallbackArgs, signal);
        await retryLocked(async () => {
          if (!ownedTemporary) await rm(temporary, { force: true });
          return withResourceMonitoring(destination, settings, signal, (activeSignal) =>
            this.encode(
              settings.cjxlPath,
              fallbackArgs,
              activeSignal,
              settings.encoderTimeoutMinutes * 60_000
            )
          );
        }, signal);
        outputBytes = (await stat(temporary)).size;
        if (outputBytes >= inputBytes)
          throw new Error(
            `Warning: Neither JPEG conversion produced a smaller file (original ${inputBytes} bytes; re-encoded JXL ${previousBytes} bytes; lossless JXL ${outputBytes} bytes). Original JPEG kept; JXL discarded. Try a higher distance for stronger lossy compression, or keep the JPEG as-is: it may already be highly compressed.`
          );
        retried = true;
        if (plan.fallbackDestination) destination = plan.fallbackDestination;
        await report(
          'running',
          `Lossless JPEG fallback succeeded: ${previousBytes} → ${outputBytes} bytes.`
        );
      }
      if (signal.aborted) throw new ConversionCancelled();
      const verifiedOutputIdentity = await identifyFile(temporary, signal);
      if (assumedUntaggedSrgb) {
        if (!this.avifTools?.inspector)
          throw new Error('Cannot verify assumed sRGB output; original kept.');
        const result = await runTool(this.avifTools.inspector, ['-v', temporary], signal);
        const text = result.stdout + result.stderr;
        if (
          !/^Color space:\s*(?:RGB|Gray|Grayscale)\s*$/im.test(text) ||
          !/^White point:\s*D65\s*$/im.test(text) ||
          !/^Transfer function:\s*sRGB\s*$/im.test(text) ||
          (/^Color space:\s*RGB\s*$/im.test(text) && !/^Primaries:\s*sRGB\s*$/im.test(text))
        )
          throw new Error('Assumed sRGB output color could not be verified; original kept.');
      }
      if (jxr && this.avifTools) {
        if (settings.outputBitDepth === 'auto')
          await verifyJxrOutput(temporary, jxr.info, this.avifTools.inspector, signal);
        else await verifyOutputBitDepth(temporary, settings.outputBitDepth, this.avifTools, signal);
      }
      if (exr && this.avifTools)
        await verifyExrColorOutput(
          temporary,
          exr.info.colorSpace,
          this.avifTools.inspector,
          signal
        );
      if (exr?.info.alpha && this.imageDecoder)
        await verifyExrAlphaOutput(
          file.path,
          temporary,
          this.imageDecoder,
          signal,
          file.exrSelection,
          settings.distance === 0 && settings.keepInvisible,
          settings.alphaDistance === 0
        );
      if (avif && this.avifTools)
        await verifyHighDepthOutput(
          temporary,
          avif.metadata,
          this.avifTools,
          signal,
          settings.outputBitDepth === 'auto' ? 16 : settings.outputBitDepth
        );
      if (raster && this.avifTools)
        await verifyHighDepthOutput(
          temporary,
          raster.metadata,
          this.avifTools,
          signal,
          settings.outputBitDepth === 'auto' ? 16 : settings.outputBitDepth
        );
      if (iff && this.avifTools) {
        await verifyIffColor(
          temporary,
          this.avifTools.inspector,
          settings.iffColor === 'unknown' ? 'srgb' : settings.iffColor,
          signal
        );
        await verifyOutputBitDepth(
          temporary,
          settings.outputBitDepth === 'auto' ? iff.info.depth : settings.outputBitDepth,
          this.avifTools,
          signal
        );
        if (settings.distance === 0) {
          await verifyIffLossless(
            file.path,
            temporary,
            iff.directory,
            iffTool(this.imageDecoder!),
            join(dirname(this.avifTools.inspector), 'djxl.exe'),
            signal
          );
        }
      }
      if (!exr && !jxr && !avif && !raster && settings.outputBitDepth !== 'auto' && this.avifTools)
        await verifyOutputBitDepth(temporary, settings.outputBitDepth, this.avifTools, signal);
      await verifyDecodableOutput(
        temporary,
        {
          decoder: this.avifTools ? join(dirname(this.avifTools.inspector), 'djxl.exe') : undefined
        },
        signal
      );
      const jpegTranscode =
        /\.(?:jpe?g|jpe|jfif)$/i.test(file.path) &&
        settings.outputBitDepth === 'auto' &&
        (!settings.forceVardct || retried);
      if (jpegTranscode) {
        if (this.avifTools && original.source) {
          let verified = false;
          try {
            verified = await verifyJpegReconstruction(
              temporary,
              join(dirname(this.avifTools.inspector), 'djxl.exe'),
              original.source.identity.sha256,
              signal
            );
          } catch (error) {
            if (signal.aborted) throw error;
          }
          if (verified) await report('running', 'Exact original JPEG reconstruction verified.');
          else {
            original.record.reasons.push(
              'Exact original JPEG reconstruction could not be verified.'
            );
            original.record.settings = {
              ...original.record.settings,
              originalAction: 'keep',
              protectOriginals: true,
              protectedOriginalAction: 'keep'
            };
            await report(
              'running',
              'Original JPEG reconstruction could not be verified; original will be protected.'
            );
          }
        } else {
          original.record.reasons.push('Exact original JPEG reconstruction could not be verified.');
          original.record.settings = {
            ...original.record.settings,
            originalAction: 'keep',
            protectOriginals: true,
            protectedOriginalAction: 'keep'
          };
          await report('running', 'Original JPEG reconstruction could not be verified.');
        }
      }
      if (signal.aborted) throw new ConversionCancelled();
      // The source may be decoded by several processes at different times.
      // Do not publish a result if it changed while those reads were in flight.
      const sourceSnapshot = original.source;
      if (sourceSnapshot) await retryLocked(() => sourceSnapshot.assertUnchanged(signal), signal);
      if (!sameVerifiedOutput(verifiedOutputIdentity, await identifyFile(temporary, signal)))
        throw new Error('Encoded output changed during verification; original left untouched.');
      await checkResourceHeadroom(destination, settings);
      let retainedOutputBackup: string | undefined;
      if (destination !== plan.destination)
        await commitUniqueOutput(temporary, destination, signal);
      else
        retainedOutputBackup = await commitOutput(
          temporary,
          destination,
          settings,
          plan.backup,
          plan.existingIdentity
            ? {
                expected: plan.existingIdentity,
                verifiedOutput: verifiedOutputIdentity,
                helper: join(
                  this.imageDecoder
                    ? dirname(dirname(this.imageDecoder))
                    : dirname(settings.cjxlPath),
                  'remove-original.exe'
                ),
                signal
              }
            : undefined,
          signal
        );
      original.record.outputPath = destination;
      let committedIdentity = await identifyFile(destination, signal);
      // Publishing changes metadata time on some filesystems. All other identity
      // and content fields must still describe the independently decoded file.
      if (!sameVerifiedOutput(verifiedOutputIdentity, committedIdentity))
        throw new Error('Committed output changed; original left untouched.');
      if (settings.copyOutputCreationTime || settings.copyOutputModifiedTime) {
        try {
          if (!original.source) throw new Error('Source identity is unavailable.');
          committedIdentity = await copyOutputTimes(
            original.source,
            destination,
            committedIdentity,
            settings.cjxlPath,
            this.imageDecoder,
            settings.copyOutputCreationTime,
            settings.copyOutputModifiedTime,
            signal
          );
        } catch (error) {
          if (signal.aborted) throw error;
          const afterDates = await identifyFile(destination, signal);
          if (
            !(['device', 'inode', 'size', 'sha256'] as const).every(
              (key) => afterDates[key] === committedIdentity[key]
            )
          )
            throw new Error('Output changed while copying file dates; original retained.');
          committedIdentity = afterDates;
          original.record.settings = {
            ...original.record.settings,
            originalAction: 'keep',
            protectOriginals: true,
            protectedOriginalAction: 'keep'
          };
          original.record.reasons.push(
            'Output file dates could not be copied and verified; original retained.'
          );
          this.emit({
            type: 'warning',
            name: file.name,
            message: `Could not copy output file dates; original retained: ${error instanceof Error ? error.message : 'unknown error'}`
          });
        }
      }
      original.record.outputIdentity = committedIdentity;
      try {
        this.generatedOutputs?.record(destination, committedIdentity);
      } catch {
        await report(
          'running',
          'Output inventory could not be saved; this output may appear in future folder scans.'
        );
      }
      this.outputs.set(file.id, destination);
      summary.succeeded++;
      summary.inputBytes += inputBytes;
      summary.outputBytes += outputBytes;
      committedSizes = { inputBytes, outputBytes };
      const originalReview = await this.originals.finish(original, inputBytes, outputBytes, signal);
      completedOriginalReview = originalReview;
      if (originalReview.reasons.length || originalReview.status !== 'kept')
        this.reviews.push(originalReview);
      await report(
        'success',
        (retried ? 'Converted using lossless JPEG fallback.' : 'Converted.') +
          (retainedOutputBackup ? ` Previous output retained at ${retainedOutputBackup}.` : ''),
        {
          inputBytes,
          outputBytes
        },
        originalReview
      );
    } catch (error) {
      if (
        !signal.aborted &&
        !(error instanceof ConversionCancelled) &&
        !(error instanceof ColorInterpretationRequired)
      )
        this.diagnostic?.(`Conversion: ${file.path}`, error);
      if (committedSizes) {
        // A committed conversion and completed original action cannot be undone
        // by a later checkpoint/reporting failure. Keep their journal truthful
        // and stop the batch so uncertain bookkeeping remains reviewable.
        await report(
          'success',
          `Converted; batch bookkeeping failed: ${error instanceof Error ? error.message : 'unknown failure'}`,
          committedSizes,
          completedOriginalReview,
          false
        );
        throw error;
      }
      if (original)
        await this.originals.failed(
          original,
          signal.aborted || error instanceof ConversionCancelled
        );
      if (signal.aborted || error instanceof ConversionCancelled)
        await report('cancelled', 'Cancelled.');
      else {
        if (error instanceof ColorInterpretationRequired)
          summary.needsReview = (summary.needsReview ?? 0) + 1;
        else summary.failed++;
        const code = (error as NodeJS.ErrnoException)?.code;
        const message =
          code === 'ENOSPC'
            ? 'Conversion stopped because the output or temporary volume is full.'
            : code === 'ENAMETOOLONG'
              ? 'The file path is too long for Windows or an image tool. Choose a shorter output folder or file name.'
              : error instanceof Error
                ? error.message
                : 'Conversion failed.';
        await report(
          error instanceof ColorInterpretationRequired ? 'needs-review' : 'error',
          jxr?.info.linear &&
            (settings.distance === 0 || settings.mathMode === 'modular') &&
            /JxlEncoderProcessOutput failed/.test(message)
            ? 'The bundled encoder cannot encode this floating-point JPEG XR in Modular/Lossless mode. Choose a lossy VarDCT preset to retain HDR and 32-bit floating-point output.'
            : message,
          undefined,
          undefined,
          true,
          error instanceof ColorInterpretationRequired ? error.reviewIssue : undefined
        );
      }
    } finally {
      await original?.source?.close().catch(() => {});
      if (ownedTemporary) await ownedTemporary.dispose().catch(() => {});
      else await rm(temporary, { force: true }).catch(() => {});
      await repairedPng?.cleanup().catch(() => {});
      await avif?.cleanup().catch(() => {});
      await raster?.cleanup().catch(() => {});
      await iff?.cleanup().catch(() => {});
      await jxr?.cleanup().catch(() => {});
      await exr?.cleanup().catch(() => {});
      releaseResources?.();
    }
  }
}
