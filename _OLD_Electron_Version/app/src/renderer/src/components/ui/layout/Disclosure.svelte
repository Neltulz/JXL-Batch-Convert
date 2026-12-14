<script lang="ts">
  import type { Snippet } from 'svelte';
  const id = $props.id();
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
  function toggle(): void {
    open = !open;
    onopenchange?.(open);
  }
  function keydown(event: KeyboardEvent): void {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      toggle();
    }
  }
</script>

<section
  class="disclosure"
  class:compact
  class:no-separator={!separator}
  class:expanded={open}
  style:background-color={open ? 'var(--disclosure-expanded)' : undefined}
  style:border-color={open ? 'var(--disclosure-border)' : 'transparent'}
>
  <div
    role="button"
    tabindex="0"
    aria-expanded={open}
    aria-controls={id}
    class="heading"
    onclick={toggle}
    onkeydown={keydown}
    ondblclick={(event) => event.preventDefault()}
  >
    <span class="chevron" class:open aria-hidden="true">▸</span><span>{label}</span>
    {#if detail}<span class="detail">· {detail}</span>{/if}
  </div>
  <div {id} class="body" class:open aria-hidden={!open} inert={!open}>
    <div class="content">{@render children()}</div>
  </div>
</section>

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
    padding: 12px 10px;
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
    font-size: 12px;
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
    padding: 12px 10px;
  }
  .content::after {
    content: '';
    display: block;
    height: 1px;
    margin-block: 8px 14px;
    background: var(--border);
  }
  .no-separator > .body > .content::after,
  .disclosure:last-child > .body > .content::after {
    display: none;
  }
  .compact .heading {
    padding: 8px 12px;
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
