import type { ConversionResult, InputFile } from '../../../shared/types';
import type { LogEntry } from './controller.svelte';

/** Include current queue reviews that were created without a conversion log event. */
export function diagnosticEntries(
  logs: readonly LogEntry[], files: readonly InputFile[], statuses: Record<string, string>,
  results: Record<string, ConversionResult>, issuesOnly: boolean, limit: number, maxLength: number
): { level: string; message: string }[] {
  const issue = (level: string) => ['error', 'warning', 'warn', 'needs-review'].includes(level);
  const logged = new Map<string, string[]>();
  for (const entry of logs) if (entry.fileResultId && issue(entry.level)) {
    const messages = logged.get(entry.fileResultId) ?? [];
    messages.push(entry.message);
    logged.set(entry.fileResultId, messages);
  }
  const filesById = new Map(files.map((file) => [file.id, file]));
  const reviews = Object.entries(results).flatMap(([id, result]) => {
    const status = statuses[id] ?? result.status;
    if (!['needs-review', 'error'].includes(status) || !result?.message) return [];
    const expected = `${result.name}: ${result.message}`;
    if (logged.get(id)?.some((message) => message === expected || message.startsWith(expected + '\n'))) return [];
    const source = filesById.get(id)?.path ?? result.original?.sourcePath;
    return [{ level: status, message: `${expected}${source ? `\nSource: ${source}` : ''}${result.outputPath ? `\nOutput: ${result.outputPath}` : ''}` }];
  });
  return [...logs.filter(({ level }) => !issuesOnly || issue(level)), ...reviews]
    .slice(-limit).map(({ level, message }) => ({ level, message: message.slice(0, maxLength) }));
}
