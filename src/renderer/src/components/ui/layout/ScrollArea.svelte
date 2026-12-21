<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  let {
    label,
    children,
    maxHeight,
    class: className,
    ...attributes
  }: Omit<HTMLAttributes<HTMLDivElement>, 'children'> & {
    label: string;
    children: Snippet;
    maxHeight?: string;
  } = $props();
</script>

<div
  {...attributes}
  role="region"
  aria-label={label}
  class={['scroll-area', className]}
  style:max-height={maxHeight}
>
  {@render children()}
</div>

<style>
  .scroll-area {
    min-width: 0;
    min-height: 0;
    overflow: auto;
    overscroll-behavior: contain;
    scrollbar-gutter: stable both-edges;
  }
</style>
