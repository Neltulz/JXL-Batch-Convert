<script lang="ts">
  import { noLagTooltip } from '../overlays/no-lag-tooltip';
  let {
    label,
    disabled = false,
    onreset
  }: {
    label: string;
    disabled?: boolean;
    onreset: () => void;
  } = $props();
</script>

<button
  type="button"
  class="reset-icon"
  aria-label={`Reset ${label} to default`}
  {disabled}
  onclick={onreset}
  use:noLagTooltip={`Reset ${label} to default`}
>
  <svg viewBox="0 0 16 16" aria-hidden="true">
    <path d="M6 3 2.5 6.5 6 10M3 6.5h7a3.5 3.5 0 0 1 0 7H8" />
  </svg>
</button>

<style>
  .reset-icon {
    display: inline-grid;
    place-items: center;
    flex: 0 0 18px;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--muted);
    cursor: pointer;
  }
  .reset-icon:hover:enabled {
    background: var(--control-hover);
    color: var(--text);
  }
  .reset-icon:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .reset-icon:disabled {
    opacity: 0.45;
    cursor: default;
  }
  svg {
    width: 15px;
    height: 15px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
