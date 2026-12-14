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
    gap: 12px;
    padding: 14px 18px;
    min-height: 60px;
  }
  h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 650;
  }
  .body {
    padding: 16px 18px;
  }
  header + .body {
    padding-top: 0;
  }
</style>
