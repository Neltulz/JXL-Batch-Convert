<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  let {
    value,
    min = 0,
    max = 100,
    color = 'var(--accent-secondary)',
    ...attributes
  }: Omit<HTMLInputAttributes, 'type' | 'value' | 'min' | 'max'> & {
    value: number;
    min?: number;
    max?: number;
    color?: string;
  } = $props();
  const progress = $derived(
    max > min ? Math.max(0, Math.min(100, ((value - min) / (max - min)) * 100)) : 0
  );
</script>

<input
  {...attributes}
  type="range"
  {min}
  {max}
  {value}
  style:--slider-progress={`${Number(progress.toFixed(3))}%`}
  style:--quality-color={color}
/>

<style>
  input[type='range'] {
    -webkit-appearance: none;
    appearance: none;
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
    height: 16px;
    margin: 0;
    padding: 0;
    border: 0;
    background-color: transparent;
    background-image: linear-gradient(
      to right,
      var(--quality-color) var(--slider-progress),
      var(--border) var(--slider-progress)
    );
    background-size: calc(100% - 16px) 6px;
    background-position: center;
    background-repeat: no-repeat;
    cursor: pointer;
  }
  input[type='range']::-webkit-slider-runnable-track {
    height: 16px;
    border: 0;
    background: transparent;
  }
  input[type='range']::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: 16px;
    height: 16px;
    border: 0;
    border-radius: 50%;
    background: var(--quality-color);
  }
  input:disabled {
    opacity: 0.5;
    cursor: default;
  }
  input:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
</style>
