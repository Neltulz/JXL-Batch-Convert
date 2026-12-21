<script lang="ts">
  import { onMount } from 'svelte';
  import type { AppController, LogEntry } from '../lib/controller.svelte';
  import type { ConversionResult } from '../../../shared/types';
  import { bytes } from '../lib/format';
  import { readLogView, saveLogView } from '../lib/preferences/log-view';
  import { toasts } from '../lib/toasts';
  import { compactLogProgress } from '../lib/compact-log-progress';
  import { groupLogActions, type ActionHeading, type ActionFile, type GroupedResult, type GroupedWarning } from '../lib/group-log-actions';
  import { noLagTooltip } from './ui/overlays/no-lag-tooltip';
  import Button from './ui/controls/Button.svelte';
  import IconButton from './ui/controls/IconButton.svelte';
  import BatchSummary from './BatchSummary.svelte';
  import ConversionLogRow from './ConversionLogRow.svelte';
  import VirtualConversionLog from './VirtualConversionLog.svelte';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';

  let { model, visibleCount = $bindable(0) }: { model: AppController; visibleCount?: number } = $props();
  const savedLogView = readLogView();
  let failedOnly = $state(savedLogView.failedOnly);
  let copyIssuesOnly = $state(savedLogView.copyIssuesOnly);
  let resetKey = $state(0);
  let liveResults = $state.raw<[string, ConversionResult][]>([]);
  let confirmClear = $state(false);
  let expandedActions = $state(new Set<string>());
  let groupLayoutVersion = $state(0);
  let lastToggledGroup = $state<string>();

  type BaseLogRow =
    | { key: string; entry: LogEntry; batchId?: number; batchTotal?: number }
    | { key: string; fileId: string; result: ConversionResult; event?: LogEntry; batchId?: number; batchTotal?: number };
  type LogRow = BaseLogRow | ActionHeading | ActionFile | GroupedResult | GroupedWarning;

  const filesById = $derived(new Map(model.files.map((file) => [file.id, file])));
  const uniqueFilesByName = $derived.by(() => {
    const files = new Map<string, (typeof model.files)[number] | null>();
    for (const file of model.files) files.set(file.name, files.has(file.name) ? null : file);
    return files;
  });
  const moveRetriesById = $derived(new Map(model.moveRetryReviews.map((review) => [review.id, review])));
  const moveRetryDisabled = $derived(model.running || model.originalReviewBusy || model.checkingOriginalRetries);
  const canRetryBatch = $derived(!model.running &&
    Object.values(model.statuses).some((status) => ['error', 'needs-review', 'reviewed'].includes(status)));
  const rowHeight = $derived(Math.ceil(30 * (model.settings.fontScalePercent / 100) + 8));
  const filteredLogs = $derived(failedOnly ? model.logs.filter(({ level }) => isIssue(level)) : model.logs);
  const latestFileEvents = $derived.by(() => {
    const events = new Map<string, LogEntry>();
    for (const entry of model.logs) {
      if (entry.fileResultId) events.set(entry.fileResultId, entry);
    }
    return events;
  });
  const currentBatchIds = $derived(new Set(model.sessionBatchIds));
  const currentBatchTotal = $derived(model.total > 0 && model.sessionBatchIds.length === model.total ? model.total : undefined);
  const logBatchContext = $derived.by(() => {
    const labels = new Map<string, string | null>();
    const add = (label: string | undefined, id: string) => {
      if (!label) return;
      const key = label.toLowerCase();
      if (!labels.has(key)) labels.set(key, id);
      else if (labels.get(key) !== id) labels.set(key, null);
    };
    for (const id of model.sessionBatchIds) {
      const result = model.results[id];
      add(result?.name, id);
      add(result?.original?.sourcePath, id);
    }
    for (const file of model.files) if (currentBatchIds.has(file.id)) { add(file.name, file.id); add(file.path, file.id); }
    let lastStart = -1;
    for (let index = model.logs.length - 1; index >= 0; index--) {
      if (/^Started batch: \d+ files\.$/.test(model.logs[index].message)) { lastStart = index; break; }
    }
    const context = new Map<number, { batchId?: number; batchTotal?: number }>();
    model.logs.forEach((entry, index) => {
      if (entry.batchId !== undefined || entry.batchTotal !== undefined) {
        context.set(entry.id, { batchId: entry.batchId, batchTotal: entry.batchTotal });
        return;
      }
      const separator = entry.message.indexOf(': ');
      const label = separator > 0 ? entry.message.slice(0, separator).toLowerCase() : '';
      const inCurrentBatch = !!entry.fileResultId && currentBatchIds.has(entry.fileResultId) || !!labels.get(label);
      if (currentBatchTotal !== undefined && lastStart >= 0 && index > lastStart && inCurrentBatch)
        context.set(entry.id, { batchId: model.sessionBatchId ?? undefined, batchTotal: currentBatchTotal });
    });
    return context;
  });
  const rows = $derived.by((): LogRow[] => {
    const earlierResults: BaseLogRow[] = [];
    const resultsByEvent = new Map<number, BaseLogRow>();
    for (const [fileId, result] of model.running ? liveResults : Object.entries(model.results)) {
      if (model.clearedLogResults[fileId] !== result &&
          (!failedOnly || isIssue(result.status) || originalNeedsAttention(result))) {
        const latest = latestFileEvents.get(fileId);
        const event = latest && matchesResult(latest, result) ? latest : undefined;
        const context = event ? logBatchContext.get(event.id) : currentBatchIds.has(fileId) && currentBatchTotal !== undefined
          ? { batchId: model.sessionBatchId ?? undefined, batchTotal: currentBatchTotal } : undefined;
        const row: BaseLogRow = { key: 'result-' + fileId, fileId, result, event, ...context };
        if (event) resultsByEvent.set(event.id, row);
        else earlierResults.push(row);
      }
    }
    return groupLogActions(compactLogProgress([
      ...earlierResults,
      ...model.logs
        .filter((entry) => !failedOnly || isIssue(entry.level) || resultsByEvent.has(entry.id))
        .map((entry): BaseLogRow => {
          const existing = resultsByEvent.get(entry.id);
          if (existing) return existing;
          const fileId = entry.fileResultId;
          const result = fileId && model.running && entry.level === 'success' ? model.results[fileId] : undefined;
          if (fileId && result && result.status === 'success' && model.clearedLogResults[fileId] !== result &&
              latestFileEvents.get(fileId)?.id === entry.id && matchesResult(entry, result))
            return { key: 'result-' + fileId, fileId, result, event: entry, ...logBatchContext.get(entry.id) };
          return { key: 'log-' + entry.id, entry, ...logBatchContext.get(entry.id) };
        })
    ]), expandedActions);
  });
  $effect(() => { visibleCount = rows.length; });
  const hasRowActions = $derived(rows.some((row) => {
    if ('actionHeading' in row) return false;
    if ('entry' in row) return !!row.entry.moveRetryId && moveRetriesById.has(row.entry.moveRetryId);
    const extension = filesById.get(row.fileId)?.extension.toLowerCase() ?? '';
    return row.result.status === 'success' ||
      (isIssue(row.result.status) && ['.exr', '.iff'].includes(extension));
  }));
  const hasWideRowActions = $derived(rows.some((row) => {
    if ('actionHeading' in row) return false;
    if ('entry' in row) return !!row.entry.moveRetryId && moveRetriesById.has(row.entry.moveRetryId);
    const extension = filesById.get(row.fileId)?.extension.toLowerCase() ?? '';
    return isIssue(row.result.status) && ['.exr', '.iff'].includes(extension);
  }));

  onMount(() => {
    const timer = setInterval(() => {
      if (model.running) liveResults = Object.entries(model.results);
    }, 500);
    return () => clearInterval(timer);
  });

  function isIssue(level: string): boolean {
    return ['error', 'warning', 'warn', 'needs-review'].includes(level);
  }
  function heightForRow(row: LogRow): number {
    return 'actionHeading' in row || 'actionFile' in row
      ? Math.ceil(20 * (model.settings.fontScalePercent / 100) + 4)
      : rowHeight;
  }
  function stickyGroupKey(row: LogRow): string | undefined {
    if ('actionHeading' in row) return expandedActions.has(row.key) ? row.key : undefined;
    return 'groupKey' in row ? row.groupKey : undefined;
  }

  function originalNeedsAttention(result: ConversionResult): boolean {
    return ['blocked', 'failed', 'uncertain'].includes(result.original?.status ?? '');
  }

  function matchesResult(entry: LogEntry, result: ConversionResult): boolean {
    if (entry.level !== result.status || entry.moveRetryId || entry.moveCandidate) return false;
    const message = result.name + ': ' + (result.message ?? '');
    const remainder = entry.message.slice(message.length);
    return entry.message.startsWith(message) &&
      (!remainder || remainder.startsWith('\nSource: ') || remainder.startsWith('\nOutput: '));
  }

  function logPaths(message: string) {
    return {
      input: /^Source: (.+)$/m.exec(message)?.[1],
      output: /^Output: (.+)$/m.exec(message)?.[1]
    };
  }

  function logText(entry: LogEntry) {
    const [firstLine, ...lines] = entry.message.split(/\r?\n/);
    const separator = firstLine.indexOf(': ');
    const heading = separator === -1 ? firstLine : firstLine.slice(0, separator);
    const detail = separator === -1 ? lines[0] : firstLine.slice(separator + 2);
    const { input, output } = logPaths(entry.message);
    const file = uniqueFilesByName.get(heading);
    const message = [firstLine, ...lines.filter((line) => !/^(Source|Output): /.test(line))].join('\n');
    return {
      heading,
      detail,
      description: fileDetails(message, input ?? entry.moveCandidate?.sourcePath ?? file?.path,
        output ?? entry.moveCandidate?.outputPath ?? (file ? model.results[file.id]?.outputPath : undefined))
    };
  }

  function fileDetails(message: string, input?: string, output?: string) {
    const rows = [];
    if (input) rows.push({ label: 'Input', value: input });
    if (output) rows.push({ label: 'Output', value: output });
    return { text: message, rows };
  }

  function outputSize(result: ConversionResult): string {
    const { inputBytes, outputBytes } = result;
    if (inputBytes === undefined || outputBytes === undefined) return 'Converted';
    const sizes = bytes(inputBytes) + ' → ' + bytes(outputBytes);
    if (inputBytes <= 0 || outputBytes === inputBytes) return sizes;
    const change = Math.abs(inputBytes - outputBytes);
    const amount = 100 * change / inputBytes;
    const percent = amount < 0.1 ? '<0.1' : amount.toLocaleString(undefined, { maximumFractionDigits: 1 });
    return (inputBytes > outputBytes ? 'Saved ' : 'Larger by ') + bytes(change) + ' (' +
      percent + '%) · ' + sizes;
  }

  function clear(): void {
    model.logs = [];
    model.summary = null;
    model.clearedLogResults = { ...model.results };
    expandedActions = new Set();
    resetKey++;
  }
  function toggleActionGroup(key: string): void {
    const next = new Set(expandedActions);
    if (next.has(key)) next.delete(key); else next.add(key);
    expandedActions = next;
    lastToggledGroup = key;
    groupLayoutVersion++;
  }

  function saveFilters(): void {
    saveLogView({ failedOnly, copyIssuesOnly });
  }

  function toggleFailures(): void {
    failedOnly = !failedOnly;
    saveFilters();
    resetKey++;
  }

  async function copy(kind: 'short' | 'verbose'): Promise<void> {
    try {
      const limit = kind === 'short' ? 20 : 200;
      const maxLength = kind === 'short' ? 500 : 4000;
      await window.desktop.copyDiagnostics({
        kind,
        issuesOnly: copyIssuesOnly,
        entries: model.logs
          .filter(({ level }) => !copyIssuesOnly || isIssue(level))
          .slice(-limit)
          .map(({ level, message }) => ({ level, message: message.slice(0, maxLength) })),
        ...(model.error ? { error: model.error.slice(0, 4000) } : {})
      });
      toasts.show({ message: kind === 'short' ? 'Short log copied.' : 'Verbose diagnostics copied.', tone: 'success', key: 'copy-diagnostics' });
    } catch (error) {
      toasts.show({ message: 'Could not copy: ' + (error instanceof Error ? error.message : 'unknown error'), tone: 'error', key: 'copy-diagnostics' });
    }
  }
</script>

<section class="panel log-panel">
  <header class="log-toolbar">
    <div class="toolbar-group" role="group" aria-label="Conversion log controls">
      <Button size="sm" variant="danger" onclick={() => (confirmClear = true)}>Clear log</Button>
      <Button
        size="sm"
        class="log-filter"
        role="switch"
        aria-checked={failedOnly}
        tooltip="Show warnings, errors, and items needing review"
        onclick={toggleFailures}
      >
        <span class="switch-track" aria-hidden="true"></span>
        Show failures
      </Button>
      {#if Object.keys(model.results).length}
        <Button size="sm" onclick={() => model.exportResults()}>Export results…</Button>
      {/if}
    </div>
    <div class="toolbar-group" role="group" aria-label="Copy log">
      <Button size="sm" onclick={() => copy('short')}>Copy short log</Button>
      <Button size="sm" onclick={() => copy('verbose')} tooltip="Includes settings and local paths">
        Copy diagnostics
      </Button>
      <label class="copy-filter">
        <input type="checkbox" aria-label="Copy issues only" bind:checked={copyIssuesOnly} onchange={saveFilters} />
        Issues only
      </label>
    </div>
    {#if moveRetriesById.size || canRetryBatch}
      <div class="toolbar-group" role="group" aria-label="Retry actions">
        {#if moveRetriesById.size}
          <Button
            size="sm"
            disabled={moveRetryDisabled}
            tooltip="Retry saved original moves without converting again. Each original and JXL will be checked."
            onclick={() => model.retryAllOriginalMoves()}
          >
            Retry move all ({moveRetriesById.size})
          </Button>
        {/if}
        {#if canRetryBatch}
          <Button size="sm" onclick={() => model.start(true)}>Retry failed / reviewed</Button>
        {/if}
      </div>
    {/if}
  </header>

  <VirtualConversionLog
    {rows}
    {rowHeight}
    {heightForRow}
    layoutVersion={groupLayoutVersion}
    layoutAnchorKey={lastToggledGroup}
    {stickyGroupKey}
    {resetKey}
    announcement={filteredLogs.at(-1)?.message}
    emptyMessage={failedOnly ? 'No warnings, errors, or items needing review.' : undefined}
  >
    {#snippet children(row)}
      {#if 'actionHeading' in row}
        <div class="action-heading" data-tone={row.tone}><span aria-hidden="true">{row.tone === 'success' ? '✓' : row.tone === 'warning' ? '!' : '●'}</span><strong use:noLagTooltip={row.actionHeading}>{row.actionHeading}</strong><span class="action-count" use:noLagTooltip={row.total === undefined ? 'Batch total unavailable for these entries' : 'Entries in this group / files queued in its batch'}>{row.count.toLocaleString()}/{row.total?.toLocaleString() ?? '?'}</span><IconButton size="sm" class="toggle-action-group" label={`${expandedActions.has(row.key) ? 'Collapse' : 'Expand'} ${row.actionHeading}`} aria-expanded={expandedActions.has(row.key)} onclick={() => toggleActionGroup(row.key)}><svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={expandedActions.has(row.key) ? 'm3 6 5 5 5-5' : 'm6 3 5 5-5 5'} /></svg></IconButton></div>
      {:else if 'actionFile' in row}
        <!-- The focusable filename exposes its full text through the shared tooltip. -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div class="action-file" tabindex="0" use:noLagTooltip={row.actionFile}><span class="group-position">{row.position.toLocaleString()}/{row.total?.toLocaleString() ?? '?'}</span><span class="action-filename">{row.actionFile}</span></div>
      {:else if 'entry' in row}
        {@const { entry } = row}
        {@const retry = entry.moveRetryId ? moveRetriesById.get(entry.moveRetryId) : undefined}
        {@const content = logText(entry)}
        <ConversionLogRow level={entry.level} log {hasRowActions} compactActions={!hasWideRowActions} {...content}
          groupPosition={'groupPosition' in row ? `${row.groupPosition.toLocaleString()}/${row.groupTotal?.toLocaleString() ?? '?'}` : undefined}
        >
          {#snippet action()}
            {#if retry}
              <Button
                size="sm"
                disabled={moveRetryDisabled}
                aria-label={'Retry moving ' + retry.sourcePath}
                tooltip="Retry this original move without converting again."
                onclick={() => model.retryOriginal(retry.id)}
              >Retry move…</Button>
            {/if}
          {/snippet}
        </ConversionLogRow>
      {:else}
        {@const { fileId, result, event } = row}
        {@const file = filesById.get(fileId)}
        {@const needsReview = isIssue(result.status)}
        {@const reviewed = needsReview && model.statuses[fileId] === 'reviewed'}
        {@const originalIssue = originalNeedsAttention(result)}
        {@const success = result.status === 'success'}
        {@const originalMessage = result.original?.message}
        {@const paths = event ? logPaths(event.message) : undefined}
        {@const detail = success
          ? [originalIssue ? originalMessage : outputSize(result), originalIssue ? outputSize(result) : originalMessage].filter(Boolean).join(' · ')
          : reviewed ? 'Ready to retry' : result.message || (result.status === 'needs-review' ? 'Needs review' : result.status)}
        {@const description = fileDetails(
          [result.name, result.message, detail].filter((text, index, parts) => text && parts.indexOf(text) === index).join(' — '),
          paths?.input ?? result.original?.sourcePath ?? file?.path,
          result.outputPath ?? paths?.output ?? result.original?.outputPath
        )}
        <ConversionLogRow
          level={originalIssue ? 'warning' : result.status}
          heading={result.name}
          {detail}
          {description}
          {hasRowActions}
          compactActions={!hasWideRowActions}
          groupPosition={'groupPosition' in row ? `${row.groupPosition.toLocaleString()}/${row.groupTotal?.toLocaleString() ?? '?'}` : undefined}
        >
          {#snippet action()}
            {#if success}
              <IconButton
                size="sm"
                class="reveal-output"
                label={'Show output for ' + result.name}
                onclick={() => model.perform(() => window.desktop.revealOutput(fileId))}
              ><svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" /><path d="m3 17 2-6h16l-2 6" /></svg></IconButton>
            {:else if needsReview && ['.exr', '.iff'].includes(file?.extension.toLowerCase() ?? '')}
              <Button
                size="sm"
                aria-label={'Review source for ' + result.name}
                tooltip="Review source"
                disabled={model.statuses[fileId] === 'running'}
                onclick={() => model.openSourceReview(fileId)}
              >Review source…</Button>
            {/if}
          {/snippet}
        </ConversionLogRow>
      {/if}
    {/snippet}
  </VirtualConversionLog>
  {#if model.summary}<BatchSummary summary={model.summary} />{/if}
</section>

{#if confirmClear}
  <ConfirmDialog open destructive title="Clear conversion log?"
    message="Clear the displayed conversion log and summary? Conversion results and files are not deleted. New log entries will still appear."
    confirmLabel="Clear log" oncancel={() => (confirmClear = false)}
    onconfirm={() => { confirmClear = false; clear(); }} />
{/if}

<style>
  .log-panel {
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    height: 100%;
    border: 0;
    border-radius: 0;
    font-size: calc(11px * var(--text-scale, 1));
  }
  .log-toolbar {
    display: grid;
    gap: 4px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--border);
  }
  .action-heading { display: flex; align-items: center; gap: 6px; height: 100%; min-width: 0; padding: 1px 6px; color: var(--accent-secondary); border-bottom: 1px solid var(--border); }
  .action-heading > span:first-child { font-size: .65em; }
  .action-heading[data-tone='success'] { color: var(--success); }
  .action-heading[data-tone='warning'] { color: var(--warning); }
  .action-heading strong { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .action-count { flex: none; color: var(--muted); font-weight: 400; }
  .action-heading :global(.toggle-action-group) { flex: none; margin-left: auto; width: 22px; min-height: 22px; height: 22px; padding: 2px; }
  .action-file { display: flex; align-items: center; gap: 6px; height: 100%; min-width: 0; padding: 1px 6px 1px 25px; color: var(--text); }
  .action-filename { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .group-position { flex: none; color: var(--muted); font-variant-numeric: tabular-nums; }
  .action-file:focus-visible { outline: 1px solid var(--accent); outline-offset: -1px; }
  .toolbar-group {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .toolbar-group { flex-wrap: wrap; }
  @container log-sidebar (max-width: 240px) {
    .log-toolbar { padding: 4px; }
    .toolbar-group { min-width: 0; }
    .log-toolbar :global(.ui-button) { min-width: 0; max-width: 100%; white-space: normal; overflow-wrap: anywhere; }
    .action-heading { gap: 3px; padding-inline: 3px; }
    .action-file { padding-inline: 12px 3px; }
  }
  .log-toolbar :global(.ui-button) {
    min-height: 24px;
    padding: 2px 6px;
    gap: 4px;
    font-size: inherit;
  }
  .copy-filter {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding-inline-start: 2px;
    white-space: nowrap;
    color: var(--muted);
    font-size: inherit;
  }
  .copy-filter input { margin: 0; }
  .switch-track {
    display: inline-flex;
    align-items: center;
    width: 21px;
    height: 12px;
    padding: 2px;
    border: 1px solid var(--muted);
    border-radius: 8px;
    color: var(--muted);
  }
  .switch-track::before {
    content: '';
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: currentColor;
  }
  :global(.log-filter[aria-checked='true']) .switch-track {
    justify-content: flex-end;
    color: var(--accent);
    border-color: currentColor;
  }
</style>
