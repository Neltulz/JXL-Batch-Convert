import { statfs } from 'node:fs/promises';
import { dirname } from 'node:path';
import { freemem, tmpdir } from 'node:os';
import type { Settings } from '../../shared/types';
import { ConversionCancelled } from './encoder';

export interface ResourceDimensions {
  width: number;
  height: number;
  frames?: number;
}
export interface JobResources {
  memoryBytes: number;
  temporaryBytes: number;
  outputBytes: number;
}
const emptyResources = (): JobResources => ({ memoryBytes: 0, temporaryBytes: 0, outputBytes: 0 });

/** Include float RGBA working buffers even when the compressed source is tiny. */
export function estimateJobResources(
  inputBytes: number,
  settings: Settings,
  dimensions?: ResourceDimensions
): JobResources {
  if (
    dimensions &&
    ![dimensions.width, dimensions.height, dimensions.frames ?? 1].every(
      (value) => Number.isSafeInteger(value) && value > 0
    )
  )
    throw new Error('Image dimensions exceed the supported resource estimate.');
  const pixels = dimensions
    ? dimensions.width * dimensions.height * Math.max(1, dimensions.frames ?? 1)
    : 0;
  if (!Number.isSafeInteger(pixels) || pixels < 0 || !Number.isSafeInteger(pixels * 64))
    throw new Error('Image dimensions exceed the supported resource estimate.');
  return {
    memoryBytes: Math.max(settings.estimatedJobMemoryMiB * 1024 ** 2, inputBytes * 2, pixels * 64),
    temporaryBytes: Math.max(inputBytes * 2, pixels * 32),
    outputBytes: Math.max(inputBytes * 2, pixels * 16)
  };
}

/** Estimates are advisory; disk and memory availability can change during encoding. */
export async function checkResources(
  destination: string,
  inputBytes: number,
  settings: Settings,
  dimensions?: ResourceDimensions,
  active: JobResources = emptyResources()
): Promise<void> {
  const estimate = estimateJobResources(inputBytes, settings, dimensions);
  await verifyResources(destination, settings, estimate, active);
}

export function checkResourceHeadroom(destination: string, settings: Settings): Promise<void> {
  return verifyResources(destination, settings, emptyResources(), emptyResources());
}

async function verifyResources(
  destination: string,
  settings: Settings,
  estimate: JobResources,
  active: JobResources
): Promise<void> {
  // Charge both volumes for all pending intermediate/output allocations. This
  // remains conservative when those paths share a volume or jobs use many drives.
  const minimumDisk =
    settings.minFreeDiskMiB * 1024 ** 2 +
    estimate.temporaryBytes +
    estimate.outputBytes +
    active.temporaryBytes +
    active.outputBytes;
  for (const directory of new Set([tmpdir(), dirname(destination)])) {
    const volume = await statfs(directory);
    if (volume.bavail * volume.bsize < minimumDisk)
      throw new Error(`Insufficient free disk space at ${directory}.`);
  }
  if (freemem() < settings.minFreeMemoryMiB * 1024 ** 2 + estimate.memoryBytes + active.memoryBytes)
    throw new Error(
      'Insufficient available memory: the configured free-memory reserve would be exceeded.'
    );
}

/** Admit jobs together so individually affordable images cannot oversubscribe RAM/disk. */
export class ResourceBudget {
  private active = emptyResources();
  private count = 0;
  private admission: Promise<void> = Promise.resolve();
  private waiters = new Set<() => void>();

  async reserve(
    destination: string,
    inputBytes: number,
    settings: Settings,
    dimensions: ResourceDimensions | undefined,
    signal: AbortSignal
  ): Promise<() => void> {
    const estimate = estimateJobResources(inputBytes, settings, dimensions);
    while (true) {
      const previous = this.admission;
      let unlock!: () => void;
      this.admission = new Promise<void>((resolve) => {
        unlock = resolve;
      });
      await previous;
      let waiting: Promise<void> | undefined;
      try {
        if (signal.aborted) throw new ConversionCancelled();
        try {
          await checkResources(destination, inputBytes, settings, dimensions, this.active);
        } catch (error) {
          if (!this.count) throw error;
          waiting = new Promise<void>((resolve) => {
            const wake = (): void => {
              this.waiters.delete(wake);
              signal.removeEventListener('abort', wake);
              resolve();
            };
            this.waiters.add(wake);
            signal.addEventListener('abort', wake, { once: true });
            if (signal.aborted) wake();
          });
        }
        if (!waiting) {
          for (const key of Object.keys(estimate) as (keyof JobResources)[])
            this.active[key] += estimate[key];
          this.count++;
          let released = false;
          return () => {
            if (released) return;
            released = true;
            for (const key of Object.keys(estimate) as (keyof JobResources)[])
              this.active[key] -= estimate[key];
            this.count--;
            for (const wake of [...this.waiters]) wake();
          };
        }
      } finally {
        unlock();
      }
      await waiting;
    }
  }
}
