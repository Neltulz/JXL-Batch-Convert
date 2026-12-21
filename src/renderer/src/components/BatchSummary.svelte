<script lang="ts">
  import type { BatchSummary } from '../../../shared/types';
  import { bytes } from '../lib/format';

  let { summary }: { summary: BatchSummary } = $props();
  const needsReview = $derived(summary.needsReview ?? 0);
  const heading = $derived(summary.workerFailed
    ? 'Batch failed'
    : summary.cancelled
    ? 'Batch stopped'
    : summary.failed || needsReview
      ? 'Batch complete with issues'
      : 'Batch complete');
  const tone = $derived(summary.workerFailed || summary.failed ? 'danger'
    : summary.cancelled || needsReview ? 'warning'
    : summary.succeeded ? 'success' : 'neutral');
  const savedBytes = $derived(summary.inputBytes - summary.outputBytes);
  const sizePercent = $derived(summary.inputBytes > 0
    ? Math.abs(savedBytes / summary.inputBytes) * 100
    : null);
  const percentFormat = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });
  const countFormat = new Intl.NumberFormat();
</script>

<div class="summary" data-tone={tone} role="status">
  <div class="heading">
    <h3>{heading}</h3>
    <span>Elapsed {(summary.elapsedMs / 1000).toFixed(1)} s</span>
  </div>
  <dl class="outcomes">
    <div class:success={summary.succeeded > 0}>
      <dt>Converted</dt>
      <dd>{countFormat.format(summary.succeeded)}</dd>
    </div>
    <div class:danger={summary.failed > 0}>
      <dt>Failed</dt>
      <dd>{countFormat.format(summary.failed)}</dd>
    </div>
    <div class:warning={needsReview > 0}>
      <dt>Needs review</dt>
      <dd>{countFormat.format(needsReview)}</dd>
    </div>
    <div>
      <dt>Skipped</dt>
      <dd>{countFormat.format(summary.skipped)}</dd>
    </div>
  </dl>
  {#if summary.succeeded > 0}
    <p class="sizes">
      <span>Converted files</span>
      <span>{bytes(summary.inputBytes)} source → {bytes(summary.outputBytes)} JXL</span>
      {#if savedBytes === 0}
        <span>Same size</span>
      {:else}
        <span class:success={savedBytes > 0} class:warning={savedBytes < 0}>
          {bytes(Math.abs(savedBytes))} {savedBytes > 0 ? 'smaller' : 'larger'}{#if sizePercent !== null}
            ({sizePercent < 0.1 ? `<${percentFormat.format(0.1)}` : percentFormat.format(sizePercent)}%){/if}
        </span>
      {/if}
    </p>
  {/if}
</div>

<style>
  .summary {
    --summary-warning: var(--warning, light-dark(#8a5d00, #e3b341));
    --summary-accent: var(--border);
    display: grid;
    flex-shrink: 0;
    gap: var(--row-space);
    border-top: 2px solid var(--summary-accent);
    padding: var(--section-space);
    background: var(--hover);
  }
  .summary[data-tone='success'] { --summary-accent: var(--success); }
  .summary[data-tone='danger'] { --summary-accent: var(--danger); }
  .summary[data-tone='warning'] { --summary-accent: var(--summary-warning); }
  .heading, .sizes {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
  }
  .heading { justify-content: space-between; }
  h3 {
    margin: 0;
    font-size: 1.15rem;
  }
  .heading span, .sizes { color: var(--muted); }
  .outcomes {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(6.5rem, 100%), 1fr));
    gap: 6px;
    margin: 0;
  }
  .outcomes div {
    display: flex;
    flex-direction: column;
    gap: 2px;
    border: 1px solid var(--border);
    border-radius: 5px;
    padding: 6px 8px;
    color: var(--muted);
  }
  .outcomes dd {
    order: -1;
    margin: 0;
    font-size: 1.25rem;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }
  .sizes { margin: 0; }
  .outcomes .success, .sizes .success { color: var(--success); }
  .outcomes .danger { color: var(--danger); }
  .outcomes .warning, .sizes .warning { color: var(--summary-warning); }
</style>
