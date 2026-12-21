<script lang="ts" generics="Row extends { key: string }">
  import { tick, untrack, type Snippet } from 'svelte';
  import { VirtualHeightIndex } from './files/virtual-range';

  let {
    rows,
    rowHeight,
    heightForRow,
    layoutVersion = 0,
    layoutAnchorKey,
    stickyGroupKey,
    resetKey,
    announcement,
    emptyMessage = 'Conversion results and encoder messages will appear here.',
    children
  }: {
    rows: Row[];
    rowHeight: number;
    heightForRow?: (row: Row) => number;
    layoutVersion?: number;
    layoutAnchorKey?: string;
    stickyGroupKey?: (row: Row) => string | undefined;
    resetKey: number;
    announcement?: string;
    emptyMessage?: string;
    children: Snippet<[Row]>;
  } = $props();

  const overscan = 6;
  let viewport = $state<HTMLDivElement>();
  let top = $state(0);
  let height = $state(360);
  let focusedKey = $state<string>();
  let following = true;
  let previous: { rows: Row[]; index: VirtualHeightIndex; resetKey: number; layoutVersion: number } | undefined;

  const heights = $derived.by(() => {
    const values = new Map<string, number>();
    if (heightForRow) for (const row of rows) values.set(row.key, heightForRow(row));
    return new VirtualHeightIndex(rows.map((row) => row.key), values, rowHeight, 0);
  });
  const rowIndices = $derived(new Map(rows.map((row, index) => [row.key, index])));
  const stickyHeader = $derived.by(() => {
    if (!rows.length || !stickyGroupKey) return undefined;
    const first = heights.range(top, 0, 0).start;
    const groupKey = stickyGroupKey(rows[first]);
    const index = groupKey === undefined ? undefined : rowIndices.get(groupKey);
    if (index === undefined || heights.offset(index) >= top) return undefined;
    return { key: groupKey, index };
  });

  const visible = $derived.by(() => {
    const { start, end } = heights.range(top, height, overscan);
    const items = rows.slice(start, end).map((row, offset) => ({ row, index: start + offset }));
    if (stickyHeader && !items.some(({ row }) => row.key === stickyHeader.key))
      items.push({ row: rows[stickyHeader.index], index: stickyHeader.index });
    if (focusedKey && !items.some(({ row }) => row.key === focusedKey)) {
      const index = rows.findIndex(({ key }) => key === focusedKey);
      if (index >= 0) {
        const item = { row: rows[index], index };
        if (index < start) items.unshift(item);
        else items.push(item);
      }
    }
    return items.sort((a, b) => a.index - b.index);
  });

  function scrollTo(value: number): void {
    if (!viewport) return;
    top = Math.max(0, Math.min(value, heights.offset(rows.length) - height));
    if (!viewport.closest('[hidden]')) viewport.scrollTop = top;
  }

  function onscroll(event: Event & { currentTarget: HTMLDivElement }): void {
    if (event.currentTarget.closest('[hidden]')) return;
    top = event.currentTarget.scrollTop;
    following = heights.offset(rows.length) - height - top <= rowHeight;
  }

  $effect(() => {
    const element = viewport;
    if (!element) return;
    const resize = () => {
      if (element.closest('[hidden]')) return;
      height = element.clientHeight || 360;
      scrollTo(following ? Infinity : top);
    };
    untrack(resize);
    const observer = new ResizeObserver(resize);
    observer.observe(element);
    return () => observer.disconnect();
  });

  $effect(() => {
    const next = { rows, index: heights, resetKey, layoutVersion };
    if (!viewport) return;
    untrack(() => {
      if (previous?.resetKey !== resetKey) following = true;
      if (!previous || (following && previous.layoutVersion === layoutVersion)) scrollTo(Infinity);
      else {
        const index = previous.index.range(top, 0, 0).start;
        const anchor = previous.rows[index]?.key;
        const nextIndex = anchor === undefined ? -1 : rows.findIndex(({ key }) => key === anchor);
        if (nextIndex >= 0) {
          const previousTop = previous.index.offset(index);
          const previousHeight = previous.index.offset(index + 1) - previousTop;
          const nextTop = heights.offset(nextIndex);
          const nextHeight = heights.offset(nextIndex + 1) - nextTop;
          scrollTo(nextTop + (previousHeight ? (top - previousTop) / previousHeight * nextHeight : 0));
        }
        else if (previous.layoutVersion !== layoutVersion && layoutAnchorKey && rowIndices.has(layoutAnchorKey))
          scrollTo(heights.offset(rowIndices.get(layoutAnchorKey)!));
        else scrollTo(top);
      }
      if (previous && previous.layoutVersion !== layoutVersion)
        following = heights.offset(rows.length) - height - top <= rowHeight;
      previous = next;
    });
  });

  function onfocusin(event: FocusEvent): void {
    focusedKey = (event.target as HTMLElement).closest('li')?.dataset.key;
  }

  function onfocusout(event: FocusEvent): void {
    if (!viewport?.contains(event.relatedTarget as Node | null)) focusedKey = undefined;
  }

  function focusables(row: HTMLElement): HTMLElement[] {
    return [...row.querySelectorAll<HTMLElement>('button:not(:disabled), [tabindex="0"]')];
  }

  async function onkeydown(event: KeyboardEvent): Promise<void> {
    if (event.key !== 'Tab' || !(event.target instanceof HTMLElement)) return;
    const row = event.target.closest<HTMLElement>('li[data-key]');
    if (!row || !viewport) return;
    const controls = focusables(row);
    const backward = event.shiftKey;
    if (event.target !== (backward ? controls[0] : controls.at(-1))) return;
    const index = Number(row.getAttribute('aria-posinset')) - 1 + (backward ? -1 : 1);
    if (index < 0 || index >= rows.length) return;
    const selector = `li[aria-posinset="${index + 1}"]`;
    if (viewport.querySelector(selector)) return;
    event.preventDefault();
    scrollTo(heights.offset(index));
    following = heights.offset(rows.length) - height - top <= rowHeight;
    await tick();
    const next = viewport.querySelector<HTMLElement>(selector);
    const nextControls = next ? focusables(next) : [];
    (backward ? nextControls.at(-1) : nextControls[0])?.focus();
  }
</script>

<!-- The focusable scrollport supports native scrolling. Keyboard handling bridges Tab between virtualized rows. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions, a11y_no_noninteractive_tabindex -->
<div
  class="entries"
  bind:this={viewport}
  role="log"
  aria-label="Conversion activity"
  aria-live="off"
  tabindex="0"
  {onscroll}
  {onfocusin}
  {onfocusout}
  {onkeydown}
>
  <span class="announcement" aria-live="polite">{announcement ?? ''}</span>
  {#if rows.length}
    <ul role="list" style:height={`${heights.offset(rows.length)}px`}>
      {#each visible as { row, index } (row.key)}
        <li
          data-key={row.key}
          class:sticky={stickyHeader?.key === row.key}
          aria-posinset={index + 1}
          aria-setsize={rows.length}
          style:top={`${stickyHeader?.key === row.key ? Math.max(heights.offset(index), top) : heights.offset(index)}px`}
          style:height={`${heights.offset(index + 1) - heights.offset(index)}px`}
        >
          {@render children(row)}
        </li>
      {/each}
    </ul>
  {:else}
    <p class="hint">{emptyMessage}</p>
  {/if}
</div>

<style>
  .entries {
    flex: 1 1 auto;
    min-height: 96px;
    overflow: auto;
    overflow-anchor: none;
    scrollbar-gutter: stable;
  }
  .entries:focus-visible {
    outline: 1px solid var(--accent);
    outline-offset: -1px;
  }
  ul {
    position: relative;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    position: absolute;
    inset-inline: 0;
  }
  li.sticky { z-index: 2; background: var(--panel); }
  .announcement {
    position: absolute;
    clip-path: inset(50%);
    width: 1px;
    height: 1px;
    overflow: hidden;
    white-space: nowrap;
  }
  .hint { font-size: inherit; padding-inline: 10px; }
</style>
