import { spawn } from 'node:child_process';

export class ConversionCancelled extends Error {
  constructor() {
    super('Conversion cancelled');
  }
}
export interface ToolOutput {
  stdout: string;
  stderr: string;
}
export function runTool(
  executable: string,
  args: string[],
  signal: AbortSignal
): Promise<ToolOutput> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new ConversionCancelled());
      return;
    }
    const child = spawn(executable, args, {
      windowsHide: true,
      shell: false,
      stdio: ['ignore', 'pipe', 'pipe']
    });
    let stderr = '';
    let stdout = '';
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
      signal.removeEventListener('abort', cancel);
      reject(signal.aborted ? new ConversionCancelled() : error);
    });
    child.once('close', (code) => {
      signal.removeEventListener('abort', cancel);
      if (signal.aborted) reject(new ConversionCancelled());
      else if (code !== 0) reject(new Error(stderr.trim() || `Encoder exited with code ${code}`));
      else resolve({ stdout, stderr });
    });
    if (signal.aborted) cancel();
  });
}
export async function runEncoder(
  executable: string,
  args: string[],
  signal: AbortSignal
): Promise<void> {
  await runTool(executable, args, signal);
}
