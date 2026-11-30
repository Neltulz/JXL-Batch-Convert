<script lang="ts">
  import type { Snippet } from 'svelte';
  let { children }: { children: Snippet } = $props();
</script>

<div class="input-frame">{@render children()}</div>

<style>
  .input-frame {
    display: flex;
    align-items: center;
    min-width: 0;
    width: 100%;
    min-height: 36px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--bg);
    overflow: hidden;
    transition:
      border-color 120ms,
      box-shadow 120ms;
  }
  .input-frame:hover {
    border-color: var(--muted);
  }
  .input-frame:focus-within {
    border-color: var(--accent-secondary);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent-secondary) 16%, transparent);
  }
  .input-frame:has(:global(input:user-invalid)) {
    border-color: var(--danger);
  }
  .input-frame:has(:global(input:disabled)) {
    opacity: 0.5;
  }
  .input-frame :global(input) {
    min-width: 0;
    width: 100%;
    flex: 1;
    min-height: 34px;
    padding: 7px 11px;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--text);
    font: inherit;
    outline: none;
    box-shadow: none;
  }
  .input-frame :global(input:disabled) {
    opacity: 1;
  }
  .input-frame :global(input[type='number']) {
    appearance: textfield;
    -moz-appearance: textfield;
  }
  .input-frame :global(input::-webkit-inner-spin-button),
  .input-frame :global(input::-webkit-outer-spin-button) {
    appearance: none;
    margin: 0;
  }
  .input-frame :global(input[type='search']::-webkit-search-cancel-button) {
    appearance: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .input-frame {
      transition: none;
    }
  }
</style>
