<script lang="ts">
  import { noLagTooltip } from '../overlays/no-lag-tooltip';
  let {
    disabled,
    quiet = false,
    canIncrease,
    canDecrease,
    onstep
  }: {
    disabled?: boolean;
    quiet?: boolean;
    canIncrease: boolean;
    canDecrease: boolean;
    onstep: (direction: number) => void;
  } = $props();
</script>

<span class="stepper" class:quiet>
  <button
    type="button"
    aria-label="Increase value"
    use:noLagTooltip={'Increase value'}
    disabled={disabled || !canIncrease}
    onclick={() => onstep(1)}
  >
    <svg viewBox="0 0 12 8" aria-hidden="true"><path d="m2 6 4-4 4 4" /></svg>
  </button>
  <button
    type="button"
    aria-label="Decrease value"
    use:noLagTooltip={'Decrease value'}
    disabled={disabled || !canDecrease}
    onclick={() => onstep(-1)}
  >
    <svg viewBox="0 0 12 8" aria-hidden="true"><path d="m2 2 4 4 4-4" /></svg>
  </button>
</span>

<style>
  .stepper {
    display: grid;
    flex-shrink: 0;
    align-self: stretch;
    width: 25px;
    border-left: 1px solid var(--border);
  }
  button {
    display: grid;
    place-items: center;
    min-height: calc((var(--control-height) - 2px) / 2);
    padding: 0;
    border: 0;
    border-radius: 0;
    color: var(--muted);
    background: var(--panel);
  }
  button + button {
    border-top: 1px solid var(--border);
  }
  .stepper.quiet {
    border-radius: 0 7px 7px 0;
    overflow: hidden;
  }
  .stepper.quiet button:first-child {
    border-top-right-radius: 7px;
  }
  .stepper.quiet button:last-child {
    border-bottom-right-radius: 7px;
  }
  button:hover:enabled {
    color: var(--accent-secondary);
    background: var(--control-hover);
  }
  button:focus-visible {
    outline-offset: -2px;
  }
  svg {
    width: 11px;
    height: 7px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
