<script lang="ts">
  import type { LogHistoryEntry } from '../lib/log-history';
  import type { LogEntry } from '../lib/controller.svelte';
  import type { ConversionResult } from '../../../shared/types';
  import { groupLogActions, type ActionHeading, type ActionFile, type GroupedResult, type GroupedWarning } from '../lib/group-log-actions';
  import { conversionOutputSize } from '../lib/conversion-output-size';
  import { noLagTooltip } from './ui/overlays/no-lag-tooltip';
  import IconButton from './ui/controls/IconButton.svelte';
  import ConversionLogRow from './ConversionLogRow.svelte';
  import VirtualConversionLog from './VirtualConversionLog.svelte';
  import BatchSummary from './BatchSummary.svelte';

  let { history, fontScalePercent = 100 }: { history: LogHistoryEntry; fontScalePercent?: number } = $props();
  let expanded = $state(new Set<string>());
  let layoutVersion = $state(0);
  let anchorKey = $state<string>();
  type EntryRow = { key: string; entry: LogEntry; batchId?: number; batchTotal?: number };
  type ResultRow = { key: string; fileId: string; result: ConversionResult; event?: LogEntry; batchId?: number; batchTotal?: number };
  type Row = EntryRow | ResultRow | ActionHeading | ActionFile | GroupedResult | GroupedWarning;
  const rowHeight = $derived(Math.ceil(30 * fontScalePercent / 100 + 8));
  const rows = $derived.by((): Row[] => {
    const lastEvent = new Map<string, number>();
    for (const entry of history.logs) if (entry.fileResultId) lastEvent.set(entry.fileResultId, entry.id);
    const used = new Set<string>();
    const items: (EntryRow | ResultRow)[] = history.logs.map((entry) => {
      const context = { batchId: entry.batchId ?? history.sessionBatchId ?? undefined,
        batchTotal: entry.batchTotal ?? (history.total > 0 ? history.total : undefined) };
      const fileId = entry.fileResultId;
      const result = fileId ? history.results[fileId] : undefined;
      if (fileId && result && lastEvent.get(fileId) === entry.id && entry.level === result.status &&
          entry.message.startsWith(result.name + ': ' + (result.message ?? ''))) {
        used.add(fileId);
        return { key: 'result-' + fileId, fileId, result, event: entry, ...context };
      }
      return { key: 'log-' + entry.id, entry, ...context };
    });
    const extras = Object.entries(history.results).filter(([id]) => !used.has(id)).map(([fileId, result]): ResultRow => ({
      key: 'result-' + fileId, fileId, result, batchId: history.sessionBatchId ?? undefined,
      batchTotal: history.total > 0 ? history.total : undefined
    }));
    return groupLogActions([...extras, ...items], expanded);
  });
  function toggle(key: string) {
    const next = new Set(expanded);
    if (next.has(key)) next.delete(key); else next.add(key);
    expanded = next; anchorKey = key; layoutVersion++;
  }
  function heightForRow(row: Row): number {
    return 'actionHeading' in row || 'actionFile' in row ? Math.ceil(20 * fontScalePercent / 100 + 4) : rowHeight;
  }
  function stickyGroupKey(row: Row): string | undefined {
    if ('actionHeading' in row) return expanded.has(row.key) ? row.key : undefined;
    return 'groupKey' in row ? row.groupKey : undefined;
  }
  function split(entry: LogEntry) {
    const [first, ...rest] = entry.message.split(/\r?\n/);
    const separator = first.indexOf(': ');
    return { heading: separator < 0 ? first : first.slice(0, separator),
      detail: separator < 0 ? rest[0] : first.slice(separator + 2) };
  }
</script>

<section class="history-log" aria-label="Historical conversion log">
  <VirtualConversionLog {rows} {rowHeight} {heightForRow} {layoutVersion} layoutAnchorKey={anchorKey}
    {stickyGroupKey} resetKey={0} emptyMessage="This log has no recorded messages.">
    {#snippet children(row)}
      {#if 'actionHeading' in row}
        <div class="action-heading" data-tone={row.tone}>
          <span aria-hidden="true">{row.tone === 'success' ? '✓' : row.tone === 'warning' ? '!' : '●'}</span>
          <strong use:noLagTooltip={row.actionHeading}>{row.actionHeading}</strong>
          <span class="action-count">{row.count.toLocaleString()}/{row.total?.toLocaleString() ?? '?'}</span>
          <IconButton size="sm" class="toggle-group" label={`${expanded.has(row.key) ? 'Collapse' : 'Expand'} ${row.actionHeading}`}
            aria-expanded={expanded.has(row.key)} onclick={() => toggle(row.key)}>
            <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={expanded.has(row.key) ? 'm3 6 5 5 5-5' : 'm6 3 5 5-5 5'} /></svg>
          </IconButton>
        </div>
      {:else if 'actionFile' in row}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div class="action-file" tabindex="0" use:noLagTooltip={row.entry.message}>
          <span>{row.position.toLocaleString()}/{row.total?.toLocaleString() ?? '?'}</span><span class="truncate">{row.actionFile}</span>
        </div>
      {:else if 'entry' in row}
        {@const text = split(row.entry)}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div class="entry" tabindex="0" use:noLagTooltip={row.entry.message}>
          <ConversionLogRow level={row.entry.level} heading={text.heading} detail={text.detail}
            groupPosition={'groupPosition' in row ? `${row.groupPosition.toLocaleString()}/${row.groupTotal?.toLocaleString() ?? '?'}` : undefined} />
        </div>
      {:else}
        {@const result = row.result}
        {@const issue = ['blocked', 'failed', 'uncertain'].includes(result.original?.status ?? '')}
        {@const detail = result.status === 'success'
          ? [issue ? result.original?.message : conversionOutputSize(result), issue ? conversionOutputSize(result) : result.original?.message].filter(Boolean).join(' · ')
          : result.message || result.status}
        {@const fullText = [row.event?.message, detail, result.original?.sourcePath && `Input: ${result.original.sourcePath}`, result.outputPath && `Output: ${result.outputPath}`].filter(Boolean).join('\n')}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div class="entry" tabindex="0" use:noLagTooltip={fullText || result.name}>
          <ConversionLogRow level={issue ? 'warning' : result.status} heading={result.name} {detail}
            groupPosition={'groupPosition' in row ? `${row.groupPosition.toLocaleString()}/${row.groupTotal?.toLocaleString() ?? '?'}` : undefined} />
        </div>
      {/if}
    {/snippet}
  </VirtualConversionLog>
  {#if history.summary}<BatchSummary summary={history.summary} />{/if}
</section>

<style>
  .history-log { display: flex; flex-direction: column; height: 100%; min-height: 0; min-width: 0; }
  .entry { height: 100%; min-width: 0; }
  .action-heading, .action-file { display: flex; align-items: center; gap: 6px; height: 100%; min-width: 0; padding: 1px 6px; border-bottom: 1px solid var(--border); }
  .action-heading { color: var(--accent-secondary); }
  .action-heading[data-tone='success'] { color: var(--success); }
  .action-heading[data-tone='warning'] { color: var(--warning); }
  .action-heading strong, .truncate { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .action-count, .action-file > span:first-child { flex: none; color: var(--muted); font-variant-numeric: tabular-nums; }
  .action-heading :global(.toggle-group) { flex: none; margin-left: auto; width: 22px; min-height: 22px; height: 22px; padding: 2px; }
</style>
