import type { LogEntry } from './controller.svelte';
import type { ConversionResult } from '../../../shared/types';

type Context = { batchId?: number; batchTotal?: number };
type EntryRow = { key: string; entry: LogEntry } & Context;
type ResultRow = { key: string; fileId: string; result: ConversionResult; event?: LogEntry } & Context;
export type ActionHeading = { key: string; actionHeading: string; count: number; total?: number; tone: 'info' | 'success' | 'warning' };
export type ActionFile = { key: string; groupKey: string; actionFile: string; entry: LogEntry; position: number; total?: number };
type GroupPosition = { groupKey: string; groupPosition: number; groupTotal?: number };
export type GroupedResult = ResultRow & GroupPosition;
export type GroupedWarning = EntryRow & GroupPosition;
const warningHeadings = [
  'Protected move requires review', 'Original action requires review',
  'Move may have completed', 'Automatic move retry stopped', 'Background move stopped',
  'Move retry failed', 'Move retry'
];

function moveWarning(entry: LogEntry): string | undefined {
  if (entry.fileResultId || !['warning', 'warn'].includes(entry.level)) return;
  const separator = entry.message.indexOf(': ');
  if (separator < 1) return;
  const detail = entry.message.slice(separator + 2);
  return warningHeadings.some((heading) => detail === heading ||
    detail.startsWith(heading + ':') || detail.startsWith(heading + '.') ||
    detail.startsWith(heading + ' because ')) ? detail : undefined;
}
const actions: Record<string, string> = {
  'Protected original moved.': 'Protected originals moved',
  'Original moved.': 'Originals moved',
  'Original moved after background verification.': 'Originals moved after verification',
  'Original retained by size policy.': 'Originals retained by size policy'
};

function action(entry: LogEntry): { heading: string; name: string } | null {
  if (entry.level !== 'info' || entry.fileResultId || entry.moveRetryId || entry.moveCandidate || /[\r\n]/.test(entry.message)) return null;
  const separator = entry.message.lastIndexOf(': ');
  if (separator < 1) return null;
  const heading = actions[entry.message.slice(separator + 2)];
  return heading ? { heading, name: entry.message.slice(0, separator) } : null;
}

function sameBatch(a: Context, b: Context): boolean {
  return a.batchId === b.batchId && a.batchTotal === b.batchTotal;
}
function knownTotal(rows: Context[], start: number, end: number): number | undefined {
  const total = rows[start].batchTotal;
  return total !== undefined && Number.isSafeInteger(total) && total >= end - start &&
    rows.slice(start, end).every((row) => row.batchTotal === total) ? total : undefined;
}

/** Group adjacent, explicitly recognized outcomes; only user-expanded groups show children. */
export function groupLogActions<T extends EntryRow | ResultRow>(rows: T[], expanded: ReadonlySet<string> = new Set()): (T | ActionHeading | ActionFile | GroupedResult | GroupedWarning)[] {
  const result: (T | ActionHeading | ActionFile | GroupedResult | GroupedWarning)[] = [];
  // Conversion and original-action events can arrive interleaved. Gather
  // results with a known batch identity without moving or hiding the other
  // events; the group appears at the first conversion's position.
  const conversions = new Map<number, (T & ResultRow)[]>();
  const warnings = new Map<string, EntryRow[]>();
  for (const row of rows) {
    if ('entry' in row && row.batchId !== undefined) {
      const heading = moveWarning(row.entry);
      if (heading) {
        const key = `${row.batchId}-${heading}`;
        const group = warnings.get(key) ?? [];
        group.push(row);
        warnings.set(key, group);
      }
    }
    if ('result' in row && row.result.status === 'success' && row.batchId !== undefined) {
      const group = conversions.get(row.batchId) ?? [];
      group.push(row as T & ResultRow);
      conversions.set(row.batchId, group);
    }
  }
  const emitted = new Set<number>();
  for (let i = 0; i < rows.length;) {
    const current = rows[i];
    const warning = 'entry' in current && moveWarning(current.entry);
    if (warning) {
      let end = i + 1;
      while (current.batchId === undefined && end < rows.length) {
        const next = rows[end];
        if (!('entry' in next) || !sameBatch(current, next) || moveWarning(next.entry) !== warning) break;
        end++;
      }
      const members = current.batchId === undefined ? rows.slice(i, end) as EntryRow[] : warnings.get(`${current.batchId}-${warning}`)!;
      i = end;
      if (members[0] !== current) continue;
      if (members.length === 1) { result.push(current); continue; }
      const groupKey = `warning-${current.key}`;
      const total = knownTotal(members, 0, members.length);
      result.push({ key: groupKey, actionHeading: warning, count: members.length, total, tone: 'warning' });
      if (expanded.has(groupKey)) members.forEach((row, index) =>
        result.push({ ...row, groupKey, groupPosition: index + 1, groupTotal: total }));
      continue;
    }
    if ('result' in current && current.result.status === 'success') {
      if (current.batchId !== undefined && emitted.has(current.batchId)) { i++; continue; }
      let end = i + 1;
      while (current.batchId === undefined && end < rows.length) {
        const next = rows[end];
        if (!('result' in next) || next.result.status !== 'success' || !sameBatch(current, next)) break;
        end++;
      }
      const members = current.batchId === undefined ? rows.slice(i, end) as (T & ResultRow)[] : conversions.get(current.batchId)!;
      if (current.batchId !== undefined) emitted.add(current.batchId);
      const groupKey = `converted-${current.key}`;
      const count = members.length;
      const total = knownTotal(members, 0, count);
      const needsReview = members.some((row) => ['blocked', 'failed', 'uncertain'].includes(row.result.original?.status ?? ''));
      result.push({ key: groupKey, actionHeading: needsReview ? 'Converted · originals need review' : 'Successfully converted', count, ...(total !== undefined ? { total } : {}), tone: needsReview ? 'warning' : 'success' });
      if (expanded.has(groupKey)) {
        for (let index = 0; index < members.length; index++)
          result.push({ ...members[index], groupKey, groupPosition: index + 1, ...(total !== undefined ? { groupTotal: total } : {}) });
      }
      i = end;
      continue;
    }
    const first = 'entry' in current && action(current.entry);
    if (!first) { result.push(rows[i++]); continue; }
    let end = i + 1;
    while (end < rows.length) {
      const candidate = rows[end];
      const next = 'entry' in candidate && action(candidate.entry);
      if (!next || next.heading !== first.heading || !sameBatch(current, candidate)) break;
      end++;
    }
    if (end - i < 2) { result.push(rows[i++]); continue; }
    const groupKey = `action-${rows[i].key}`;
    const count = end - i;
    const total = knownTotal(rows, i, end);
    result.push({ key: groupKey, actionHeading: first.heading, count, ...(total !== undefined ? { total } : {}), tone: 'info' });
    if (!expanded.has(groupKey)) { i = end; continue; }
    const start = i;
    for (; i < end; i++) {
      const row = rows[i] as T & EntryRow;
      result.push({ key: row.key, groupKey, actionFile: action(row.entry)!.name, entry: row.entry, position: i - start + 1, ...(total !== undefined ? { total } : {}) });
    }
  }
  return result;
}
