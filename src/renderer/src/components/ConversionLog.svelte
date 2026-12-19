<script lang="ts">
  import { onMount } from 'svelte';
  import type { AppController } from '../lib/controller.svelte';
  import { bytes } from '../lib/format';
  import { pageFromEnd } from '../lib/log-pagination';
  import { readLogView, saveLogView } from '../lib/preferences/log-view';
  import Button from './ui/controls/Button.svelte';
  let { model }: { model: AppController } = $props();
  const savedLogView = readLogView();
  let failedOnly = $state(savedLogView.failedOnly);
  let copyIssuesOnly = $state(savedLogView.copyIssuesOnly);
  let copyStatus = $state('');
  let logPage = $state(0);
  let resultPage = $state(0);
  let liveResults = $state.raw<[string, (typeof model.results)[string]][]>([]);
  onMount(() => {
    const timer = setInterval(() => {
      if (model.running) liveResults = Object.entries(model.results);
    }, 500);
    return () => clearInterval(timer);
  });
  const fileFormats = $derived(
    new Map(model.files.map((file) => [file.id, file.extension.toLowerCase()]))
  );
  const visibleLogs = $derived(
    pageFromEnd(
      model.logs.filter(
        (entry) => !failedOnly || ['error', 'warning', 'needs-review'].includes(entry.level)
      ),
      logPage,
      100
    )
  );
  const moveRetriesById = $derived(new Map(model.moveRetryReviews.map((review) => [review.id, review])));
  const visibleResults = $derived.by(() => {
    const entries = (model.running ? liveResults : Object.entries(model.results)).filter(([id, result]) => {
      if (clearedResults[id] === result) return false;
      return (
        !failedOnly ||
        ['error', 'needs-review'].includes(result.status) ||
        ['blocked', 'failed'].includes(result.original?.status ?? '')
      );
    });
    return pageFromEnd(entries, resultPage, 50);
  });
  let clearedResults = $state.raw<Record<string, (typeof model.results)[string]>>({});
  async function copy(kind: 'short' | 'verbose'): Promise<void> {
    try {
      const limit = kind === 'short' ? 20 : 200;
      const maxLength = kind === 'short' ? 500 : 4000;
      await window.desktop.copyDiagnostics({
        kind,
        issuesOnly: copyIssuesOnly,
        entries: model.logs
          .filter(
            ({ level }) =>
              !copyIssuesOnly || ['error', 'warning', 'warn', 'needs-review'].includes(level)
          )
          .slice(-limit)
          .map(({ level, message }) => ({ level, message: message.slice(0, maxLength) })),
        ...(model.error ? { error: model.error.slice(0, 4000) } : {})
      });
      copyStatus = kind === 'short' ? 'Short log copied.' : 'Verbose diagnostics copied.';
    } catch (error) {
      copyStatus = `Could not copy: ${error instanceof Error ? error.message : 'unknown error'}`;
    }
  }
</script>

<section class="panel log-panel">
  <div class="panel-heading">
    <h2>Conversion log</h2>
    <Button
      onclick={() => {
        model.logs = [];
        model.summary = null;
        clearedResults = { ...model.results };
        copyStatus = '';
        logPage = 0;
        resultPage = 0;
      }}
    >
      Clear log
    </Button>
    <Button onclick={() => copy('short')}>Copy short log</Button>
    <Button onclick={() => copy('verbose')} tooltip="Includes settings and local paths">
      Copy diagnostics
    </Button>
    {#if moveRetriesById.size}
      <Button disabled={model.running || model.originalReviewBusy || model.checkingOriginalRetries}
        tooltip="Retry saved original moves without converting again. Each original and JXL will be checked."
        onclick={() => model.retryAllOriginalMoves()}>
        Retry move all ({moveRetriesById.size})
      </Button>
    {/if}
    <label class="copy-filter">
      <input type="checkbox" bind:checked={copyIssuesOnly} onchange={() => saveLogView({ failedOnly, copyIssuesOnly })} /> Copy warnings and errors only
    </label>
    <Button
      class="log-filter"
      onclick={() => {
        failedOnly = !failedOnly;
        saveLogView({ failedOnly, copyIssuesOnly });
        logPage = 0;
        resultPage = 0;
      }}
    >
      {failedOnly ? 'Show all' : 'Show failures'}
    </Button>
    {#if Object.keys(model.results).length}<Button onclick={() => model.exportResults()}>
        Export results…
      </Button>{/if}
    {#if !model.running && Object.values(model.statuses).some( (status) => ['error', 'needs-review', 'reviewed'].includes(status) )}
      <Button onclick={() => model.start(true)}>Retry failed / reviewed</Button>
    {/if}
  </div>
  {#if copyStatus}<p class="copy-status" role="status">{copyStatus}</p>{/if}
  <div class="entries" role="log" aria-live="polite" aria-relevant="additions">
    {#if !model.logs.length}<p class="hint">
        Conversion results and encoder messages will appear here.
      </p>{/if}
    {#if visibleLogs.pages > 1}
      <nav class="page-controls" aria-label="Conversion log pages">
        <Button
          disabled={visibleLogs.page >= visibleLogs.pages - 1}
          onclick={() => (logPage = visibleLogs.page + 1)}
        >
          Older log
        </Button>
        <span>Page {visibleLogs.page + 1} of {visibleLogs.pages} (newest page first)</span>
        <Button disabled={visibleLogs.page === 0} onclick={() => (logPage = visibleLogs.page - 1)}>
          Newer log
        </Button>
      </nav>
    {/if}
    {#each visibleLogs.entries as entry (entry.id)}
      <div class="log-entry">
        <pre class={entry.level}>{entry.message}</pre>
        {#if entry.moveRetryId && moveRetriesById.has(entry.moveRetryId)}
          <Button size="sm" disabled={model.running || model.originalReviewBusy || model.checkingOriginalRetries}
            aria-label={`Retry moving ${moveRetriesById.get(entry.moveRetryId)?.sourcePath}`}
            tooltip="Retry this original move without converting again."
            onclick={() => model.retryOriginal(entry.moveRetryId!)}>Retry move…</Button>
        {/if}
      </div>
    {/each}
    {#if visibleResults.pages > 1}
      <nav class="page-controls" aria-label="Conversion result pages">
        <Button
          disabled={visibleResults.page >= visibleResults.pages - 1}
          onclick={() => (resultPage = visibleResults.page + 1)}
        >
          Older results
        </Button>
        <span>Page {visibleResults.page + 1} of {visibleResults.pages} (newest page first)</span>
        <Button
          disabled={visibleResults.page === 0}
          onclick={() => (resultPage = visibleResults.page - 1)}
        >
          Newer results
        </Button>
      </nav>
    {/if}
    {#each visibleResults.entries as [fileId, result] (fileId)}
      {#if ['error', 'needs-review'].includes(result.status)}
        <div class="issue-action">
          <span>
            {result.name}: {model.statuses[fileId] === 'reviewed'
              ? 'Settings selected — ready to retry.'
              : result.message ||
                (result.status === 'needs-review' ? 'Needs review' : 'Conversion issue')}
          </span>
          {#if ['.exr', '.iff'].includes(fileFormats.get(fileId) ?? '')}
            <Button
              disabled={model.statuses[fileId] === 'running'}
              onclick={() => model.openSourceReview(fileId)}
            >
              Review source…
            </Button>
          {/if}
        </div>
      {:else if result.status === 'success'}
        <div>
          <span>
            {result.name}: {bytes(result.inputBytes ?? 0)} → {bytes(result.outputBytes ?? 0)}
          </span>
          <Button onclick={() => model.perform(() => window.desktop.revealOutput(fileId))}>
            Show output
          </Button>
          {#if result.original}
            <span>Original: {result.original.message}</span>
          {/if}
        </div>
      {:else}
        <div class="issue-action">{result.name}: {result.message || result.status}</div>
      {/if}
    {/each}
  </div>
  {#if model.summary}<div class="summary">
      <strong>{model.summary.cancelled ? 'Stopped' : 'Batch complete'}</strong><span>
        {model.summary.succeeded} converted · {model.summary.failed} failed · {model.summary
          .skipped} skipped
        {#if model.summary.needsReview}
          · {model.summary.needsReview} needs review{/if}
      </span><span>
        {bytes(model.summary.inputBytes)} → {bytes(model.summary.outputBytes)} · {(
          model.summary.elapsedMs / 1000
        ).toFixed(1)}s
      </span>
    </div>{/if}
</section>

<style>
  .log-panel {
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    height: 100%;
    border: 0;
    border-radius: 0;
  }
  .copy-status {
    margin: 0;
    padding: 0 var(--section-space) var(--control-padding-y);
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
  }
  .issue-action {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-block: 10px;
    border-bottom: 1px solid var(--border);
    font-size: calc(12px * var(--text-scale, 1));
  }
  .page-controls {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 8px 0;
    font-size: calc(11px * var(--text-scale, 1));
    color: var(--muted);
  }
  .panel-heading {
    flex-wrap: wrap;
  }
  .copy-filter {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: calc(12px * var(--text-scale, 1));
  }
  .entries {
    flex: 1;
    overflow: auto;
    min-height: 0;
    padding: 0 var(--section-space) var(--section-space);
  }
  :global(.log-filter) {
    min-width: 10em;
  }
  pre {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font:
      calc(12px * var(--text-scale, 1))/1.6 Consolas,
      monospace;
    padding: var(--row-space) 0;
    margin: 0;
  }
  .log-entry {
    padding-bottom: var(--row-space);
    border-bottom: 1px solid var(--border);
  }
  .success {
    color: var(--success);
  }
  .error {
    color: var(--danger);
  }
  .running,
  .skipped,
  .cancelled {
    color: var(--muted);
  }
  .needs-review {
    color: var(--warning, #d29922);
  }
  .warning {
    color: var(--warning, #d29922);
  }
  .summary {
    display: grid;
    gap: 8px;
    border-top: 1px solid var(--border);
    padding: var(--section-space);
    background: var(--hover);
    font-size: calc(12px * var(--text-scale, 1));
  }
</style>
