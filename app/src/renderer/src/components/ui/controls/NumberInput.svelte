<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  import { untrack } from 'svelte';
  import InputFrame from './InputFrame.svelte';
  import InputActions from './InputActions.svelte';
  import NumberStepper from './NumberStepper.svelte';
  import { commitInput, stepInput } from './input-events';
  let {
    value = $bindable<number | undefined>(),
    oninput,
    onvaluechange,
    resetValue,
    clearable = true,
    resettable = true,
    class: className,
    ...attributes
  }: Omit<HTMLInputAttributes, 'value' | 'type' | 'children'> & {
    value?: number;
    resetValue?: number;
    clearable?: boolean;
    resettable?: boolean;
    onvaluechange?: (value: number | undefined) => void;
  } = $props();
  // Capture an initial fallback once; callers can supply a reactive application default.
  const initialDefault = untrack(() => value);
  const defaultValue = $derived(resetValue ?? initialDefault);
  let input: HTMLInputElement;
  const blocked = $derived(!!attributes.disabled || !!attributes.readonly);
</script>

<InputFrame>
  <input
    {...attributes}
    bind:this={input}
    type="number"
    bind:value
    class={['ui-number', className]}
    oninput={(event) => {
      value = Number.isNaN(event.currentTarget.valueAsNumber)
        ? undefined
        : event.currentTarget.valueAsNumber;
      onvaluechange?.(value);
      oninput?.(event);
    }}
  />
  {#if !attributes.readonly}<InputActions
      disabled={blocked}
      empty={value === undefined}
      unchanged={value === defaultValue}
      resetLabel={`Reset to default (${defaultValue ?? 'empty'})`}
      onclear={clearable ? () => commitInput(input, '') : undefined}
      onreset={resettable ? () => commitInput(input, String(defaultValue ?? '')) : undefined}
    />
    <NumberStepper
      disabled={blocked}
      canIncrease={value === undefined ||
        attributes.max === undefined ||
        value < Number(attributes.max)}
      canDecrease={value === undefined ||
        attributes.min === undefined ||
        value > Number(attributes.min)}
      onstep={(direction) => stepInput(input, direction)}
    />{/if}
</InputFrame>
