<script lang="ts">
  import { Progress } from 'bits-ui';
  let { label, value, max = 100 }: { label: string; value?: number; max?: number } = $props();
  const clamped = $derived(value === undefined ? null : Math.max(0, Math.min(value, max)));
  const positiveMax = $derived(max > 0 ? max : 1);
</script>

<Progress.Root value={clamped} max={positiveMax} aria-label={label}>
  {#snippet child({ props })}
    <progress {...props} value={clamped ?? undefined} max={positiveMax}></progress>
  {/snippet}
</Progress.Root>

<style>
  progress {
    display: block;
    width: 100%;
    height: 8px;
    accent-color: var(--accent-secondary);
  }
  @media (prefers-reduced-motion: reduce) {
    progress {
      animation: none;
    }
  }
</style>
