<script lang="ts">
  import type { Snippet } from 'svelte';
  let {
    title,
    description,
    icon,
    children
  }: { title: string; description?: string; icon?: Snippet; children?: Snippet } = $props();
</script>

<div class="empty-state">
  {#if icon}<span aria-hidden="true">{@render icon()}</span>{/if}<strong>
    {title}
  </strong>{#if description}<p>{description}</p>{/if}{@render children?.()}
</div>

<style>
  .empty-state {
    display: grid;
    justify-items: center;
    gap: 8px;
    padding: 28px 16px;
    color: var(--text);
    text-align: center;
  }
  strong {
    font-size: 16px;
  }
  p {
    margin: 0;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.5;
  }
</style>
