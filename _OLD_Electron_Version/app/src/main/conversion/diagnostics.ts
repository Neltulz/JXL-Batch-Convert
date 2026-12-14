import { platform, release, arch } from 'node:os';
import type { Settings } from '../../shared/types';
import { QueueCheckpoint } from '../conversion/queue-checkpoint';

export type DiagnosticEntry = { level: string; message: string };
export type DiagnosticRequest = {
  kind: 'short' | 'verbose';
  issuesOnly?: boolean;
  entries: DiagnosticEntry[];
  error?: string;
};

/** Bounded in-memory record of main-process failures; no log file or clipboard reads. */
export class DiagnosticLog {
  private entries: string[] = [];
  record(context: string, error: unknown): void {
    const detail = error instanceof Error ? (error.stack ?? error.message) : String(error);
    this.entries.push(`[${new Date().toISOString()}] ${context}: ${detail.slice(0, 8000)}`);
    this.entries = this.entries.slice(-30);
  }
  report(
    request: DiagnosticRequest,
    info: { version: string; checkpointPath: string; settings: Settings }
  ): string {
    const checkpoint = new QueueCheckpoint(info.checkpointPath).inspect(request.issuesOnly);
    const logs = request.entries
      .filter(
        (entry) =>
          !request.issuesOnly || ['error', 'warning', 'warn', 'needs-review'].includes(entry.level)
      )
      .slice(request.kind === 'short' ? -25 : -200);
    const lines = [
      `JXL Batch Convert ${info.version} — ${request.kind === 'short' ? 'short log' : 'verbose diagnostics'}`,
      `Checkpoint: ${checkpoint.status}${checkpoint.detail ? ` — ${checkpoint.detail}` : ''}`,
      ...(request.error ? [`Application error: ${request.error}`] : []),
      ...(checkpoint.recentResults?.length
        ? [
            '',
            'Saved batch results:',
            ...checkpoint.recentResults
              .slice(-10)
              .map((result) => `[${result.status}] ${result.name}: ${result.message ?? ''}`)
          ]
        : []),
      '',
      'Recent conversion log:',
      ...(logs.length
        ? logs.map((entry) => `[${entry.level}] ${entry.message}`)
        : [
            request.issuesOnly
              ? '(no warnings or errors in this session)'
              : '(no entries in this session)'
          ])
    ];
    if (request.kind === 'verbose')
      lines.push(
        '',
        `Generated: ${new Date().toISOString()}`,
        `System: ${platform()} ${release()} ${arch()}; Electron ${process.versions.electron ?? 'unknown'}; Node ${process.versions.node}`,
        `Checkpoint path: ${checkpoint.path}`,
        `Checkpoint bytes: ${checkpoint.sizeBytes ?? 'unknown'}`,
        `Checkpoint states: ${JSON.stringify(checkpoint.stateCounts ?? {})}`,
        `Settings: ${JSON.stringify(info.settings, null, 2)}`,
        '',
        'Main-process errors (this session):',
        ...(this.entries.length ? this.entries : ['(none recorded)'])
      );
    return lines.join('\n');
  }
}
