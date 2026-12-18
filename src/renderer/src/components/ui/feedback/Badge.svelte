<script lang="ts">
  import type { Snippet } from 'svelte';
  let {
    children,
    tone = 'neutral'
  }: { children: Snippet; tone?: 'neutral' | 'success' | 'danger' | 'info' | 'warning' } = $props();
</script>

<span class={['badge', tone]}>{@render children()}</span>

<style>
  .badge {
    display: inline-flex;
    align-items: center;
    border: 1px solid var(--border);
    border-radius: 5px;
    padding: 2px 7px;
    font-size: calc(11px * var(--text-scale, 1));
    line-height: 1.4;
    color: var(--muted);
    background: var(--hover);
  }
  .success {
    color: var(--success);
  }
  .danger {
    color: var(--danger);
  }
  .info {
    color: var(--accent-secondary);
  }
  .warning {
    color: var(--warning, #d29922);
  }
</style>
