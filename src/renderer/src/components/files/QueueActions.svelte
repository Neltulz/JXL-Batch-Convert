<script lang="ts">
  import { onMount, tick } from 'svelte';
  import type { AppController } from '../../lib/controller.svelte';
  import type { MenuEntry } from '../menu/types';
  import Button from '../ui/controls/Button.svelte';
  import DropdownMenu from '../ui/menus/DropdownMenu.svelte';
  import MenuIcon from '../menu/MenuIcon.svelte';

  let { model, onremove, onclear, onload }: { model: AppController; onremove: () => void; onclear: () => void; onload: () => void } = $props();
  let toolbar: HTMLDivElement;
  let measurements: HTMLDivElement;
  let visibleCount = $state(0);
  const locked = $derived(model.running || model.originalReviewBusy || model.savedForLaterBusy);
  const selectedCount = $derived(model.selectedIds.length || (model.selectedId ? 1 : 0));
  const actions = $derived([
    { id: 'add', label: '＋ Add images', menuLabel: 'Add images…', disabled: !model.ready || locked || model.scanning, action: () => { void model.addFiles(); } },
    model.scanning
      ? { id: 'folder', label: 'Cancel scan', menuLabel: 'Cancel scan', disabled: false, action: () => { void model.cancelIntake(); } }
      : { id: 'folder', label: 'Add folder', menuLabel: 'Add folder…', disabled: !model.ready || locked, action: () => { void model.addFolder(); } },
    { id: 'select-all', label: 'Select all', menuLabel: 'Select all files', disabled: locked || !model.files.length, action: () => model.selectAllFiles() },
    { id: 'save-selected', label: 'Save selected', menuLabel: 'Save selected for later', disabled: !model.ready || locked || model.scanning || model.sessionRestoring || !!model.preflight || !selectedCount, action: () => { void model.saveSelectedForLater(); } },
    { id: 'remove', label: 'Remove', menuLabel: 'Remove selected', disabled: locked || !selectedCount, action: onremove },
    { id: 'clear', label: 'Clear', menuLabel: 'Clear queue', disabled: locked || !model.files.length, action: onclear },
    { id: 'save', label: 'Save queue…', menuLabel: 'Save queue…', disabled: locked || !model.files.length, action: () => { void model.savePendingQueue(); } },
    { id: 'load', label: 'Load queue…', menuLabel: 'Load queue…', disabled: locked, action: onload },
    { id: 'invert-selection', label: 'Invert', menuLabel: 'Invert selection', disabled: locked || !model.files.length, action: () => model.invertFileSelection() },
    { id: 'deselect', label: 'Deselect', menuLabel: 'Deselect all files', disabled: locked || !selectedCount, action: () => model.deselectFiles() }
  ]);
  const overflow: MenuEntry[] = $derived(actions.slice(visibleCount).map((action) => ({
    kind: 'item' as const, id: action.id, label: action.menuLabel, disabled: action.disabled, action: action.action, destructive: action.id === 'remove' || action.id === 'clear' || action.id === 'load',
    icon: action.id === 'add' ? iconAdd : action.id === 'folder' ? (model.scanning ? iconStop : iconFolder)
      : action.id === 'remove' ? iconRemove : action.id === 'clear' ? iconClear : action.id === 'save' || action.id === 'save-selected' ? iconSave : action.id === 'load' ? iconLoad : iconSelect
  })));

  function measure(): void {
    if (!toolbar || !measurements) return;
    const widths = Array.from(measurements.querySelectorAll<HTMLElement>('[data-measure-action]'), (element) => element.getBoundingClientRect().width);
    const more = measurements.querySelector<HTMLElement>('[data-measure-overflow]')?.getBoundingClientRect().width ?? 0;
    const gap = parseFloat(getComputedStyle(toolbar).columnGap) || 0;
    const available = toolbar.clientWidth;
    const total = widths.reduce((sum, width) => sum + width, 0) + gap * Math.max(0, widths.length - 1);
    if (total <= available) { visibleCount = widths.length; return; }
    let used = more;
    let count = 0;
    for (const width of widths) {
      if (used + gap + width > available) break;
      used += gap + width;
      count++;
    }
    visibleCount = count;
  }

  onMount(() => {
    const observer = new ResizeObserver(measure);
    observer.observe(toolbar);
    observer.observe(measurements);
    for (const element of measurements.children) observer.observe(element);
    measure();
    return () => observer.disconnect();
  });
  $effect(() => {
    model.scanning;
    void tick().then(measure);
  });
</script>

{#snippet iconAdd()}<MenuIcon name="image" />{/snippet}
{#snippet iconFolder()}<MenuIcon name="folder" />{/snippet}
{#snippet iconStop()}<MenuIcon name="stop" />{/snippet}
{#snippet iconRemove()}<MenuIcon name="remove" />{/snippet}
{#snippet iconClear()}<MenuIcon name="clear" />{/snippet}
{#snippet iconSave()}<MenuIcon name="save" />{/snippet}
{#snippet iconLoad()}<MenuIcon name="import" />{/snippet}
{#snippet iconSelect()}<MenuIcon name="file" />{/snippet}

<div class="actions" bind:this={toolbar}>
  {#each actions.slice(0, visibleCount) as action (action.id)}
    <Button variant={action.id === 'remove' || action.id === 'clear' || action.id === 'load' ? 'danger' : 'default'} aria-label={action.menuLabel} tooltip={action.id === 'select-all' ? 'Ctrl+A selects all. Use arrows to navigate, Shift+arrows to select a range, Ctrl+Space to toggle, and Escape to clear selection.' : undefined} disabled={action.disabled} onclick={action.action}>{#if action.id === 'add'}<span class="add-full">{action.label}</span><span class="add-short">+ Add</span>{:else}{action.label}{/if}</Button>
  {/each}
  {#if overflow.length}<DropdownMenu label="…" ariaLabel="More queue actions" items={overflow} />{/if}
</div>
<div class="measurements" bind:this={measurements} aria-hidden="true" inert>
  {#each actions as action (action.id)}
    <span data-measure-action><Button variant={action.id === 'remove' || action.id === 'clear' || action.id === 'load' ? 'danger' : 'default'}>{#if action.id === 'add'}<span class="add-full">{action.label}</span><span class="add-short">+ Add</span>{:else}{action.label}{/if}</Button></span>
  {/each}
  <span data-measure-overflow><Button>…</Button></span>
</div>

<style>
  .actions { display: flex; flex: 1 1 100%; min-width: 0; gap: var(--field-gap); }
  .measurements { position: absolute; visibility: hidden; pointer-events: none; display: flex; width: max-content; gap: var(--field-gap); }
  .measurements > span { display: inline-flex; }
  .add-short { display: none; }
  @container queue-panel (max-width: 180px) {
    .add-full { display: none; }
    .add-short { display: inline; }
  }
</style>
