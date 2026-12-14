<script lang="ts">
  import { tick, type ComponentProps } from 'svelte';
  import { DragDropProvider, PointerSensor, KeyboardSensor } from '@dnd-kit/svelte';
  import { move } from '@dnd-kit/helpers';
  import type { AppController } from '../../lib/controller.svelte';
  import type { InputFile } from '../../../../shared/types';
  import FileQueueCard from './FileQueueCard.svelte';
  import { virtualOffsets, virtualRange } from './virtual-range';

  let { model, scrollContainer }: { model: AppController; scrollContainer?: HTMLDivElement } =
    $props();
  let list = $state<HTMLUListElement>();
  let viewportTop = $state(0);
  let viewportHeight = $state(600);
  let revision = $state(0);
  let lastWidth = 0;
  const heights = new Map<string, number>();
  const gap = 8;
  const offsets = $derived.by(() => {
    revision;
    return virtualOffsets(
      model.files.map((file) => file.id),
      heights,
      88,
      gap
    );
  });
  const range = $derived(virtualRange(offsets, viewportTop, viewportHeight, 4));
  let focusedId = $state<string | null>(null);
  const sensors = [PointerSensor, KeyboardSensor];
  type DragProps = ComponentProps<typeof DragDropProvider>;
  let dragSnapshot: InputFile[] | null = null;
  let dragging = false;
  const onDragStart: NonNullable<DragProps['onDragStart']> = ({ operation }) => {
    dragging = true;
    dragSnapshot = model.files.slice();
    focusedId = String(operation.source?.id ?? '');
  };
  const onDragOver: NonNullable<DragProps['onDragOver']> = (event) => {
    if (!model.running) model.files = move(model.files, event);
  };
  const onDragEnd: NonNullable<DragProps['onDragEnd']> = (event) => {
    if (event.canceled && dragSnapshot) model.files = dragSnapshot;
    dragSnapshot = null;
    dragging = false;
    focusedId = null;
  };
  type Row =
    | { kind: 'spacer'; key: string; height: number }
    | { kind: 'file'; key: string; index: number; file: InputFile };
  const rows = $derived.by(() => {
    const focused = focusedId ? model.files.findIndex((file) => file.id === focusedId) : -1;
    const indices: number[] = [];
    if (focused >= 0 && focused < range.start) indices.push(focused);
    for (let i = range.start; i < range.end; i++) indices.push(i);
    if (focused >= range.end) indices.push(focused);
    const result: Row[] = [];
    let cursor = 0;
    for (const index of indices) {
      if (offsets[index] > cursor)
        result.push({ kind: 'spacer', key: `gap-${index}`, height: offsets[index] - cursor });
      result.push({
        kind: 'file',
        key: `file-${model.files[index].id}`,
        index,
        file: model.files[index]
      });
      cursor = offsets[index + 1];
    }
    const remaining = offsets[model.files.length] - cursor;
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
      revision++;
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
  async function onkeydown(event: KeyboardEvent): Promise<void> {
    if (event.key !== 'Tab' || !list || !scrollContainer || !(event.target instanceof HTMLElement))
      return;
    const card = event.target.closest<HTMLElement>('.file-card');
    if (!card) return;
    const controls = focusables(card);
    const current = Number(card.getAttribute('aria-posinset')) - 1;
    const forward =
      !event.shiftKey && event.target === controls.at(-1) && current + 1 < model.files.length;
    const backward = event.shiftKey && event.target === controls[0] && current > 0;
    if (!forward && !backward) return;
    const index = current + (forward ? 1 : -1);
    if (list.querySelector(`.file-card[aria-posinset="${index + 1}"]`)) return;
    event.preventDefault();
    scrollContainer.scrollTop = listTop() + offsets[index];
    refresh();
    await tick();
    const next = list.querySelector<HTMLElement>(`.file-card[aria-posinset="${index + 1}"]`);
    const nextControls = next ? focusables(next) : [];
    (forward ? nextControls[0] : nextControls.at(-1))?.focus();
  }
</script>

<DragDropProvider {sensors} {onDragStart} {onDragOver} {onDragEnd}>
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
        status={model.statuses[row.file.id] ?? 'Queued'}
        selected={model.selectedId === row.file.id}
        disabled={model.running}
        settings={model.settings}
        position={row.index + 1}
        total={model.files.length}
        onmeasure={(node) => observeRow(row.file.id, node)}
        onselect={() => {
          model.selectedId = row.file.id;
        }}
        onremove={() => model.removeFile(row.file.id)}
        onreview={model.results[row.file.id]?.reviewIssue !== 'output-uncertain' && ['.exr', '.iff'].includes(row.file.extension.toLowerCase())
          ? () => model.openSourceReview(row.file.id)
          : undefined}
      />
      {/key}
    {/if}
  {/each}
</ul>
</DragDropProvider>

<style>
  .file-cards {
    list-style: none;
    padding: 0 12px 12px;
    margin: 0;
  }
  .file-cards :global(.file-card) {
    margin-bottom: 8px;
  }
  .spacer {
    display: block;
    padding: 0;
    margin: 0;
    border: 0;
    pointer-events: none;
  }
</style>
