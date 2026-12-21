<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import Dialog from './ui/overlays/Dialog.svelte';
  import { Button } from './ui/controls';
  import NoLagTooltipTrigger from './ui/overlays/NoLagTooltipTrigger.svelte';

  let { model }: { model: AppController } = $props();
  const plan = $derived(model.preflight);
  const pageSize = 20;
  let page = $state(0);
  const filename = (path: string): string => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
  const compactReason = (reason: string): string =>
    reason.replace(/^Could not read file details\.\s*Image details unavailable\.?$/i, 'Image details unavailable.');
  $effect(() => {
    if (!plan) page = 0;
  });
</script>

{#if plan}
  {@const total = plan.ready + plan.review + plan.unsupported}
  <Dialog open wide title={plan.failedOnly ? 'Review retry' : 'Review conversion'} onclose={() => model.cancelPreflight()}>
    <section class="preflight">
      <div class="counts" aria-label="File review counts">
        <span class:positive={plan.ready > 0}><span class="count-icon" aria-hidden="true">✓</span><strong>{plan.ready}</strong> No known issues</span>
        <span class:caution={plan.review > 0}><span class="count-icon" aria-hidden="true">!</span><strong>{plan.review}</strong> Needs review</span>
        <span class:danger={plan.unsupported > 0}><span class="count-icon" aria-hidden="true">×</span><strong>{plan.unsupported}</strong> Unsupported</span>
      </div>
      <p class="checks">{#if plan.uninspected}File details unchecked for {plan.uninspected} of {total} · {/if}Additional checks run when conversion starts.</p>
      {#each plan.blockers as blocker}<p class="notice danger" role="alert"><span aria-hidden="true">!</span><strong>{blocker}</strong></p>{/each}
      {#if plan.encoderWarning}<p class="notice caution"><span aria-hidden="true">!</span>{plan.encoderWarning}</p>{/if}
      {#if plan.checkingPublication}<p class="notice" role="status">Checking for unresolved outputs…</p>{/if}
      <div class="policies">
        <div class="policy-row"><strong>Originals</strong><div>{#each plan.originals as line, index}<p class:danger={index === 0 && plan.originalAction === 'delete'} class:caution={index === 0 && plan.originalAction === 'recycle'}>{line}</p>{/each}</div></div>
        <div class="policy-row"><strong>Output</strong><p class:danger={plan.outputOverwrite}>{plan.output}</p></div>
        {#if plan.originalDetails?.length}
          <details><summary>Eligibility and verification</summary>{#each plan.originalDetails as line}<p>{line}</p>{/each}</details>
        {/if}
      </div>
      {#if plan.unsupported && !plan.blockers.length && !plan.checkingPublication}
        <p class="notice caution"><span aria-hidden="true">!</span>Unsupported files may fail if you continue.</p>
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
              <li class:danger={issue.category === 'Unsupported'} class:caution={issue.category === 'Needs review'}>
                <span class="issue-icon" aria-hidden="true">{issue.category === 'Unsupported' ? '×' : '!'}</span>
                <div class="issue-copy">
                  <div class="issue-heading"><strong>{issue.blocking ? 'Batch conflict' : issue.category}</strong><span aria-hidden="true"> · </span><span class="filename" aria-hidden="true">{filename(issue.path)}</span><span class="sr-only">{issue.path}</span></div>
                  <p>{compactReason(issue.reason)}</p>
                </div>
                <NoLagTooltipTrigger label={`Details for ${filename(issue.path)}`} text={{ heading: issue.blocking ? 'Batch conflict' : issue.category, text: issue.reason, rows: [{ label: 'File', value: issue.path }] }} />
              </li>
            {/each}
          </ul>
        {/key}
      {/if}
    </section>
    {#snippet footer()}
      <Button onclick={() => model.cancelPreflight()}>Cancel</Button>
      {#if !plan.blockers.length && !plan.checkingPublication}
        <Button variant={plan.originalAction === 'delete' || plan.originalAction === 'recycle' || plan.outputOverwrite ? 'danger' : 'primary'} busy={model.confirming}
          disabled={model.running || model.scanning || model.originalReviewBusy}
          onclick={() => model.continueBatch()}>Continue</Button>
      {/if}
    {/snippet}
  </Dialog>
{/if}

<style>
  .preflight { --caution: var(--warning, light-dark(#805400, #e3b341)); font-size: calc(12px * var(--text-scale, 1)); display: grid; gap: 8px; line-height: 1.35; min-width: 0; }
  p, ul { margin: 0; }
  .counts, nav { display: flex; flex-wrap: wrap; align-items: center; gap: 5px 14px; }
  .counts > span { display: inline-flex; align-items: center; gap: 4px; color: var(--muted); white-space: nowrap; }
  .counts .positive { color: var(--success); }
  .caution { color: var(--caution); }
  .counts .caution { color: var(--caution); }
  .danger, .counts .danger { color: var(--danger); }
  .count-icon, .issue-icon { display: inline-grid; place-items: center; flex: none; width: 16px; height: 16px; border-radius: 50%; background: color-mix(in srgb, currentColor 14%, transparent); font-weight: 700; }
  .checks { color: var(--muted); }
  .policies { display: grid; gap: 5px; padding: 7px 9px; border: 1px solid var(--border); border-radius: 7px; background: var(--hover); }
  .policy-row { display: grid; grid-template-columns: 64px minmax(0, 1fr); gap: 7px; }
  .policy-row > strong { color: var(--accent-secondary); }
  .policy-row > div { display: grid; gap: 2px; }
  details { padding-left: 71px; color: var(--muted); }
  details summary { color: var(--accent-secondary); cursor: pointer; }
  details p { margin-top: 3px; }
  .notice { display: flex; align-items: baseline; gap: 6px; }
  ul { padding: 0; list-style: none; }
  li { display: grid; grid-template-columns: 16px minmax(0, 1fr) 16px; align-items: start; gap: 7px; padding: 6px 0; border-top: 1px solid var(--border); }
  .issue-copy { min-width: 0; }
  .issue-heading { display: flex; min-width: 0; gap: 3px; }
  .issue-heading strong { flex: none; }
  .filename { color: var(--text); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .issue-copy p { color: var(--text); overflow-wrap: anywhere; }
  .sr-only { position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; border: 0; }
  @media (max-width: 460px) { .policy-row { grid-template-columns: 1fr; gap: 1px; } details { padding-left: 0; } }
</style>
