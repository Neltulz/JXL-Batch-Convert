<script lang="ts">
  let {
    disabled,
    canIncrease,
    canDecrease,
    onstep
  }: {
    disabled?: boolean;
    canIncrease: boolean;
    canDecrease: boolean;
    onstep: (direction: number) => void;
  } = $props();
</script>

<span class="stepper">
  <button
    type="button"
    aria-label="Increase value"
    title="Increase value"
    disabled={disabled || !canIncrease}
    onclick={() => onstep(1)}
  >
    <svg viewBox="0 0 12 8" aria-hidden="true"><path d="m2 6 4-4 4 4" /></svg>
  </button>
  <button
    type="button"
    aria-label="Decrease value"
    title="Decrease value"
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
    min-height: 17px;
    padding: 0;
    border: 0;
    border-radius: 0;
    color: var(--muted);
    background: var(--panel);
  }
  button + button {
    border-top: 1px solid var(--border);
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
