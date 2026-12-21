<script lang="ts">
  import { hideTooltip, noLagTooltip, showTooltip, type TooltipContent } from './no-lag-tooltip';
  let {
    text,
    label,
    icon = 'info'
  }: { text: TooltipContent; label: string; icon?: 'info' | 'star' | 'warning' } = $props();
  let trigger: HTMLSpanElement;
</script>

<span
  bind:this={trigger}
  class="info"
  class:star={icon === 'star'}
  class:warning={icon === 'warning'}
  role="button"
  tabindex="0"
  aria-label={label}
  use:noLagTooltip={text}
  onkeydown={(event) => {
    if (event.key === 'Escape') hideTooltip(trigger, true);
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      showTooltip(trigger, text);
    }
  }}
  onclick={() => showTooltip(trigger, text)}
>
  {icon === 'star' ? '★' : icon === 'warning' ? '⚠' : 'i'}
</span>

<style>
  .info {
    display: inline-grid;
    place-items: center;
    width: 16px;
    height: 16px;
    border: 1px solid var(--muted);
    border-radius: 50%;
    color: var(--muted);
    font: 600 11px/1 sans-serif;
    cursor: help;
    flex-shrink: 0;
  }
  .info:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .star {
    width: 13px;
    height: 13px;
    border: 0;
    background: transparent;
    color: var(--accent-secondary);
    font-size: 11px;
    text-shadow: 0 1px 3px #000b;
  }
  .warning {
    width: 13px;
    height: 13px;
    border: 0;
    background: transparent;
    color: #e6ad3c;
    font-size: 11px;
    text-shadow: 0 1px 3px #000b;
  }
  :global(.no-lag-tooltip-surface) {
    position: fixed;
    inset: 0 auto auto 0;
    margin: 0;
    box-sizing: border-box;
    max-width: min(360px, calc(100vw - 16px));
    max-height: calc(100vh - 16px);
    overflow: auto;
    scrollbar-gutter: stable both-edges;
    padding: 9px 11px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel);
    color: var(--text);
    font:
      calc(12px * var(--text-scale, 1))/1.5 system-ui,
      sans-serif;
    box-shadow: 0 6px 20px #0005;
    pointer-events: none;
    opacity: 0;
    transition: opacity 120ms ease;
  }
  :global(.no-lag-tooltip-surface[data-visible='true']) {
    opacity: 1;
  }
  :global(.no-lag-tooltip-surface:has(.no-lag-tooltip-image)) {
    max-width: min(560px, calc(100vw - 16px));
  }
  :global(.no-lag-tooltip-layout:has(.no-lag-tooltip-image)) {
    display: grid;
    grid-template-columns: 144px minmax(0, 1fr);
    align-items: start;
    gap: 14px;
  }
  :global(.no-lag-tooltip-information) {
    min-width: 0;
  }
  :global(.no-lag-tooltip-image) {
    width: 144px;
    height: 144px;
    object-fit: contain;
    border: 1px solid var(--border);
    border-radius: 5px;
    background-color: color-mix(in srgb, var(--text) 22%, var(--bg));
    background-image: conic-gradient(
      color-mix(in srgb, var(--text) 38%, var(--bg)) 25%,
      transparent 0 50%,
      color-mix(in srgb, var(--text) 38%, var(--bg)) 0 75%,
      transparent 0
    );
    background-size: 12px 12px;
  }
  @media (max-width: 480px) {
    :global(.no-lag-tooltip-layout:has(.no-lag-tooltip-image)) {
      grid-template-columns: 1fr;
      gap: 9px;
    }
    :global(.no-lag-tooltip-image) {
      width: 128px;
      height: 96px;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    :global(.no-lag-tooltip-surface) {
      transition: none;
    }
  }
  :global(.no-lag-tooltip-heading) {
    display: block;
    color: var(--text);
    font-size: calc(12px * var(--text-scale, 1));
    margin-bottom: 4px;
    overflow-wrap: anywhere;
  }
  :global(.no-lag-tooltip-rows) {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 4px 18px;
    margin: 9px 0 0;
    padding-top: 8px;
    border-top: 1px solid var(--border);
  }
  :global(.no-lag-tooltip-rows dt) {
    color: var(--muted);
  }
  :global(.no-lag-tooltip-rows dd) {
    margin: 0;
    text-align: right;
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }
  :global(.no-lag-tooltip-body) {
    overflow-wrap: anywhere;
  }
  :global(.no-lag-tooltip-surface:has(.no-lag-tooltip-rows) .no-lag-tooltip-body) {
    color: var(--muted);
  }
  :global(.no-lag-tooltip-surface:has(.no-lag-tooltip-rows) .no-lag-tooltip-footer) {
    font-weight: 400;
    overflow-wrap: anywhere;
  }
  :global(.no-lag-tooltip-footer) {
    margin-top: 8px;
    padding-top: 7px;
    border-top: 1px solid var(--border);
    color: var(--muted);
    font-size: calc(11px * var(--text-scale, 1));
    font-weight: 600;
  }
  :global(.no-lag-tooltip-footer.positive) {
    color: color-mix(in srgb, var(--text) 60%, #168b4e);
  }
  :global(.no-lag-tooltip-footer.warning) {
    color: color-mix(in srgb, var(--text) 60%, #b67600);
  }
</style>
