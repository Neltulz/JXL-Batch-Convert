<script lang="ts">
  import type { Snippet } from 'svelte';
  let { children, quiet = false }: { children: Snippet; quiet?: boolean } = $props();
</script>

<div class="input-frame" class:quiet>{@render children()}</div>

<style>
  .input-frame {
    display: flex;
    align-items: center;
    min-width: 0;
    width: 100%;
    min-height: var(--control-height);
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--bg);
    overflow: hidden;
    transition:
      border-color 120ms,
      background-color 120ms,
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
  .input-frame.quiet:not(:hover):not(:focus-within):not(:has(:global(input:user-invalid))):not(
      :has(:global(.number-actions:popover-open:not([data-closing='true'])))
    ) {
    border-color: transparent;
    background: transparent;
  }
  .input-frame.quiet {
    position: relative;
    overflow: visible;
    transition-duration: 150ms;
    transition-timing-function: ease;
  }
  .input-frame.quiet:global([data-instant-dismiss='true']) {
    transition: none;
  }
  .input-frame.quiet :global(.number-actions) {
    display: none;
    position: fixed;
    inset: auto;
    width: max-content;
    margin: 0;
    padding: 0;
    color: var(--text);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 8px;
    overflow: visible;
    opacity: 1;
    transition: opacity 150ms ease;
  }
  .input-frame.quiet :global(.number-actions[data-closing='true']) {
    opacity: 0;
  }
  .input-frame.quiet :global(.number-actions:popover-open) {
    display: flex;
  }
  .input-frame.quiet :global(.number-actions)::before {
    content: '';
    position: absolute;
    width: 8px;
    height: 8px;
    left: -5px;
    top: calc(var(--flyout-arrow-y) - 4px);
    background: var(--bg);
    border-left: 1px solid var(--border);
    border-bottom: 1px solid var(--border);
    transform: rotate(45deg);
    pointer-events: none;
  }
  .input-frame.quiet :global(.number-actions > .input-actions),
  .input-frame.quiet :global(.number-actions > .stepper) {
    position: relative;
    z-index: 1;
  }
  .input-frame.quiet:global([data-number-flyout-side='bottom']) :global(.number-actions)::before {
    left: calc(var(--flyout-arrow-x) - 4px);
    top: -5px;
    transform: rotate(135deg);
  }
  .input-frame.quiet:global([data-number-flyout-side='left']) :global(.number-actions)::before {
    left: auto;
    right: -5px;
    transform: rotate(225deg);
  }
  .input-frame.quiet:global([data-number-flyout-side='top']) :global(.number-actions)::before {
    left: calc(var(--flyout-arrow-x) - 4px);
    top: auto;
    bottom: -5px;
    transform: rotate(-45deg);
  }
  .input-frame.quiet::after {
    content: '';
    position: absolute;
    inset: 0 auto 0 100%;
    width: 8px;
  }
  .input-frame.quiet:global([data-number-flyout-side='bottom'])::after {
    inset: 100% 0 auto;
    width: auto;
    height: 8px;
  }
  .input-frame.quiet:global([data-number-flyout-side='left'])::after {
    inset: 0 100% 0 auto;
  }
  .input-frame.quiet:global([data-number-flyout-side='top'])::after {
    inset: auto 0 100%;
    width: auto;
    height: 8px;
  }
  .input-frame.quiet :global(.input-actions button) {
    border-radius: 50%;
  }
  .input-frame :global(input) {
    min-width: 0;
    width: 100%;
    flex: 1;
    min-height: calc(var(--control-height) - 2px);
    padding: var(--control-padding-y) var(--control-padding-x);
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
  /* Align the visible numeral, whose font metrics sit below the line-box center. */
  .input-frame.quiet :global(input) {
    transform: translateY(-2px);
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
    .input-frame,
    .input-frame.quiet :global(.number-actions) {
      transition: none;
    }
  }
</style>
