<script lang="ts">
  let { label = 'Loading', size = 16 }: { label?: string; size?: number } = $props();
</script>

<span
  class="spinner"
  role="status"
  aria-label={label}
  style:width={`${size}px`}
  style:height={`${size}px`}
></span>

<style>
  .spinner {
    display: inline-block;
    flex-shrink: 0;
    border: 2px solid var(--border);
    border-top-color: currentColor;
    border-radius: 50%;
    animation: spin 0.75s linear infinite;
    vertical-align: middle;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spinner {
      animation: none;
      border-style: dotted;
    }
  }
</style>
