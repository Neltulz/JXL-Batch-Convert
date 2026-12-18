<script lang="ts">
  import type { Snippet } from 'svelte';
  import ResponsiveFieldGroup from './ResponsiveFieldGroup.svelte';
  import NoLagTooltipTrigger from '../overlays/NoLagTooltipTrigger.svelte';
  import type { TooltipContent } from '../overlays/no-lag-tooltip';
  import ResetIcon from '../controls/ResetIcon.svelte';
  let {
    title,
    help,
    onreset,
    resetDisabled = false,
    children
  }: {
    title: string;
    help?: TooltipContent;
    onreset?: () => void;
    resetDisabled?: boolean;
    children: Snippet;
  } = $props();
  const headingId = $props.id();
</script>

<section class="settings-group" aria-labelledby={headingId}>
  <div class="group-heading">
    <h3 id={headingId}>{title}</h3>
    {#if help}<NoLagTooltipTrigger label={`About ${title.toLowerCase()}`} text={help} />{/if}
    <ResetIcon label={`${title} group`} disabled={resetDisabled} {onreset} />
  </div>
  <ResponsiveFieldGroup><div class="settings-rows">{@render children()}</div></ResponsiveFieldGroup>
</section>

<style>
  .settings-group {
    min-width: 0;
  }
  .group-heading {
    display: flex;
    align-items: center;
    gap: var(--field-gap);
    margin-bottom: var(--row-space);
  }
  h3 {
    margin: 0;
    color: var(--text);
    font-size: calc(12px * var(--text-scale, 1));
    font-weight: 600;
  }
  .settings-rows {
    display: grid;
    gap: 1px;
    min-width: 0;
  }
</style>
