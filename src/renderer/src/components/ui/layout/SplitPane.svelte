<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import ResizableDivider from '../../ResizableDivider.svelte';
  import { clampSize } from '../../../lib/resize/size';
  let {
    first,
    second,
    secondSize = $bindable(400),
    minFirst = 240,
    minSecond = 240,
    axis = 'x',
    label = 'Resize panels',
    oncommit
  }: {
    first: Snippet;
    second: Snippet;
    secondSize?: number;
    minFirst?: number;
    minSecond?: number;
    axis?: 'x' | 'y';
    label?: string;
    oncommit?: (size: number) => void;
  } = $props();
  let root: HTMLDivElement;
  let available = $state(1000);
  let draft = $state<number | null>(null);
  const bounds = $derived({ min: minSecond, max: Math.max(minSecond, available - minFirst - 1) });
  const size = $derived(clampSize(draft ?? secondSize, bounds));
  onMount(() => {
    const measure = (): void => {
      available = axis === 'x' ? root.clientWidth : root.clientHeight;
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(root);
    return () => observer.disconnect();
  });
</script>

<div bind:this={root} class="split" class:vertical={axis === 'y'}>
  <div class="first">{@render first()}</div>
  <ResizableDivider
    {axis}
    direction={-1}
    {bounds}
    value={size}
    {label}
    onresize={(next) => {
      draft = next;
    }}
    oncancel={() => {
      draft = null;
    }}
    oncommit={(next) => {
      draft = null;
      secondSize = next;
      oncommit?.(next);
    }}
  />
  <div
    class="second"
    style:width={axis === 'x' ? `${size}px` : undefined}
    style:height={axis === 'y' ? `${size}px` : undefined}
  >
    {@render second()}
  </div>
</div>

<style>
  .split {
    display: flex;
    min-height: 0;
    min-width: 0;
    height: 100%;
  }
  .vertical {
    flex-direction: column;
  }
  .first {
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }
  .second {
    flex: 0 0 auto;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }
</style>
