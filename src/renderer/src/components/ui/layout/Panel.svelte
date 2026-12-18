<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  let {
    heading,
    actions,
    children,
    attached = false,
    bodyPadding,
    class: className,
    ...attributes
  }: Omit<HTMLAttributes<HTMLElement>, 'children'> & {
    heading?: string;
    actions?: Snippet;
    children: Snippet;
    attached?: boolean;
    bodyPadding?: string;
  } = $props();
</script>

<section {...attributes} class={['ui-panel', { attached }, className]}>
  {#if heading || actions}<header>
      {#if heading}<h2>{heading}</h2>{/if}{@render actions?.()}
    </header>{/if}
  <div class="body" style:padding={bodyPadding}>{@render children()}</div>
</section>

<style>
  .ui-panel {
    min-width: 0;
    flex-shrink: 0;
    background: var(--panel);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 12px;
  }
  .attached {
    border-radius: 0;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--row-space);
    padding: var(--row-space) var(--section-space);
    min-height: calc(var(--control-height) + 2 * var(--row-space));
  }
  h2 {
    margin: 0;
    font-size: calc(12px * var(--text-scale, 1));
    font-weight: 650;
  }
  .body {
    padding: var(--section-space);
  }
  header + .body {
    padding-top: 0;
  }
</style>
