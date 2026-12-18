<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import Dialog from './ui/overlays/Dialog.svelte';
  import { Button } from './ui/controls';

  let { model }: { model: AppController } = $props();
  const plan = $derived(model.preflight);
  const pageSize = 20;
  let page = $state(0);
  $effect(() => {
    if (!plan) page = 0;
  });
</script>

{#if plan}
  {@const total = plan.ready + plan.review + plan.unsupported}
  <Dialog open wide title={plan.failedOnly ? 'Review retry' : 'Review conversion'} onclose={() => model.cancelPreflight()}>
    <section>
      <div class="counts">
        <span><strong>{plan.ready}</strong> No known issues</span>
        <span><strong>{plan.review}</strong> Needs review</span>
        <span><strong>{plan.unsupported}</strong> Unsupported format or settings</span>
      </div>
      <p>Estimate for {total} selected {total === 1 ? 'file' : 'files'} based on settings and available details. The backend still checks file contents, permissions, output paths and recovery records. Unresolved journals or checkpoints can block the entire batch.</p>
      {#if plan.uninspected}<p>Source details not yet inspected for {plan.uninspected} of {total}.</p>{/if}
      <div>
        <strong>Originals</strong>
        {#each plan.originals as line}<p>{line}</p>{/each}
      </div>
      <p><strong>Output</strong> · {plan.output}</p>
      {#if plan.encoderWarning}<p class="warning">{plan.encoderWarning}</p>{/if}
      {#if plan.checkingPublication}<p role="status">Checking output publication journals and checkpoints…</p>{/if}
      {#each plan.blockers as blocker}<strong class="warning">{blocker}</strong>{/each}
      {#if !plan.blockers.length && !plan.checkingPublication}
        <p>Continue requests conversion of {total} {total === 1 ? 'file' : 'files'}.
          {#if plan.unsupported || plan.review}
            {#if plan.unsupported}Unsupported files will be submitted and can fail individually.{/if}
            {#if plan.review}Files needing source review may return for review.{/if}
            Cancel to adjust settings or review the queue.
          {/if}
        </p>
      {/if}
      {#if plan.issues.length}
        {#if plan.issues.length > pageSize}
          <nav aria-label="File issues">
            <Button disabled={!page} onclick={() => page--}>Previous</Button>
            <span role="status" aria-live="polite" aria-atomic="true">
              Issues {page * pageSize + 1}–{Math.min((page + 1) * pageSize, plan.issues.length)} of {plan.issues.length}
            </span>
            <Button disabled={(page + 1) * pageSize >= plan.issues.length} onclick={() => page++}>Next</Button>
          </nav>
        {/if}
        {#key page}
          <ul>
            {#each plan.issues.slice(page * pageSize, (page + 1) * pageSize) as issue}
              <li><strong>{issue.category}</strong> · {issue.path}<br />{issue.reason}</li>
            {/each}
          </ul>
        {/key}
      {/if}
    </section>
    {#snippet footer()}
      <Button onclick={() => model.cancelPreflight()}>Cancel</Button>
      {#if !plan.blockers.length && !plan.checkingPublication}
        <Button variant="primary" busy={model.confirming}
          disabled={model.running || model.scanning || model.originalReviewBusy}
          onclick={() => model.continueBatch()}>Continue</Button>
      {/if}
    {/snippet}
  </Dialog>
{/if}

<style>
  section { font-size: calc(12px * var(--text-scale, 1)); display: grid; gap: 12px; max-height: 58dvh; overflow: auto; overflow-wrap: anywhere; }
  p, ul { margin: 0; }
  .counts, nav { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 20px; }
  .counts strong { font-size: calc(12px * var(--text-scale, 1)); }
  .warning { border-inline-start: 3px solid currentColor; padding-inline-start: 10px; }
  ul { padding: 0; list-style: none; }
  li { padding: 8px 0; border-top: 1px solid var(--border); }
</style>
