<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import type { Snippet } from 'svelte';
  import type { HTMLSelectAttributes } from 'svelte/elements';
  import type { SelectOption } from './types';
  import SelectOptions from './SelectOptions.svelte';
  import { observeSelect, type SelectChoice } from './select-source';
  import { nextChoice, matchChoice } from './select-navigation';
  import { nativePopover } from '../behaviors/native-popover';
  import { dismissLayer } from '../behaviors/dismiss';
  import { restoreFocus } from '../behaviors/focus';
  import { isControlDisabled } from '../behaviors/disabled';
  const generatedId = $props.id();
  let {
    value = $bindable(''),
    options = [],
    fitOptions = false,
    children,
    onchange,
    onvaluechange,
    disabled = false,
    open = $bindable(false),
    id = generatedId,
    class: className,
    style,
    title,
    'aria-label': label,
    'aria-labelledby': labelledby,
    'aria-describedby': describedby,
    'aria-invalid': invalid,
    required,
    tabindex,
    ...attributes
  }: Omit<HTMLSelectAttributes, 'value' | 'multiple' | 'children'> & {
    value?: string;
    options?: readonly SelectOption[];
    fitOptions?: boolean;
    children?: Snippet;
    onvaluechange?: (value: string) => void;
    open?: boolean;
  } = $props();
  let native = $state<HTMLSelectElement>();
  let trigger = $state<HTMLButtonElement>();
  let popup = $state<HTMLDivElement>();
  let choices = $state<SelectChoice[]>([]);
  let inheritedDisabled = $state(false);
  let active = $state(-1);
  let search = '';
  let timer: ReturnType<typeof setTimeout>;
  let refresh: (() => void) | undefined;
  const listId = `${generatedId}-list`;
  const selectedLabel = $derived(
    choices.find((choice) => choice.value === value)?.label ?? 'Choose…'
  );
  function source(node: HTMLSelectElement) {
    const observer = observeSelect(node, (next, blocked) => {
      choices = next;
      inheritedDisabled = blocked;
      if (active >= next.length || next[active]?.disabled) active = nextChoice(next, -1, 1);
      if (blocked) open = false;
    });
    refresh = observer.refresh;
    return {
      destroy() {
        refresh = undefined;
        observer.destroy();
      }
    };
  }
  $effect(() => {
    value;
    if (native) untrack(() => refresh?.());
  });
  $effect(() => {
    if (disabled) open = false;
  });
  $effect(() => {
    if (open && popup && active >= 0) {
      popup
        .querySelector<HTMLElement>(`[id="${listId}-${active}"]`)
        ?.scrollIntoView?.({ block: 'nearest' });
    }
  });
  function close(restore = false): void {
    open = false;
    search = '';
    clearTimeout(timer);
    if (restore) restoreFocus(trigger);
  }
  function show(): void {
    if (!native || isControlDisabled(native)) return;
    refresh?.();
    const selected = choices.findIndex((choice) => choice.value === value && !choice.disabled);
    active = selected >= 0 ? selected : nextChoice(choices, -1, 1);
    open = true;
  }
  function choose(index: number): void {
    const choice = choices[index];
    if (!choice || choice.disabled || !native || isControlDisabled(native)) return;
    close(true);
    if (choice.value === value) return;
    native.value = choice.value;
    native.dispatchEvent(new Event('input', { bubbles: true }));
    native.dispatchEvent(new Event('change', { bubbles: true }));
  }
  function keydown(event: KeyboardEvent): void {
    if (event.isComposing || event.ctrlKey || event.metaKey) return;
    if (event.key === 'Tab') {
      close();
      return;
    }
    if (event.key === 'Escape') {
      if (open) {
        event.preventDefault();
        event.stopPropagation();
        close(true);
      }
      return;
    }
    if (event.altKey && event.key === 'ArrowUp') {
      event.preventDefault();
      close(true);
      return;
    }
    if (['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) {
      event.preventDefault();
      const wasOpen = open;
      if (!open) show();
      if (event.key === 'Home') active = nextChoice(choices, -1, 1);
      else if (event.key === 'End') active = nextChoice(choices, 0, -1);
      else if (wasOpen) active = nextChoice(choices, active, event.key === 'ArrowDown' ? 1 : -1);
    } else if (event.key === 'Enter' || (event.key === ' ' && !search)) {
      event.preventDefault();
      if (open) choose(active);
      else show();
    } else if (event.key.length === 1 && !event.altKey) {
      event.preventDefault();
      if (!open) show();
      search += event.key;
      clearTimeout(timer);
      timer = setTimeout(() => {
        search = '';
      }, 650);
      const found = matchChoice(choices, search, active);
      if (found >= 0) active = found;
    }
  }
  onDestroy(() => clearTimeout(timer));
</script>

<div
  class={['select-host', className]}
  class:fit-options={fitOptions}
  {style}
  use:dismissLayer={{ enabled: open, ondismiss: (reason) => close(reason === 'escape') }}
>
  {#if fitOptions}
    <span class="option-sizer" aria-hidden="true">
      {#each choices as choice}<span>{choice.label}{choice.warning ? ' ⚠' : ''}</span>{/each}
    </span>
  {/if}
  <button
    bind:this={trigger}
    {id}
    type="button"
    role="combobox"
    class="ui-select"
    class:opened={open}
    disabled={disabled || inheritedDisabled}
    {title}
    {tabindex}
    aria-label={label}
    aria-labelledby={labelledby}
    aria-describedby={describedby}
    aria-invalid={invalid}
    aria-required={required || undefined}
    aria-expanded={open}
    aria-controls={listId}
    aria-haspopup="listbox"
    aria-activedescendant={open && active >= 0 ? `${listId}-${active}` : undefined}
    onclick={() => (open ? close() : show())}
    onkeydown={keydown}
    onfocus={(event) =>
      native?.dispatchEvent(new FocusEvent('focus', { relatedTarget: event.relatedTarget }))}
    onblur={(event) => {
      close();
      native?.dispatchEvent(new FocusEvent('blur', { relatedTarget: event.relatedTarget }));
    }}
  >
    <span class="selected-label">{selectedLabel}</span>
    <svg class="chevron" viewBox="0 0 16 16" aria-hidden="true"><path d="m4 6 4 4 4-4" /></svg>
  </button>
  <select
    {...attributes}
    bind:this={native}
    bind:value
    {disabled}
    {required}
    hidden
    tabindex="-1"
    aria-hidden="true"
    oninvalid={(event) => {
      event.preventDefault();
      restoreFocus(trigger);
      attributes.oninvalid?.(event);
    }}
    onchange={(event) => {
      value = event.currentTarget.value;
      onvaluechange?.(value);
      onchange?.(event);
    }}
    use:source
  >
    {#if children}{@render children()}{:else}{#each options as option (option.value)}
        <option value={option.value} disabled={option.disabled}>{option.label}</option>
      {/each}{/if}
  </select>
  {#if trigger}<div
      bind:this={popup}
      id={listId}
      role="listbox"
      popover="manual"
      class="select-popup"
      aria-label={label ?? 'Options'}
      aria-labelledby={labelledby}
      use:nativePopover={{
        open,
        anchor: trigger,
        matchWidth: true,
        flip: true,
        onchange: (next) => {
          open = next;
        }
      }}
    >
      <SelectOptions
        {choices}
        {active}
        {value}
        id={listId}
        onchoose={choose}
        onhover={(index) => {
          if (!choices[index].disabled) active = index;
        }}
      />
    </div>{/if}
</div>

<style>
  .select-host {
    display: inline-block;
    min-width: 0;
    vertical-align: middle;
  }
  .select-host.fit-options {
    display: inline-grid;
    grid-template-columns: minmax(0, 1fr);
    width: max-content;
    max-width: 100%;
  }
  .fit-options .ui-select,
  .option-sizer {
    grid-area: 1 / 1;
  }
  .option-sizer {
    display: grid;
    max-width: 100%;
    overflow: hidden;
    visibility: hidden;
    pointer-events: none;
    white-space: nowrap;
    width: max-content;
    padding: 0 calc(46px + var(--control-padding-x)) 0 var(--control-padding-x);
    box-sizing: border-box;
    font: inherit;
  }
  .option-sizer span {
    grid-area: 1 / 1;
  }
  .ui-select {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
    min-height: var(--control-height);
    padding: var(--control-padding-y) var(--control-padding-x);
    border: 1px solid var(--border);
    border-radius: 7px;
    font: inherit;
    text-align: left;
    color: var(--text);
    background: var(--bg);
    cursor: pointer;
    transition:
      border-color 120ms,
      background 120ms,
      box-shadow 120ms;
  }
  .ui-select:hover:enabled {
    border-color: var(--muted);
    background: var(--control-hover);
  }
  .ui-select.opened {
    border-color: var(--accent-secondary);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent-secondary) 16%, transparent);
  }
  .ui-select:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .ui-select:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .ui-select[aria-invalid='true'] {
    border-color: var(--danger);
  }
  .selected-label {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .chevron {
    width: 14px;
    height: 14px;
    flex-shrink: 0;
    fill: none;
    stroke: var(--muted);
    stroke-width: 1.7;
    stroke-linecap: round;
    stroke-linejoin: round;
    transition: transform 120ms;
  }
  .opened .chevron {
    transform: rotate(180deg);
    stroke: var(--accent-secondary);
  }
  .select-popup {
    position: fixed;
    inset: auto;
    margin: 0;
    padding: 5px 0;
    width: max-content;
    max-width: calc(100vw - 16px);
    max-height: min(300px, calc(100dvh - 16px));
    overflow: auto;
    scrollbar-gutter: stable both-edges;
    overscroll-behavior: contain;
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--panel);
    color: var(--text);
    font: inherit;
    box-shadow:
      0 16px 40px #0005,
      0 2px 8px #0003;
  }
  @media (prefers-reduced-motion: reduce) {
    .ui-select,
    .chevron {
      transition: none;
    }
  }
</style>
