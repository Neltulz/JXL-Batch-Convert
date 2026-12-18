<script lang="ts">
  import type { Snippet } from 'svelte';
  let { children, hidden = false }: { children: Snippet; hidden?: boolean } = $props();
</script>

<div class="settings-row" {hidden}>{@render children()}</div>

<style>
  .settings-row {
    min-width: 0;
    padding: var(--row-space) calc(var(--row-space) + 2px);
    border-radius: 0;
    background: var(--panel);
  }
  .settings-row:first-child {
    border-top-left-radius: 6px;
    border-top-right-radius: 6px;
  }
  .settings-row:not([hidden]):not(:has(~ :global(.settings-row:not([hidden])))) {
    border-bottom-left-radius: 6px;
    border-bottom-right-radius: 6px;
  }
</style>
