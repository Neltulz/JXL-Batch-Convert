import type { Settings } from '../../shared/types';
import { checkResourceHeadroom } from './resources';

/** Recheck actual free resources while a codec runs, and await its cancellation. */
export async function withResourceMonitoring<T>(
  destination: string,
  settings: Settings,
  signal: AbortSignal,
  operation: (signal: AbortSignal) => Promise<T>
): Promise<T> {
  await checkResourceHeadroom(destination, settings);
  const controller = new AbortController();
  const monitoredSignal = AbortSignal.any([signal, controller.signal]);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let checking: Promise<void> | undefined;
  let stopped = false;
  let resourceFailure: Error | undefined;
  const probe = async (): Promise<void> => {
    try {
      await checkResourceHeadroom(destination, settings);
    } catch (error) {
      resourceFailure = new Error(
        `Conversion stopped by resource monitoring: ${error instanceof Error ? error.message : 'resource check failed'}`,
        { cause: error }
      );
      controller.abort();
    }
    if (!stopped && !resourceFailure) schedule();
  };
  const schedule = (): void => {
    timer = setTimeout(() => {
      checking = probe();
    }, 1000);
  };
  schedule();
  let result: T | undefined;
  let operationFailure: { error: unknown } | undefined;
  try {
    result = await operation(monitoredSignal);
  } catch (error) {
    operationFailure = { error };
  } finally {
    stopped = true;
    clearTimeout(timer);
    await checking;
  }
  if (resourceFailure) throw resourceFailure;
  if (operationFailure) throw operationFailure.error;
  return result as T;
}
