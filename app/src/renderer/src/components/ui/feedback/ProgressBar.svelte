<script lang="ts">
  let { label, value, max = 100 }: { label: string; value?: number; max?: number } = $props();
</script>

<progress
  aria-label={label}
  value={value === undefined ? undefined : Math.max(0, Math.min(value, max))}
  max={max > 0 ? max : 1}
></progress>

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
