import { lstat } from 'node:fs/promises';
import { setTimeout as delay } from 'node:timers/promises';

/** Native helper errors for transient sharing, lock or access denial. */
export function markRetryableRemovalError(error: unknown): void {
  if (
    error instanceof Error &&
    /Cannot (?:exclusively open (?:source|verified output|preserved original)|remove original) \((?:5|32|33)\)/.test(
      error.message
    )
  )
    (error as NodeJS.ErrnoException).code = 'EBUSY';
}

/** Confirm the pathname is gone after the guarded deletion handle has closed.
 * Never retry deletion: a newly created file may occupy the same pathname. */
export async function confirmSourceRemoval(
  path: string,
  inspect: (path: string) => Promise<unknown> = lstat,
  wait: (ms: number) => Promise<unknown> = delay
): Promise<void> {
  let inspectionError: unknown;
  for (let attempt = 0; attempt < 5; attempt++) {
    try {
      await inspect(path);
      inspectionError = undefined;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return;
      if (!['EBUSY', 'EPERM', 'EACCES'].includes((error as NodeJS.ErrnoException).code ?? ''))
        throw new Error(
          `Could not confirm removal of the original at ${path}: ${error instanceof Error ? error.message : 'unknown error'}`
        );
      inspectionError = error;
    }
    if (attempt < 4) await wait(250 * (attempt + 1));
  }
  if (inspectionError)
    throw new Error(
      `Could not confirm removal of the original at ${path}: ${inspectionError instanceof Error ? inspectionError.message : 'unknown error'}`
    );
  throw new Error(
    `A file is still present at the original path ${path}; removal could not be confirmed. It may be the original or a replacement; it was not removed again.`
  );
}
