<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import { bytes } from '../lib/format';
  import Button from './ui/controls/Button.svelte';
  let { model }: { model: AppController } = $props();
</script>

<section class="panel log-panel">
  <div class="panel-heading">
    <h2>Conversion log</h2>
    <Button
      onclick={() => {
        model.logs = [];
        model.summary = null;
      }}
    >
      Clear log
    </Button>
  </div>
  <div class="entries" role="log" aria-live="polite" aria-relevant="additions">
    {#if !model.logs.length}<p class="hint">
        Conversion results and encoder messages will appear here.
      </p>{/if}
    {#each model.logs as entry (entry.id)}<pre class={entry.level}>{entry.message}</pre>{/each}
  </div>
  {#if model.summary}<div class="summary">
      <strong>{model.summary.cancelled ? 'Stopped' : 'Batch complete'}</strong><span>
        {model.summary.succeeded} converted · {model.summary.failed} failed · {model.summary
          .skipped} skipped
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
  .entries {
    flex: 1;
    overflow: auto;
    min-height: 0;
    padding: 0 16px 16px;
  }
  pre {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font:
      12px/1.6 Consolas,
      monospace;
    padding: 10px 0;
    border-bottom: 1px solid var(--border);
    margin: 0;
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
  .summary {
    display: grid;
    gap: 8px;
    border-top: 1px solid var(--border);
    padding: 16px;
    background: var(--hover);
    font-size: 12px;
  }
</style>
