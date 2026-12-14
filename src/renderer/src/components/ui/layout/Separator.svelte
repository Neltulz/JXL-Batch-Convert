<script lang="ts">
  let {
    orientation = 'horizontal',
    decorative = false
  }: { orientation?: 'horizontal' | 'vertical'; decorative?: boolean } = $props();
</script>

{#if orientation === 'horizontal'}<hr aria-hidden={decorative || undefined} />{:else}<div
    class="vertical"
    role={decorative ? 'none' : 'separator'}
    aria-orientation={decorative ? undefined : 'vertical'}
    aria-hidden={decorative || undefined}
  ></div>{/if}

<style>
  hr {
    border: 0;
    border-top: 1px solid var(--border);
    margin: 8px 0;
  }
  .vertical {
    width: 1px;
    min-height: 20px;
    align-self: stretch;
    background: var(--border);
    margin: 0 8px;
  }
</style>
