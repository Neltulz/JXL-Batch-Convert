<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  import { untrack } from 'svelte';
  import InputFrame from './InputFrame.svelte';
  import InputActions from './InputActions.svelte';
  import NumberStepper from './NumberStepper.svelte';
  import { commitInput, stepInput } from './input-events';
  import { numberFlyout } from './number-flyout';
  import type { NumberFlyoutPlacement } from './number-flyout-placement';
  let {
    value = $bindable<number | undefined>(),
    oninput,
    onvaluechange,
    resetValue,
    stepAmount = 1,
    clearable = true,
    resettable = true,
    quiet = false,
    flyoutPlacement = 'auto',
    class: className,
    ...attributes
  }: Omit<HTMLInputAttributes, 'value' | 'type' | 'children'> & {
    value?: number;
    resetValue?: number;
    stepAmount?: number;
    clearable?: boolean;
    resettable?: boolean;
    quiet?: boolean;
    /** Preferred side for quiet actions; falls back when viewport space is limited. */
    flyoutPlacement?: NumberFlyoutPlacement;
    onvaluechange?: (value: number | undefined) => void;
  } = $props();
  // Capture an initial fallback once; callers can supply a reactive application default.
  const initialDefault = untrack(() => value);
  const defaultValue = $derived(resetValue ?? initialDefault);
  let input: HTMLInputElement;
  const blocked = $derived(!!attributes.disabled || !!attributes.readonly);
</script>

<InputFrame {quiet}>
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
  {#if !attributes.readonly}<span
      class="number-actions"
      popover={quiet ? 'manual' : undefined}
      use:numberFlyout={{ enabled: quiet, placement: flyoutPlacement }}
    >
      <InputActions
        disabled={blocked}
        empty={value === undefined}
        unchanged={value === defaultValue}
        resetLabel={`Reset to default (${defaultValue ?? 'empty'})`}
        onclear={clearable ? () => commitInput(input, '') : undefined}
        onreset={resettable ? () => commitInput(input, String(defaultValue ?? '')) : undefined}
      />
      <NumberStepper
        {quiet}
        disabled={blocked}
        canIncrease={value === undefined ||
          attributes.max === undefined ||
          value < Number(attributes.max)}
        canDecrease={value === undefined ||
          attributes.min === undefined ||
          value > Number(attributes.min)}
        onstep={(direction) => stepInput(input, direction, stepAmount)}
      />
    </span>{/if}
</InputFrame>

<style>
  .number-actions {
    display: contents;
  }
</style>
