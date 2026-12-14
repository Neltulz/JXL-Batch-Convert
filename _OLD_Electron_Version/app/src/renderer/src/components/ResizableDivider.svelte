<script lang="ts">
  import { resizable } from '../lib/resize/resizable';
  import type { SizeBounds } from '../lib/resize/size';
  import { noLagTooltip } from './ui/overlays/no-lag-tooltip';
  let {
    label,
    value,
    bounds,
    axis = 'x',
    direction = 1,
    onresize,
    oncommit,
    oncancel
  }: {
    label: string;
    value: number;
    bounds: SizeBounds;
    axis?: 'x' | 'y';
    direction?: 1 | -1;
    onresize: (size: number) => void;
    oncommit: (size: number) => void;
    oncancel?: () => void;
  } = $props();
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex (Focusable separators implement the WAI-ARIA window splitter pattern.) -->
<div
  role="separator"
  aria-label={label}
  aria-orientation={axis === 'x' ? 'vertical' : 'horizontal'}
  aria-valuemin={bounds.min}
  aria-valuemax={bounds.max}
  aria-valuenow={value}
  tabindex="0"
  class="divider"
  class:horizontal={axis === 'y'}
  use:noLagTooltip={'Drag to resize. Arrow keys resize; Shift increases the step.'}
  use:resizable={{
    axis,
    direction,
    value: () => value,
    bounds: () => bounds,
    onresize,
    oncommit,
    oncancel
  }}
></div>

<style>
  .divider {
    position: relative;
    flex: 0 0 1px;
    width: 1px;
    cursor: col-resize;
    background: var(--border);
    touch-action: none;
    z-index: 5;
  }
  .divider::before {
    content: '';
    position: absolute;
    inset: 0 -5px;
    cursor: inherit;
  }
  .divider:hover,
  .divider:focus-visible,
  .divider:global(.resizing) {
    background: var(--accent-secondary);
    outline: none;
  }
  .divider.horizontal {
    width: auto;
    height: 1px;
    cursor: row-resize;
  }
  .divider.horizontal::before {
    inset: -5px 0;
  }
</style>
