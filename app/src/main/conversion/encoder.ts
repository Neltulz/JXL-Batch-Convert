import { spawn } from 'node:child_process';
import { isAbsolute, toNamespacedPath } from 'node:path';
import { rasterCoders } from '../../shared/formats';

const pathCoders = new Set([
  ...Object.values(rasterCoders),
  'EXR',
  'GRAY',
  'PFM',
  'PPM',
  'PNM',
  'PAM',
  'PGX',
  'PNG',
  'PNG24',
  'PNG64',
  'JPEG',
  'GIF',
  'JXL',
  'AVIF'
]);

export class ConversionCancelled extends Error {
  constructor() {
    super('Conversion cancelled');
  }
}
export interface ToolOutput {
  stdout: string;
  stderr: string;
}
/** Extend only known path-bearing tool arguments, retaining coder and frame syntax. */
export function longPathToolArgument(arg: string): string {
  const extend = (path: string): string =>
    path.length >= 248 && isAbsolute(path) ? toNamespacedPath(path) : path;
  if (isAbsolute(arg)) return extend(arg);
  const icc = 'icc_pathname=';
  if (arg.startsWith(icc)) return icc + extend(arg.slice(icc.length));
  const coder = /^([A-Za-z][A-Za-z0-9]*:)(.*)$/.exec(arg);
  if (!coder || !pathCoders.has(coder[1].slice(0, -1).toUpperCase())) return arg;
  const frame = /^(.*?)(\[\d+\])$/.exec(coder[2]);
  return coder[1] + extend(frame ? frame[1] : coder[2]) + (frame?.[2] ?? '');
}
export function runTool(
  executable: string,
  args: string[],
  signal: AbortSignal,
  timeoutMs = 5 * 60_000
): Promise<ToolOutput> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new ConversionCancelled());
      return;
    }
    // Bundled Windows codecs may use legacy MAX_PATH APIs. Extended paths allow
    // them to open long absolute paths without changing stored/displayed names.
    const toolArgs = process.platform === 'win32' ? args.map(longPathToolArgument) : args;
    const child = spawn(executable, toolArgs, {
      windowsHide: true,
      shell: false,
      stdio: ['ignore', 'pipe', 'pipe']
    });
    let stderr = '';
    let stdout = '';
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill();
    }, timeoutMs);
    child.stdout.on('data', (data: Buffer) => {
      stdout = (stdout + data.toString()).slice(-64000);
    });
    child.stderr.on('data', (data: Buffer) => {
      stderr = (stderr + data.toString()).slice(-16000);
    });
    const cancel = (): void => {
      child.kill();
    };
    signal.addEventListener('abort', cancel, { once: true });
    child.once('error', (error) => {
      clearTimeout(timer);
      signal.removeEventListener('abort', cancel);
      reject(signal.aborted ? new ConversionCancelled() : error);
    });
    child.once('close', (code) => {
      clearTimeout(timer);
      signal.removeEventListener('abort', cancel);
      if (signal.aborted) reject(new ConversionCancelled());
      else if (timedOut)
        reject(new Error(`Image tool timed out after ${Math.round(timeoutMs / 1000)} seconds.`));
      else if (code !== 0) {
        const error = new Error(
          stderr.trim() || `Encoder exited with code ${code}`
        ) as NodeJS.ErrnoException;
        if (/sharing violation|used by another process|being used by another process/i.test(stderr))
          error.code = 'EBUSY';
        else if (
          /no space left on device|not enough (?:space|disk space)|disk (?:is )?full/i.test(stderr)
        )
          error.code = 'ENOSPC';
        else if (/filename or extension is too long|file name too long|path too long/i.test(stderr))
          error.code = 'ENAMETOOLONG';
        reject(error);
      } else resolve({ stdout, stderr });
    });
    if (signal.aborted) cancel();
  });
}
export async function runEncoder(
  executable: string,
  args: string[],
  signal: AbortSignal,
  timeoutMs = 2 * 60 * 60_000
): Promise<void> {
  await runTool(executable, args, signal, timeoutMs);
}
