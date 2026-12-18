<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Collapsible } from 'bits-ui';
  let {
    label,
    detail,
    compact = false,
    separator = true,
    open = $bindable(false),
    onopenchange,
    children
  }: {
    label: string;
    detail?: string;
    compact?: boolean;
    separator?: boolean;
    open?: boolean;
    onopenchange?: (open: boolean) => void;
    children: Snippet;
  } = $props();
</script>

<Collapsible.Root bind:open onOpenChange={(value) => onopenchange?.(value)}>
{#snippet child({ props })}
<section
  {...props}
  class="disclosure"
  class:compact
  class:no-separator={!separator}
  class:expanded={open}
  style:background-color={open ? 'var(--disclosure-expanded)' : undefined}
  style:border-color={open ? 'var(--disclosure-border)' : 'transparent'}
>
  <Collapsible.Trigger>
  {#snippet child({ props: triggerProps })}
  <div
    {...triggerProps}
    role="button"
    tabindex="0"
    class="heading"
    ondblclick={(event) => event.preventDefault()}
  >
    <span class="chevron" class:open aria-hidden="true">▸</span><span>{label}</span>
    {#if detail}<span class="detail">· {detail}</span>{/if}
  </div>
  {/snippet}
  </Collapsible.Trigger>
  <Collapsible.Content forceMount hiddenUntilFound={false}>
  {#snippet child({ props: contentProps })}
  <div {...contentProps} class="body" class:open aria-hidden={!open} inert={!open}>
    <div class="content">{@render children()}</div>
  </div>
  {/snippet}
  </Collapsible.Content>
</section>
{/snippet}
</Collapsible.Root>

<style>
  .disclosure {
    min-width: 0;
    margin-block: 4px;
    border: 1px solid transparent;
    border-radius: 8px;
    transition:
      background-color 120ms ease,
      border-color 120ms ease;
  }
  .heading {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: var(--row-space) 10px;
    border-radius: 6px;
    cursor: pointer;
    font-weight: 600;
    user-select: none;
    -webkit-user-select: none;
    transition: background 120ms ease;
  }
  .heading:hover {
    background: var(--hover);
  }
  .heading:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
    border-radius: 3px;
  }
  .chevron {
    display: inline-block;
    transition: transform 180ms ease;
  }
  .chevron.open {
    transform: rotate(90deg);
  }
  .detail {
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
    font-weight: 400;
  }
  .body {
    display: none;
  }
  .body.open {
    display: block;
  }
  .content {
    min-width: 0;
    padding: var(--row-space) 10px;
  }
  .content::after {
    content: '';
    display: block;
    height: 1px;
    margin-block: var(--control-padding-y) var(--section-space);
    background: var(--border);
  }
  .no-separator > .body > .content::after,
  .disclosure:last-child > .body > .content::after {
    display: none;
  }
  .compact .heading {
    padding: var(--control-padding-y) 12px;
  }
  .compact .content {
    padding-inline: 12px;
  }
  @media (prefers-reduced-motion: reduce) {
    .body,
    .chevron,
    .heading,
    .content,
    .disclosure {
      transition: none;
    }
  }
</style>
