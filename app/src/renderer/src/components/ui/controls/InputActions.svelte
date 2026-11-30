<script lang="ts">
  import IconButton from './IconButton.svelte';
  let {
    disabled,
    empty,
    unchanged,
    resetLabel,
    onclear,
    onreset
  }: {
    disabled?: boolean;
    empty: boolean;
    unchanged: boolean;
    resetLabel: string;
    onclear?: () => void;
    onreset?: () => void;
  } = $props();
</script>

<span class="input-actions">
  {#if onclear}<IconButton
      label="Clear value"
      title="Clear value"
      size="sm"
      disabled={disabled || empty}
      onclick={onclear}
    >
      <svg viewBox="0 0 16 16"><path d="m4 4 8 8m0-8-8 8" /></svg>
    </IconButton>{/if}
  {#if onreset}<IconButton
      label="Reset to default"
      title={resetLabel}
      size="sm"
      disabled={disabled || unchanged}
      onclick={onreset}
    >
      <svg viewBox="0 0 16 16"><path d="M3 6a5 5 0 1 1 0 4M3 2v4h4" /></svg>
    </IconButton>{/if}
</span>

<style>
  .input-actions {
    display: inline-flex;
    align-items: center;
    flex-shrink: 0;
    gap: 1px;
    padding: 0 3px;
  }
  .input-actions :global(button) {
    border: 0;
    color: var(--muted);
  }
  .input-actions :global(button:hover:enabled) {
    color: var(--text);
  }
  svg {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
