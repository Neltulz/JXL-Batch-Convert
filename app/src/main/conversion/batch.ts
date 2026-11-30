import { verifyHighDepthOutput, verifyOutputBitDepth } from './verification';
import { availableParallelism } from 'node:os';
import { randomUUID } from 'node:crypto';
import { rm, stat } from 'node:fs/promises';
import type { BatchSummary, ConversionEvent, InputFile, Settings } from '../../shared/types';
import { encoderArguments } from './arguments';
import { ConversionCancelled, runEncoder } from './encoder';
import { commitOutput, planOutputs, prepareDirectory, type OutputPlan } from './output';
import { prepareAvif, type AvifTools, type PreparedAvif } from './avif';
import { prepareRaster, type PreparedRaster } from './raster';
import { rasterCoders } from '../../shared/formats';
import { extname } from 'node:path';
import { inspectImageProperties, type ImageProperties } from './image-properties';

type Encoder = typeof runEncoder;
export class BatchService {
  private controller?: AbortController;
  get running(): boolean {
    return !!this.controller;
  }
  constructor(
    private readonly emit: (event: ConversionEvent) => void,
    private readonly encode: Encoder = runEncoder,
    private readonly avifTools?: AvifTools,
    private readonly imageDecoder?: string
  ) {}
  cancel(): void {
    this.controller?.abort();
  }
  async run(files: InputFile[], settings: Settings): Promise<void> {
    if (this.running) throw new Error('A conversion batch is already running.');
    if (!files.length) throw new Error('Add at least one image.');
    const controller = new AbortController();
    this.controller = controller;
    const started = Date.now();
    const summary: BatchSummary = {
      succeeded: 0,
      failed: 0,
      skipped: 0,
      cancelled: false,
      inputBytes: 0,
      outputBytes: 0,
      elapsedMs: 0
    };
    try {
      this.emit({ type: 'started', total: files.length });
      const properties = new Map<string, ImageProperties>();
      for (const file of files) {
        if (controller.signal.aborted) throw new ConversionCancelled();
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
      const plans = await planOutputs(files, settings, properties);
      const workers = Math.min(settings.maxJobs, plans.length);
      const threads = Math.max(1, Math.floor(availableParallelism() / workers));
      let next = 0;
      let completed = 0;
      const worker = async (): Promise<void> => {
        while (!controller.signal.aborted && next < plans.length) {
          const plan = plans[next++];
          if (plan.skip) {
            summary.skipped++;
            this.emit({
              type: 'file',
              fileId: plan.file.id,
              name: plan.file.name,
              status: 'skipped',
              message: 'Output already exists.'
            });
          } else await this.convert(plan, settings, threads, controller.signal, summary);
          this.emit({ type: 'progress', completed: ++completed, total: files.length });
        }
      };
      await Promise.all(Array.from({ length: workers }, worker));
    } catch (error) {
      if (controller.signal.aborted || error instanceof ConversionCancelled) return;
      summary.failed = files.length;
      this.emit({
        type: 'file',
        fileId: '',
        name: 'Batch',
        status: 'error',
        message: error instanceof Error ? error.message : 'Could not prepare output files.'
      });
    } finally {
      summary.cancelled = controller.signal.aborted;
      summary.elapsedMs = Date.now() - started;
      this.controller = undefined;
      this.emit({ type: 'finished', summary });
    }
  }
  private async convert(
    plan: OutputPlan,
    settings: Settings,
    threads: number,
    signal: AbortSignal,
    summary: BatchSummary
  ): Promise<void> {
    const { file, destination } = plan;
    const temporary = `${destination}.${randomUUID()}.tmp.jxl`;
    let avif: PreparedAvif | undefined;
    let raster: PreparedRaster | undefined;
    const report = (
      status: 'running' | 'success' | 'error' | 'cancelled',
      message: string,
      sizes?: { inputBytes: number; outputBytes: number }
    ): void =>
      this.emit({
        type: 'file',
        fileId: file.id,
        name: file.name,
        status,
        message,
        outputPath: destination,
        ...sizes
      });
    try {
      report('running', 'Encoding…');
      if (settings.outputBitDepth !== 'auto' && !this.avifTools)
        throw new Error('Output bit-depth verification tools are missing. Run tools:install.');
      await prepareDirectory(destination);
      if (/\.avif$/i.test(file.path)) {
        if (!this.avifTools)
          throw new Error('AVIF tools are missing. Run the tools:install script.');
        avif = await prepareAvif(file.path, this.avifTools, threads, signal);
        report('running', avif.description);
      }
      if (rasterCoders[extname(file.path).slice(1).toLowerCase()]) {
        if (!this.imageDecoder)
          throw new Error('Image decoder is missing. Run the tools:install script.');
        raster = await prepareRaster(file.path, this.imageDecoder, threads, signal);
        report('running', raster.description);
      }
      await this.encode(
        settings.cjxlPath,
        encoderArguments(avif?.path ?? raster?.path ?? file.path, temporary, settings, threads),
        signal
      );
      const inputBytes = (await stat(file.path)).size;
      let outputBytes = (await stat(temporary)).size;
      let retried = false;
      if (
        settings.jpegFallback &&
        settings.outputBitDepth === 'auto' &&
        settings.forceVardct &&
        settings.distance > 0 &&
        /\.jpe?g$/i.test(file.path) &&
        outputBytes > inputBytes
      ) {
        await rm(temporary, { force: true });
        await this.encode(
          settings.cjxlPath,
          encoderArguments(file.path, temporary, settings, threads, true),
          signal
        );
        outputBytes = (await stat(temporary)).size;
        retried = true;
      }
      if (signal.aborted) throw new ConversionCancelled();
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
      if (!avif && !raster && settings.outputBitDepth !== 'auto' && this.avifTools)
        await verifyOutputBitDepth(temporary, settings.outputBitDepth, this.avifTools, signal);
      await commitOutput(temporary, destination, settings, plan.backup);
      summary.succeeded++;
      summary.inputBytes += inputBytes;
      summary.outputBytes += outputBytes;
      report('success', retried ? 'Converted using lossless JPEG fallback.' : 'Converted.', {
        inputBytes,
        outputBytes
      });
    } catch (error) {
      if (signal.aborted || error instanceof ConversionCancelled) report('cancelled', 'Cancelled.');
      else {
        summary.failed++;
        report('error', error instanceof Error ? error.message : 'Conversion failed.');
      }
    } finally {
      await rm(temporary, { force: true }).catch(() => {});
      await avif?.cleanup().catch(() => {});
      await raster?.cleanup().catch(() => {});
    }
  }
}
