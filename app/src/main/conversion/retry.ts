import { setTimeout as delay } from 'node:timers/promises';
import { ConversionCancelled } from './encoder';

/** Retry only transient Windows sharing/access failures, with bounded backoff. */
export async function retryLocked<T>(operation: () => Promise<T>, signal: AbortSignal): Promise<T> {
  for (let attempt = 0; ; attempt++) {
    if (signal.aborted) throw new ConversionCancelled();
    try {
      return await operation();
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (!['EBUSY', 'EPERM', 'EACCES'].includes(code ?? '') || attempt >= 4) throw error;
      try {
        await delay(250 * 2 ** attempt, undefined, { signal });
      } catch {
        if (signal.aborted) throw new ConversionCancelled();
        throw error;
      }
    }
  }
}
