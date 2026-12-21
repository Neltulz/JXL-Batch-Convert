import type { LogEntry } from './controller.svelte';

type LogRow = { key: string; entry: LogEntry } | { key: string; entry?: never };
type Progress = { completed: number; total: number };

function sourceCheck(entry: LogEntry): Progress | null {
  if (entry.level !== 'info' || entry.fileResultId || entry.moveRetryId || entry.moveCandidate) return null;
  const start = /^Checking source files and planning output paths \((\d+) files\)\.$/.exec(entry.message);
  if (start) return { completed: 0, total: Number(start[1]) };
  const checked = /^Checked (\d+) of (\d+) source files\.$/.exec(entry.message);
  if (!checked) return null;
  const completed = Number(checked[1]);
  const total = Number(checked[2]);
  return completed <= total ? { completed, total } : null;
}

/** Collapse only adjacent updates from the same source-check run for display. */
export function compactLogProgress<T extends LogRow>(rows: T[]): T[] {
  const compacted: T[] = [];
  let previous: Progress | null = null;
  for (const row of rows) {
    const progress = row.entry ? sourceCheck(row.entry) : null;
    if (progress && previous && progress.total === previous.total && progress.completed >= previous.completed) {
      const key = compacted[compacted.length - 1].key;
      compacted[compacted.length - 1] = { ...row, key };
    } else compacted.push(row);
    previous = progress;
  }
  return compacted;
}
