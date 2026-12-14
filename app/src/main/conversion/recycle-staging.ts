import { spawn } from 'node:child_process';
import { basename, dirname, isAbsolute, join } from 'node:path';
import { lstat } from 'node:fs/promises';
import { randomUUID } from 'node:crypto';
import { longPathToolArgument, ConversionCancelled, runTool } from './encoder';
import type { FileIdentity } from './source-identity';

export function recycleStagingPath(source: string): string {
  return join(dirname(source), `.jxl-recycle-${randomUUID()}`, basename(source));
}

/** Restore only directory permissions, never move/recycle/delete a file. Native
 * checks bind an ownership marker to the actual directory file ID and user SID. */
export async function recoverRecycleStagingDirectory(
  helper: string,
  source: string,
  stagedPath: string
): Promise<void> {
  const directory = dirname(stagedPath);
  if (
    !isAbsolute(source) ||
    !isAbsolute(stagedPath) ||
    dirname(directory).toLowerCase() !== dirname(source).toLowerCase() ||
    basename(stagedPath) !== basename(source) ||
    !/^\.jxl-recycle-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(
      basename(directory)
    )
  )
    throw new Error('Recycle staging recovery path is invalid.');
  try {
    await lstat(directory);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return;
    throw error;
  }
  await runTool(helper, ['--recover-recycle-directory', directory], AbortSignal.timeout(30000));
}

/** The native child keeps the output and staged original locked, and seals the
 * private directory against replacement entries until the shell operation ends. */
export async function withRecycleStaging(
  helper: string,
  source: { path: string; identity: FileIdentity },
  output: { path: string; identity: FileIdentity },
  stagedPath: string,
  existing: boolean,
  signal: AbortSignal,
  action: (assertGuardAlive: () => void, recycleNative: () => Promise<void>) => Promise<void>
): Promise<void> {
  if (signal.aborted) throw new ConversionCancelled();
  const fields = (identity: FileIdentity) => [
    identity.device,
    identity.inode,
    String(identity.size),
    identity.sha256
  ];
  const args = [
    existing ? '--guard-stage' : '--stage-recycle',
    source.path,
    ...fields(source.identity),
    output.path,
    ...fields(output.identity),
    stagedPath
  ];
  const child = spawn(helper, args.map(longPathToolArgument), {
    windowsHide: true,
    shell: false,
    stdio: ['pipe', 'pipe', 'pipe']
  });
  child.stdin.on('error', () => {});
  let stderr = '';
  let stdout = '';
  let ready = false;
  let releaseRequested = false;
  let guardFailure: Error | undefined;
  let didRecycle = false;
  const failGuard = (error: Error) => {
    guardFailure ??= error;
  };
  const assertGuardAlive = () => {
    if (guardFailure) throw guardFailure;
    if (child.exitCode !== null || child.signalCode !== null || child.killed)
      throw new Error('Recycle staging guard exited; original retained for review.');
  };
  let resolveReady!: () => void;
  let rejectReady!: (error: Error) => void;
  const staged = new Promise<void>((resolve, reject) => {
    resolveReady = resolve;
    rejectReady = reject;
  });
  let resolveRecycled!: () => void;
  let rejectRecycled!: (error: Error) => void;
  const recycled = new Promise<void>((resolve, reject) => {
    resolveRecycled = resolve;
    rejectRecycled = reject;
  });
  void recycled.catch(() => {});
  const finished = new Promise<void>((resolve, reject) => {
    child.once('error', (error) => {
      failGuard(error);
      reject(error);
    });
    child.once('exit', () => {
      if (ready && !releaseRequested)
        failGuard(new Error('Recycle staging guard exited; original retained for review.'));
    });
    child.once('close', (code) => {
      if (!ready) rejectReady(new Error(stderr.trim() || 'Safe recycle staging failed.'));
      if (!didRecycle)
        rejectRecycled(new Error(stderr.trim() || 'Guarded Recycle Bin operation failed.'));
      if (guardFailure) reject(guardFailure);
      else if (code === 0) resolve();
      else reject(new Error(stderr.trim() || 'Safe recycle staging failed.'));
    });
  });
  // Attach immediately: a spawn error can happen before readiness is awaited.
  void finished.catch(() => {});
  child.once('error', rejectReady);
  child.stderr.on('data', (data: Buffer) => {
    stderr = (stderr + data.toString()).slice(-16000);
  });
  child.stdout.on('data', (data: Buffer) => {
    stdout += data.toString();
    if (!ready && /STAGED\r?\n/.test(stdout)) {
      ready = true;
      resolveReady();
    }
    if (!didRecycle && /RECYCLED\r?\n/.test(stdout)) {
      didRecycle = true;
      resolveRecycled();
    }
  });
  const cancelPreparation = () => {
    if (!ready) child.kill();
  };
  signal.addEventListener('abort', cancelPreparation, { once: true });
  const timeout = setTimeout(() => {
    if (!ready) child.kill();
  }, 120000);
  const recycleNative = async () => {
    assertGuardAlive();
    if (releaseRequested) throw new Error('Recycle staging command was already sent.');
    releaseRequested = true;
    child.stdin.end('R');
    // Report the actual operation before cleanup, so a subsequent permission
    // recovery failure cannot misreport a successful recycle as a retained file.
    await recycled;
  };
  try {
    await staged;
    assertGuardAlive();
    if (signal.aborted) throw new ConversionCancelled();
    await action(assertGuardAlive, recycleNative);
  } finally {
    clearTimeout(timeout);
    signal.removeEventListener('abort', cancelPreparation);
    // Do not kill the guard while shell work is outstanding, even on cancellation.
    if (!releaseRequested) {
      releaseRequested = true;
      child.stdin.end('P');
    }
    await finished;
  }
}
