<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  import { untrack } from 'svelte';
  import InputFrame from './InputFrame.svelte';
  import InputActions from './InputActions.svelte';
  import { commitInput } from './input-events';
  let {
    value = $bindable(''),
    type = 'text',
    oninput,
    onvaluechange,
    resetValue,
    clearable = true,
    resettable = true,
    class: className,
    ...attributes
  }: Omit<HTMLInputAttributes, 'value' | 'type' | 'children'> & {
    value?: string;
    resetValue?: string;
    clearable?: boolean;
    resettable?: boolean;
    type?: 'text' | 'search' | 'email' | 'url' | 'tel' | 'password';
    onvaluechange?: (value: string) => void;
  } = $props();
  const initialDefault = untrack(() => value);
  const defaultValue = $derived(resetValue ?? initialDefault);
  let input: HTMLInputElement;
</script>

<InputFrame>
  <input
    {...attributes}
    bind:this={input}
    {type}
    bind:value
    class={['ui-input', className]}
    oninput={(event) => {
      value = event.currentTarget.value;
      onvaluechange?.(value);
      oninput?.(event);
    }}
  />
  {#if !attributes.readonly}<InputActions
      disabled={!!attributes.disabled}
      empty={!value}
      unchanged={value === defaultValue}
      resetLabel={`Reset to default (${defaultValue || 'empty'})`}
      onclear={clearable ? () => commitInput(input, '') : undefined}
      onreset={resettable ? () => commitInput(input, defaultValue) : undefined}
    />{/if}
</InputFrame>
