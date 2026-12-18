<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  let {
    label,
    checked = $bindable(false),
    indeterminate = $bindable(false),
    onchange,
    oncheckedchange,
    class: className,
    ...attributes
  }: Omit<HTMLInputAttributes, 'type' | 'children' | 'checked' | 'class'> & {
    label: string;
    checked?: boolean;
    indeterminate?: boolean;
    class?: string;
    oncheckedchange?: (checked: boolean) => void;
  } = $props();
</script>

<label class={['ui-checkbox', className]}>
  <input
    {...attributes}
    type="checkbox"
    bind:checked
    bind:indeterminate
    onchange={(event) => {
      checked = event.currentTarget.checked;
      indeterminate = false;
      oncheckedchange?.(checked);
      onchange?.(event);
    }}
  /><span>{label}</span>
</label>

<style>
  .ui-checkbox {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: var(--field-gap) 0;
    font: inherit;
    color: var(--text);
    cursor: pointer;
  }
  input {
    accent-color: var(--accent-secondary);
    width: 14px;
    height: 14px;
    margin: 0;
    flex-shrink: 0;
  }
  input:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .ui-checkbox:has(input:disabled) {
    opacity: 0.5;
    cursor: default;
  }
</style>
