<script lang="ts">
  import { onDestroy, tick, type ComponentProps } from 'svelte';
  import { DragDropProvider, DragOverlay, PointerSensor, KeyboardSensor } from '@dnd-kit/svelte';
  import { move } from '@dnd-kit/helpers';
  import type { AppController } from '../../lib/controller.svelte';
  import type { InputFile, ThumbnailPreview } from '../../../../shared/types';
  import FileQueueCard from './FileQueueCard.svelte';
  import GroupDragPreview from './GroupDragPreview.svelte';
  import { VirtualHeightIndex } from './virtual-range';
  import { createGroupDragPlan, moveGroupToTarget, type GroupDragPlan } from './queue-group-reorder';
  import { animateDragCollection } from './animate-drag-collection';
  import { dragPreviewOffset } from './drag-preview-position';

  let { model, scrollContainer, onremove, above = $bindable(0), below = $bindable(0) }: { model: AppController; scrollContainer?: HTMLDivElement; onremove: (id: string) => void; above?: number; below?: number } =
    $props();
  let list = $state<HTMLUListElement>();
  let viewportTop = $state(0);
  let viewportHeight = $state(600);
  let revision = $state(0);
  let layoutRevision = $state(0);
  let lastWidth = 0;
  const heights = new Map<string, number>();
  // Virtualized cards are destroyed while scrolling; keep a bounded preview
  // cache at the queue level so remounting a card does not decode it again.
  const previews = new Map<string, ThumbnailPreview>();
  const previewKey = (file: InputFile): string => JSON.stringify([file.id, file.path, file.size, file.sourceTimes?.modifiedNs]);
  const fileIndex = $derived.by(() => new Map(model.files.map((file, index) => [file.id, index])));
  const selectedIds = $derived(new Set(model.selectedIds.length ? model.selectedIds : model.selectedId ? [model.selectedId] : []));
  function cachedPreview(file: InputFile): ThumbnailPreview | undefined {
    const key = previewKey(file);
    const preview = previews.get(key);
    if (preview) {
      previews.delete(key);
      previews.set(key, preview);
    }
    return preview;
  }
  function rememberPreview(file: InputFile, preview: ThumbnailPreview): void {
    const key = previewKey(file);
    const index = fileIndex.get(file.id);
    if (index === undefined || previewKey(model.files[index]) !== key) return;
    previews.delete(key);
    previews.set(key, preview);
    if (previews.size > 256) previews.delete(previews.keys().next().value!);
  }
  $effect(() => {
    const indices = fileIndex;
    for (const key of previews.keys()) {
      const [id] = JSON.parse(key) as [string];
      const index = indices.get(id);
      if (index === undefined || previewKey(model.files[index]) !== key) previews.delete(key);
    }
  });
  const gap = 6;
  const heightIndex = $derived.by(() => {
    layoutRevision;
    return new VirtualHeightIndex(
      model.files.map((file) => file.id),
      heights,
      88,
      gap
    );
  });
  const range = $derived.by(() => {
    revision;
    return heightIndex.range(viewportTop, viewportHeight, 4);
  });
  $effect(() => {
    revision;
    const counts = heightIndex.hiddenCounts(viewportTop, viewportHeight);
    above = counts.above;
    below = counts.below;
  });
  let focusedId = $state<string | null>(null);
  const sensors = [PointerSensor, KeyboardSensor];
  type DragProps = ComponentProps<typeof DragDropProvider>;
  let dragSnapshot: InputFile[] | null = null;
  let dragging = false;
  let draggingIds = $state<string[]>([]);
  let dragSource = '';
  let groupPlan: GroupDragPlan<InputFile> | null = null;
  let dropTarget = $state<{ id: string; side: 'before' | 'after' } | null>(null);
  let dragPreview = $state<{ id: string; name: string; format: string; thumbnail?: string }[]>([]);
  let dragPreviewTotal = $state(0);
  let previewOffset = $state({ x: 0, y: 0 });
  let collectionAnimation: ReturnType<typeof animateDragCollection> | undefined;
  onDestroy(() => collectionAnimation?.stop());
  const draggingSet = $derived(new Set(draggingIds));
  const onDragStart: NonNullable<DragProps['onDragStart']> = ({ operation }) => {
    dragging = true;
    dragSnapshot = model.files.slice();
    dragSource = String(operation.source?.id ?? '');
    draggingIds = selectedIds.has(dragSource) ? [...selectedIds] : [dragSource];
    groupPlan = createGroupDragPlan(dragSnapshot, dragSource, selectedIds);
    const sourceElement = operation.source?.element;
    const activator = operation.activatorEvent;
    previewOffset = sourceElement
      ? dragPreviewOffset(sourceElement.getBoundingClientRect(), activator && 'clientX' in activator ? operation.position.current : null, operation.transform)
      : { x: 0, y: 0 };
    const previewGroup = groupPlan?.group ?? dragSnapshot.filter((file) => file.id === dragSource);
    dragPreviewTotal = previewGroup.length;
    // Never start thumbnail decodes or render thousands of nodes during a drag.
    // Prefer visible selected rows so their collection animation has a tile to reach.
    const visible = new Set([dragSource]);
    for (const card of list?.querySelectorAll<HTMLElement>('.file-card') ?? []) {
      const file = dragSnapshot[Number(card.getAttribute('aria-posinset')) - 1];
      if (file && groupPlan?.selected.has(file.id)) visible.add(file.id);
    }
    const previewIds = new Set(previewGroup.filter((file) => visible.has(file.id)).slice(0, 24).map((file) => file.id));
    for (const file of previewGroup) {
      if (previewIds.size >= 24) break;
      previewIds.add(file.id);
    }
    dragPreview = previewGroup.filter((file) => previewIds.has(file.id)).map((file) => ({
      id: file.id,
      name: file.name,
      format: file.extension.replace(/^\./, '').toUpperCase(),
      thumbnail: previews.get(previewKey(file))?.dataUrl
    }));
    collectionAnimation?.stop();
    collectionAnimation = groupPlan && list
      ? animateDragCollection(list, dragSource, dragSnapshot, dragPreview.map((file) => file.id), previewOffset)
      : undefined;
    collectionAnimation?.move(operation.transform.x, operation.transform.y);
    dropTarget = null;
    focusedId = dragSource;
  };
  const onDragMove: NonNullable<DragProps['onDragMove']> = ({ operation }) => {
    collectionAnimation?.move(operation.transform.x, operation.transform.y);
  };
  const onDragOver: NonNullable<DragProps['onDragOver']> = (event) => {
    if (groupPlan) event.preventDefault();
    if (!model.running && !model.savedForLaterBusy) {
      if (groupPlan) {
        // The sortable plugin must not independently move one mounted row.
        const id = String(event.operation.target?.id ?? '');
        const placement = groupPlan.targetToGap.get(id);
        if (placement) {
          if (dropTarget?.id !== id) dropTarget = { id, side: placement.side };
        } else if (!id || id === dragSource) dropTarget = null;
      } else {
        model.files = move(model.files, event);
      }
    }
  };
  const onDragEnd: NonNullable<DragProps['onDragEnd']> = (event) => {
    if (groupPlan && !event.canceled && event.operation.target && dropTarget && !model.running && !model.savedForLaterBusy &&
        model.files.length === groupPlan.original.length && model.files.every((file, i) => file.id === groupPlan!.original[i].id)) {
      const result = moveGroupToTarget(groupPlan, dropTarget.id);
      if (result && result.files.some((file, i) => file.id !== model.files[i].id)) {
        // Keep any metadata updates received during the drag.
        const current = new Map(model.files.map((file) => [file.id, file]));
        model.files = result.files.map((file) => current.get(file.id)!);
      }
    } else if (!groupPlan && event.canceled && dragSnapshot) model.files = dragSnapshot;
    dragSnapshot = null;
    dragging = false;
    draggingIds = [];
    dragSource = '';
    groupPlan = null;
    dropTarget = null;
    collectionAnimation?.stop();
    collectionAnimation = undefined;
    dragPreview = [];
    dragPreviewTotal = 0;
    focusedId = null;
  };
  type Row =
    | { kind: 'spacer'; key: string; height: number }
    | { kind: 'file'; key: string; index: number; file: InputFile };
  const rows = $derived.by(() => {
    const focused = focusedId ? (fileIndex.get(focusedId) ?? -1) : -1;
    const indices: number[] = [];
    if (focused >= 0 && focused < range.start) indices.push(focused);
    for (let i = range.start; i < range.end; i++) indices.push(i);
    if (focused >= range.end) indices.push(focused);
    const result: Row[] = [];
    let cursor = 0;
    for (const index of indices) {
      const offset = heightIndex.offset(index);
      if (offset > cursor)
        result.push({ kind: 'spacer', key: `gap-${index}`, height: offset - cursor });
      result.push({
        kind: 'file',
        key: `file-${model.files[index].id}`,
        index,
        file: model.files[index]
      });
      cursor = heightIndex.offset(index + 1);
    }
    const remaining = heightIndex.offset(model.files.length) - cursor;
    if (remaining > 0) result.push({ kind: 'spacer', key: 'gap-end', height: remaining });
    return result;
  });
  function onfocusin(event: FocusEvent): void {
    const card = (event.target as HTMLElement).closest<HTMLElement>('.file-card');
    const index = Number(card?.getAttribute('aria-posinset')) - 1;
    if (index >= 0 && index < model.files.length) focusedId = model.files[index].id;
  }
  function onfocusout(): void {
    queueMicrotask(() => {
      if (!dragging && !list?.contains(document.activeElement)) focusedId = null;
    });
  }

  function listTop(): number {
    if (!scrollContainer || !list) return 0;
    return (
      scrollContainer.scrollTop +
      list.getBoundingClientRect().top -
      scrollContainer.getBoundingClientRect().top
    );
  }
  function refresh(): void {
    if (!scrollContainer || !list) return;
    const width = scrollContainer.clientWidth;
    if (width && lastWidth && width !== lastWidth) {
      heights.clear();
      layoutRevision++;
    }
    if (width) lastWidth = width;
    viewportTop = Math.max(0, scrollContainer.scrollTop - listTop());
    viewportHeight = scrollContainer.clientHeight || 600;
  }
  function observeRow(id: string, node: HTMLLIElement): () => void {
    const update = (): void => {
      const height = node.getBoundingClientRect().height;
      if (height > 0 && Math.abs((heights.get(id) ?? 0) - height) > 0.5) {
        heights.set(id, height);
        const index = fileIndex.get(id);
        if (index !== undefined) heightIndex.setHeight(index, height);
        revision++;
      }
    };
    update();
    const observer = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(update);
    observer?.observe(node);
    return () => observer?.disconnect();
  }
  $effect(() => {
    const container = scrollContainer;
    const element = list;
    if (!container || !element) return;
    refresh();
    container.addEventListener('scroll', refresh, { passive: true });
    const observer =
      typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(refresh);
    observer?.observe(container);
    observer?.observe(element);
    return () => {
      container.removeEventListener('scroll', refresh);
      observer?.disconnect();
    };
  });
  function focusables(card: HTMLElement): HTMLElement[] {
    return [
      ...card.querySelectorAll<HTMLElement>(
        'button:not([disabled]), [tabindex]:not([tabindex="-1"])'
      )
    ].filter((element) => !element.hasAttribute('disabled'));
  }
  async function focusIndex(index: number): Promise<void> {
    if (!list || !scrollContainer) return;
    focusedId = model.files[index].id;
    const top = heightIndex.offset(index);
    const bottom = heightIndex.offset(index + 1);
    if (top < viewportTop || bottom > viewportTop + viewportHeight) {
      scrollContainer.scrollTop = listTop() + top;
      refresh();
    }
    await tick();
    list.querySelector<HTMLElement>(`.file-card[aria-posinset="${index + 1}"] .file-select`)?.focus();
  }
  export function navigateFromSidebar(event: KeyboardEvent): boolean {
    if (dragging || !model.files.length || model.running || model.savedForLaterBusy || model.originalReviewBusy || event.altKey) return false;
    const modifier = event.ctrlKey || event.metaKey;
    if (modifier && !event.shiftKey && event.key === ' ' && model.selectedId) {
      model.selectFile(model.selectedId, { ctrlKey: true, metaKey: false, shiftKey: false });
      return true;
    }
    if (!['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return false;
    const previous = fileIndex.get(model.selectedId);
    const current = previous ?? 0;
    const index = event.key === 'Home' ? 0 : event.key === 'End' ? model.files.length - 1
      : previous === undefined ? 0 : Math.max(0, Math.min(model.files.length - 1, current + (event.key === 'ArrowDown' ? 1 : -1)));
    if (event.shiftKey && !selectedIds.has(model.files[current].id)) model.selectFile(model.files[current].id);
    if (!modifier || event.shiftKey) model.selectFile(model.files[index].id, { ctrlKey: modifier, metaKey: false, shiftKey: event.shiftKey });
    void focusIndex(index);
    return true;
  }
  async function onkeydown(event: KeyboardEvent): Promise<void> {
    if (!list || !scrollContainer || !(event.target instanceof HTMLElement))
      return;
    const card = event.target.closest<HTMLElement>('.file-card');
    if (!card) return;
    const current = Number(card.getAttribute('aria-posinset')) - 1;
    const selecting = event.target.matches('.file-select') && !dragging && !model.running && !model.savedForLaterBusy && !model.originalReviewBusy;
    const modifier = event.ctrlKey || event.metaKey;
    if (selecting && !event.altKey && modifier && !event.shiftKey && event.key.toLowerCase() === 'a') {
      event.preventDefault(); event.stopPropagation();
      model.selectAllFiles();
      return;
    }
    if (selecting && !event.altKey && !modifier && !event.shiftKey && event.key === 'Escape') {
      event.preventDefault(); event.stopPropagation();
      model.deselectFiles();
      return;
    }
    if (selecting && !event.altKey && modifier && !event.shiftKey && event.key === ' ') {
      event.preventDefault(); event.stopPropagation();
      model.selectFile(model.files[current].id, { ctrlKey: true, metaKey: false, shiftKey: false });
      return;
    }
    if (selecting && !event.altKey && ['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) {
      const index = event.key === 'Home' ? 0 : event.key === 'End' ? model.files.length - 1
        : Math.max(0, Math.min(model.files.length - 1, current + (event.key === 'ArrowDown' ? 1 : -1)));
      event.preventDefault(); event.stopPropagation();
      if (event.shiftKey && !selectedIds.has(model.files[current].id)) model.selectFile(model.files[current].id);
      if (!modifier || event.shiftKey) model.selectFile(model.files[index].id, { ctrlKey: modifier, metaKey: false, shiftKey: event.shiftKey });
      await focusIndex(index);
      return;
    }
    if (event.key !== 'Tab') return;
    const controls = focusables(card);
    const forward =
      !event.shiftKey && event.target === controls.at(-1) && current + 1 < model.files.length;
    const backward = event.shiftKey && event.target === controls[0] && current > 0;
    if (!forward && !backward) return;
    const index = current + (forward ? 1 : -1);
    if (list.querySelector(`.file-card[aria-posinset="${index + 1}"]`)) return;
    event.preventDefault();
    scrollContainer.scrollTop = listTop() + heightIndex.offset(index);
    refresh();
    await tick();
    const next = list.querySelector<HTMLElement>(`.file-card[aria-posinset="${index + 1}"]`);
    const nextControls = next ? focusables(next) : [];
    (forward ? nextControls[0] : nextControls.at(-1))?.focus();
  }
</script>

<DragDropProvider {sensors} {onDragStart} {onDragMove} {onDragOver} {onDragEnd}>
<!-- Keyboard handling only bridges Tab between virtualized native buttons. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<ul
  bind:this={list}
  class="file-cards"
  aria-label="Files to convert"
  {onkeydown}
  {onfocusin}
  {onfocusout}
>
  {#each rows as row (row.key)}
    {#if row.kind === 'spacer'}
      <li class="spacer" aria-hidden="true" style:height={`${row.height}px`}></li>
    {:else}
      {#key row.file.path}
      <FileQueueCard
        file={row.file}
        cachedDetails={model.inspected.get(row.file)}
        ondetails={(details) => model.inspected.set(row.file, details)}
        cachedPreview={cachedPreview(row.file)}
        onpreview={(preview) => rememberPreview(row.file, preview)}
        status={model.statuses[row.file.id] ?? 'Queued'}
        statusReason={['needs-review', 'error'].includes(model.statuses[row.file.id] ?? '') ? model.results[row.file.id]?.message : undefined}
        selected={selectedIds.has(row.file.id)}
        groupDragging={draggingIds.length > 1 && draggingSet.has(row.file.id)}
        dropSide={dropTarget?.id === row.file.id ? dropTarget.side : undefined}
        disabled={model.running || model.savedForLaterBusy}
        settings={model.settings}
        position={row.index + 1}
        total={model.files.length}
        onmeasure={(node) => observeRow(row.file.id, node)}
        onselect={(event) => model.selectFile(row.file.id, event)}
        onremove={() => onremove(row.file.id)}
        onreview={model.results[row.file.id]?.reviewIssue !== 'output-uncertain' && ['.exr', '.iff'].includes(row.file.extension.toLowerCase())
          ? () => model.openSourceReview(row.file.id)
          : undefined}
      />
      {/key}
    {/if}
  {/each}
</ul>
<DragOverlay disabled={selectedIds.size < 2} dropAnimation={null}>
  {#if dragPreviewTotal}<GroupDragPreview files={dragPreview} total={dragPreviewTotal} offset={previewOffset} />{/if}
</DragOverlay>
</DragDropProvider>

<style>
  .file-cards {
    container: file-list / inline-size;
    list-style: none;
    padding: 0 6px 6px;
    margin: 0;
  }
  .file-cards :global(.file-card) {
    margin-bottom: 6px;
  }
  .spacer {
    display: block;
    padding: 0;
    margin: 0;
    border: 0;
    pointer-events: none;
  }
</style>
