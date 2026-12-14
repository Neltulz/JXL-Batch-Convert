<script lang="ts">
  import type { Snippet } from 'svelte';
  import IconButton from '../controls/IconButton.svelte';
  let {
    title,
    children,
    tone = 'info',
    ondismiss
  }: {
    title?: string;
    children: Snippet;
    tone?: 'info' | 'success' | 'warning' | 'danger';
    ondismiss?: () => void;
  } = $props();
</script>

<div role={tone === 'danger' || tone === 'warning' ? 'alert' : 'status'} class={['alert', tone]}>
  <div>
    {#if title}<strong>{title}</strong>{/if}
    <div class="message">{@render children()}</div>
  </div>
  {#if ondismiss}<IconButton label="Dismiss notification" size="sm" onclick={ondismiss}>
      ×
    </IconButton>{/if}
</div>

<style>
  .alert {
    display: flex;
    gap: 16px;
    justify-content: space-between;
    align-items: start;
    padding: 12px 16px;
    border: 1px solid var(--border);
    border-left: 3px solid var(--accent-secondary);
    border-radius: 6px;
    color: var(--text);
    background: var(--panel);
    flex-shrink: 0;
  }
  .message {
    line-height: 1.5;
    overflow-wrap: anywhere;
  }
  strong + .message {
    margin-top: 4px;
  }
  .danger {
    border-left-color: var(--danger);
  }
  .success {
    border-left-color: var(--success);
  }
  .warning {
    border-left-color: var(--warning, #d29922);
  }
</style>
