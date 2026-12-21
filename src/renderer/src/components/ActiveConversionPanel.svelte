<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import { onMount } from 'svelte';
  import ProgressBar from './ui/feedback/ProgressBar.svelte';

  let { model, height = 185 }: { model: AppController; height?: number } = $props();
  const progress = $derived(model.staging ? model.staged : model.completed);
  const phaseLabel = $derived(model.staging ? 'Converting' : 'Finalizing outputs');
  let now = $state(Date.now());
  onMount(() => {
    const timer = setInterval(() => { now = Date.now(); }, 1000);
    return () => clearInterval(timer);
  });
  function elapsed(startedAtMs: number | undefined): string {
    if (startedAtMs === undefined || !Number.isFinite(startedAtMs) || startedAtMs < 0) return '—';
    return `${Math.max(0, Math.floor((now - startedAtMs) / 1000))} s`;
  }
</script>

{#if model.running}
  <section class="active-panel" aria-label="Active conversions" style:height={`${height}px`}>
    <div class="active-heading">
      <strong>{model.cancelling ? 'Stopping' : model.paused ? 'Paused' : 'Processing'}</strong>
      <span>{model.activeJobs.length} active</span>
    </div>
    {#if model.activeJobs.length}
      <ul class="active-list" aria-label="Files currently being processed">
        {#each model.activeJobs as job (job.fileId)}
          <li>
            <span class="spinner" aria-hidden="true"></span>
            <span class="job-name">{job.name}</span>
            <span class="job-phase">{job.phase === 'publishing' ? 'Finalizing' : 'Converting'}</span>
            <span class="job-elapsed" aria-label={`Time in current phase: ${elapsed(job.startedAtMs)}`}>{elapsed(job.startedAtMs)}</span>
          </li>
        {/each}
      </ul>
    {:else}
      <div class="waiting">{model.cancelling ? 'Finishing active work…' : model.paused ? 'Waiting to resume' : 'Preparing the next files…'}</div>
    {/if}
    <div class="progress-heading"><span>{phaseLabel}</span><span>{progress} / {model.total}</span></div>
    <ProgressBar value={progress} max={model.total} label={`${phaseLabel} progress`} />
  </section>
{/if}

<style>
  .active-panel {
    display: flex;
    flex-direction: column;
    flex: none;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    padding: 8px 10px;
    border-top: 1px solid var(--border);
    background: var(--panel);
    font-size: calc(11px * var(--text-scale, 1));
  }
  .active-heading, .progress-heading {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    color: var(--muted);
  }
  .active-heading strong { color: var(--accent-secondary); }
  .active-list { flex: 1; min-height: 0; margin: 5px 0; padding: 0; list-style: none; overflow-y: auto; scrollbar-gutter: stable both-edges; }
  .active-list li { display: grid; grid-template-columns: 12px minmax(0, 1fr) auto auto; align-items: center; gap: 6px; min-height: 21px; }
  .job-name { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; color: var(--text); }
  .job-phase { color: var(--accent-secondary); white-space: nowrap; }
  .job-elapsed { color: var(--muted); white-space: nowrap; font-variant-numeric: tabular-nums; text-align: right; }
  .spinner { width: 10px; height: 10px; border: 1.5px solid var(--border); border-top-color: var(--accent-secondary); border-radius: 50%; animation: spin .8s linear infinite; }
  .waiting { flex: 1; min-height: 0; overflow: auto; padding: 5px 0; color: var(--muted); }
  .progress-heading { margin: 5px 0 4px; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .spinner { animation: none; } }
  :global(:root[data-reduce-motion='true']) .spinner { animation: none; }
</style>
