<script lang="ts">
  import NoLagTooltipTrigger from '../overlays/NoLagTooltipTrigger.svelte';
  import type { TooltipContent } from '../overlays/no-lag-tooltip';
  import NumberInput from './NumberInput.svelte';
  import ResetIcon from './ResetIcon.svelte';
  import RangeSlider from './RangeSlider.svelte';
  const id = $props.id();
  let {
    label,
    help,
    value,
    min,
    max,
    step = 1,
    resetValue,
    colorForValue,
    describeValue,
    warningForValue,
    quietInput = false,
    horizontal = false,
    showLabelReset = false,
    disabled = false,
    onvaluechange
  }: {
    label: string;
    help?: TooltipContent;
    value: number;
    min: number;
    max: number;
    step?: number;
    resetValue?: number;
    colorForValue?: (value: number) => string;
    describeValue?: (value: number) => string;
    warningForValue?: (value: number) => TooltipContent | undefined;
    quietInput?: boolean;
    horizontal?: boolean;
    showLabelReset?: boolean;
    disabled?: boolean;
    onvaluechange: (value: number) => void;
  } = $props();
  let draft = $state<number | null>(null);
  // Remove floating-point display noise without modifying the saved value.
  const displayValue = $derived(Number((draft ?? value).toPrecision(12)));
  function commit(input: HTMLInputElement): void {
    if (input.value !== '' && input.validity.valid && Number.isFinite(input.valueAsNumber)) {
      onvaluechange(input.valueAsNumber);
    }
  }
</script>

<div class="slider-field" class:horizontal>
  <div class="heading">
    <label for={id}>{label}</label>
    {#if help}<NoLagTooltipTrigger text={help} label={`About ${label}`} />{/if}
    {#if showLabelReset && resetValue !== undefined}
      <ResetIcon
        {label}
        {disabled}
        visible={value !== resetValue}
        onreset={() => {
          draft = null;
          onvaluechange(resetValue);
        }}
      />
    {/if}
    {#if describeValue}<span class="value-description">· {describeValue(draft ?? value)}</span>{/if}
    {#if warningForValue}<span class="warning-slot">
        {#if warningForValue(draft ?? value)}<NoLagTooltipTrigger
            icon="warning"
            label={`About ${label} warning`}
            text={warningForValue(draft ?? value)!}
          />{/if}
      </span>{/if}
  </div>
  <div class="controls">
    <div class="range-control">
      <RangeSlider
        aria-label={`${label} slider`}
        {min}
        {max}
        {step}
        {disabled}
        value={draft ?? value}
        color={colorForValue?.(draft ?? value)}
        aria-valuetext={describeValue?.(draft ?? value)}
        oninput={(event) => {
          draft = event.currentTarget.valueAsNumber;
        }}
        onchange={(event) => {
          commit(event.currentTarget);
          draft = null;
        }}
      />
    </div>
    <div class="number-control" class:quiet={quietInput}>
      <NumberInput
        quiet={quietInput}
        {id}
        {min}
        {max}
        step={step === 1 ? 1 : 'any'}
        stepAmount={step}
        {disabled}
        {resetValue}
        value={displayValue}
        onchange={(event) => commit(event.currentTarget)}
      />
    </div>
  </div>
</div>

<style>
  .slider-field {
    display: grid;
    gap: 6px;
    min-width: 0;
  }
  .slider-field.horizontal {
    grid-template-columns: minmax(0, 1fr) minmax(0, 2fr);
    align-items: center;
    gap: 12px;
  }
  .horizontal .controls {
    width: 100%;
    max-width: 32rem;
    justify-self: end;
  }
  @container (max-width: 420px) {
    .slider-field.horizontal {
      grid-template-columns: minmax(0, 1fr);
      gap: 6px;
    }
  }
  .heading {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  label {
    font-size: calc(12px * var(--text-scale, 1));
  }
  .slider-field:has(:global(input[type='range']:disabled)) .heading > label {
    opacity: 0.5;
  }
  .value-description {
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
  }
  .warning-slot {
    display: inline-grid;
    place-items: center;
    width: 16px;
    height: 16px;
    flex: 0 0 16px;
  }
  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px;
    min-width: 0;
  }
  .range-control {
    display: flex;
    align-items: center;
    flex: 1 1 100px;
    min-width: 0;
  }
  .number-control {
    flex: 0 1 150px;
    min-width: 110px;
  }
  .number-control.quiet {
    flex: 0 0 48px;
    min-width: 0;
  }
</style>
