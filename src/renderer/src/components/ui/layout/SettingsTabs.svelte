<script lang="ts">
  import { onMount } from 'svelte';
  type Tab = { id: string; label: string; count?: number };
  let {
    tabs,
    value = $bindable(''),
    label,
    idPrefix,
    orientation = 'horizontal',
    onvaluechange
  }: {
    tabs: readonly Tab[];
    value: string;
    label: string;
    idPrefix?: string;
    orientation?: 'horizontal' | 'vertical';
    onvaluechange?: (value: string) => void;
  } = $props();
  let tabList: HTMLDivElement;
  let compact = $state(false);
  onMount(() => {
    const parent = tabList.parentElement;
    if (orientation !== 'vertical' || !parent) return;
    const setWidth = (width: number) => {
      if (width > 0) compact = width <= 800;
    };
    setWidth(parent.getBoundingClientRect().width);
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    observer.observe(parent);
    return () => observer.disconnect();
  });
  function select(next: string): void {
    value = next;
    onvaluechange?.(next);
  }
  function keydown(event: KeyboardEvent, index: number): void {
    let next = index;
    if (event.key === 'ArrowRight' || event.key === 'ArrowDown') next = (index + 1) % tabs.length;
    else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp')
      next = (index - 1 + tabs.length) % tabs.length;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = tabs.length - 1;
    else return;
    event.preventDefault();
    select(tabs[next].id);
    const group = (event.currentTarget as HTMLElement).parentElement;
    group?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[next]?.focus();
  }
</script>

<div
  bind:this={tabList}
  class="settings-tabs"
  class:vertical={orientation === 'vertical'}
  role="tablist"
  aria-label={label}
  aria-orientation={orientation === 'vertical' && compact ? 'horizontal' : orientation}
>
  {#each tabs as tab, index (tab.id)}
    <button
      type="button"
      role="tab"
      id={idPrefix ? `${idPrefix}-${tab.id}-tab` : undefined}
      aria-controls={idPrefix ? `${idPrefix}-${tab.id}-panel` : undefined}
      aria-selected={value === tab.id}
      aria-label={tab.count === undefined ? undefined : `${tab.label}, ${tab.count.toLocaleString()}`}
      tabindex={value === tab.id ? 0 : -1}
      class:selected={value === tab.id}
      onclick={() => select(tab.id)}
      onkeydown={(event) => keydown(event, index)}
    >
      <span class="tab-label" data-label={tab.label}><span>{tab.label}</span></span>
      {#if tab.count !== undefined}<span class="tab-count">{tab.count.toLocaleString()}</span>{/if}
    </button>
  {/each}
</div>

<style>
  .settings-tabs {
    display: flex;
    align-items: center;
    justify-content: flex-start;
    flex-wrap: wrap;
    gap: 4px;
    border-bottom: 1px solid var(--border);
  }
  .settings-tabs.vertical {
    align-items: stretch;
    flex-direction: column;
    flex-wrap: nowrap;
    border-bottom: 0;
    border-right: 1px solid var(--border);
    padding-right: 8px;
  }
  .vertical button {
    text-align: left;
    border-radius: 6px;
    border-bottom: 0;
    border-left: 2px solid transparent;
  }
  .vertical button.selected {
    border-left-color: var(--accent-secondary);
    background: var(--hover);
  }
  button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    border: 0;
    border-radius: 6px 6px 0 0;
    background: transparent;
    color: var(--muted);
    padding: calc(var(--control-padding-y) + 1px) var(--row-space);
    font: inherit;
    border-bottom: 2px solid transparent;
    cursor: pointer;
  }
  .tab-label { display: inline-grid; }
  .tab-label span,
  .tab-label::after {
    grid-area: 1 / 1;
  }
  .tab-label::after {
    content: attr(data-label);
    font-weight: 600;
    visibility: hidden;
  }
  .tab-count { min-width: 1.4em; padding: 1px 4px; border-radius: 999px; background: var(--hover); color: var(--muted); font-size: .85em; font-weight: 600; line-height: 1.2; text-align: center; }
  button.selected .tab-count { color: var(--text); background: color-mix(in srgb, var(--accent-secondary) 18%, var(--panel)); }
  button.selected {
    color: var(--text);
    border-bottom-color: var(--accent-secondary);
    font-weight: 600;
  }
  button:hover {
    background: var(--control-hover);
    color: var(--text);
  }
  @container (max-width: 800px) {
    .settings-tabs.vertical {
      flex-direction: row;
      flex-wrap: wrap;
      align-items: center;
      border-right: 0;
      border-bottom: 1px solid var(--border);
      padding-right: 0;
    }
    .vertical button {
      border-left: 0;
      border-bottom: 2px solid transparent;
      border-radius: 6px 6px 0 0;
    }
    .vertical button.selected {
      border-bottom-color: var(--accent-secondary);
      background: transparent;
    }
  }
  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
</style>
