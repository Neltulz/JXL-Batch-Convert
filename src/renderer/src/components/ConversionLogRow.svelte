<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { TooltipContent } from './ui/overlays/no-lag-tooltip';
  import NoLagTooltipTrigger from './ui/overlays/NoLagTooltipTrigger.svelte';

  let {
    level,
    heading,
    detail,
    description,
    log = false,
    hasRowActions = false,
    compactActions = false,
    groupPosition,
    action
  }: {
    level: string;
    heading: string;
    detail?: string;
    description?: TooltipContent;
    log?: boolean;
    hasRowActions?: boolean;
    compactActions?: boolean;
    groupPosition?: string;
    action?: Snippet;
  } = $props();

  const icons: Record<string, { symbol: string; label: string; tone: string }> = {
    success: { symbol: '✓', label: 'Converted', tone: 'success' },
    error: { symbol: '×', label: 'Error', tone: 'danger' },
    warning: { symbol: '!', label: 'Warning', tone: 'warning' },
    'needs-review': { symbol: '?', label: 'Needs review', tone: 'warning' },
    reviewed: { symbol: '✓', label: 'Ready to retry', tone: 'info' },
    running: { symbol: '↻', label: 'Processing', tone: 'info' },
    skipped: { symbol: '↷', label: 'Skipped', tone: 'muted' },
    cancelled: { symbol: '■', label: 'Stopped', tone: 'muted' }
  };
  const icon = $derived(icons[level === 'warn' ? 'warning' : level] ??
    { symbol: 'i', label: 'Information', tone: 'info' });
  const issue = $derived(icon.tone === 'warning' || icon.tone === 'danger');
  const tooltip = $derived(description ?? [heading, detail].filter(Boolean).join(' — '));
</script>

<div class="log-entry" class:has-actions={hasRowActions} class:compact-actions={compactActions} data-tone={icon.tone}>
  <div class="row-icons">
    <span class="type-icon" aria-hidden="true">{icon.symbol}</span>
  </div>
  <div class="row-copy" role="group" aria-label={icon.label}>
    <div class="heading-line">
      {#if groupPosition}<span class="group-position">{groupPosition}</span>{/if}
      <svelte:element this={log ? 'pre' : 'span'} class="row-heading">{heading}</svelte:element>
      {#if issue}<NoLagTooltipTrigger text={tooltip} label={`${icon.label} details for ${heading}`} />{/if}
    </div>
    {#if detail}<span class="row-detail">{detail}</span>{/if}
  </div>
  {#if hasRowActions && action}<div class="row-action">{@render action()}</div>{/if}
</div>

<style>
  .log-entry {
    --tone: var(--muted);
    display: grid;
    grid-template-columns: 1.35em minmax(0, 1fr);
    align-items: center;
    gap: 5px;
    height: 100%;
    padding: 2px 6px;
    border-bottom: 1px solid var(--border);
    line-height: 1.3;
  }
  .log-entry.has-actions { grid-template-columns: 1.35em minmax(0, 1fr) 8.5em; }
  .log-entry.has-actions.compact-actions { grid-template-columns: 1.35em minmax(0, 1fr) 24px; }
  [data-tone='success'] { --tone: var(--success); }
  [data-tone='danger'] { --tone: var(--danger); }
  [data-tone='warning'] { --tone: var(--warning, color-mix(in srgb, var(--text) 56%, #b47700)); }
  [data-tone='info'] { --tone: color-mix(in srgb, var(--text) 52%, var(--accent-secondary)); }
  .row-icons {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .type-icon {
    display: grid;
    place-items: center;
    width: 1.35em;
    height: 1.35em;
    border-radius: 4px;
    color: var(--tone);
    background: color-mix(in srgb, var(--tone) 13%, transparent);
    font-weight: 700;
    line-height: 1;
  }
  .row-copy {
    min-width: 0;
    border-radius: 2px;
  }
  .heading-line { display: flex; align-items: center; gap: 4px; min-width: 0; }
  .group-position { flex: none; color: var(--muted); font-variant-numeric: tabular-nums; }
  .row-heading,
  .row-detail {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .row-heading {
    flex: 1;
    min-width: 0;
    margin: 0;
    font: inherit;
    font-weight: 600;
  }
  .row-detail { color: var(--tone); }
  .heading-line:only-child .row-heading { color: var(--tone); }
  .row-action { display: flex; justify-content: flex-end; min-width: 0; }
  .row-action :global(.ui-button) {
    width: 100%;
    min-height: 24px;
    padding: 2px 4px;
    font-size: inherit;
  }
  .row-action :global(.ui-button.reveal-output) { width: 24px; min-width: 24px; height: 24px; }
  @container log-sidebar (max-width: 240px) {
    .log-entry.has-actions { grid-template-columns: 1.35em minmax(0, 1fr) 24px; }
    .log-entry { gap: 3px; padding-inline: 3px; }
    .row-action :global(.ui-button) { width: 24px; min-width: 24px; height: 24px; overflow: hidden; white-space: nowrap; }
  }
</style>
