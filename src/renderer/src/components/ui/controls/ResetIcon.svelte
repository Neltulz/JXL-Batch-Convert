<script lang="ts">
  import { noLagTooltip } from '../overlays/no-lag-tooltip';
  let {
    label,
    disabled = false,
    visible = true,
    onreset
  }: {
    label: string;
    disabled?: boolean;
    visible?: boolean;
    onreset?: () => void;
  } = $props();
</script>

<span class="reset-slot">
    <button
      type="button"
      class="reset-icon"
      class:hidden={!visible || !onreset}
      aria-label={`Reset ${label} to default`}
      aria-hidden={!visible || !onreset}
      tabindex={visible && onreset ? undefined : -1}
      disabled={disabled || !visible || !onreset}
      onclick={onreset}
      use:noLagTooltip={`Reset ${label} to default`}
    >
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M6 3 2.5 6.5 6 10M3 6.5h7a3.5 3.5 0 0 1 0 7H8" />
      </svg>
    </button>
</span>

<style>
  .reset-slot {
    display: inline-grid;
    place-items: center;
    flex: 0 0 18px;
    width: 18px;
    height: 18px;
  }
  .reset-icon {
    display: inline-grid;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--muted);
    cursor: pointer;
    transition: opacity 150ms ease;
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
  .reset-icon.hidden {
    opacity: 0;
    pointer-events: none;
  }
  @media (prefers-reduced-motion: reduce) {
    .reset-icon {
      transition: none;
    }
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
