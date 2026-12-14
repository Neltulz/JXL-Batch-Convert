<script lang="ts">
  import ResponsiveField from '../layout/ResponsiveField.svelte';
  import type { TooltipContent } from '../overlays/no-lag-tooltip';
  import Select from './Select.svelte';
  import NumberInput from './NumberInput.svelte';
  type Preset = { value: number; label: string };
  let {
    label,
    help,
    value,
    presets,
    min,
    max,
    defaultValue,
    onchange
  }: {
    label: string;
    help: TooltipContent;
    value: number;
    presets: readonly Preset[];
    min: number;
    max: number;
    defaultValue: number;
    onchange: (value: number) => void;
  } = $props();
  let customSelected = $state(false);
  const isPreset = $derived(presets.some((preset) => preset.value === value));
  const selection = $derived(customSelected || !isPreset ? 'custom' : String(value));
</script>

<ResponsiveField
  {label}
  {help}
  onreset={value !== defaultValue
    ? () => {
        customSelected = false;
        onchange(defaultValue);
      }
    : undefined}
>
  {#snippet children(attributes)}
    <div class="preset-number">
      <Select
        {...attributes}
        fitOptions
        value={selection}
        onchange={(event) => {
          const next = event.currentTarget.value;
          customSelected = next === 'custom';
          if (next !== 'custom') onchange(Number(next));
        }}
      >
        {#each presets as preset}<option value={String(preset.value)}>{preset.label}</option>{/each}
        <option value="custom">Custom…</option>
      </Select>
      {#if selection === 'custom'}
        <NumberInput
          aria-label={`Custom ${label}`}
          {min}
          {max}
          step={1}
          {value}
          resetValue={defaultValue}
          required
          onchange={(event) => {
            const input = event.currentTarget;
            if (input.validity.valid && Number.isFinite(input.valueAsNumber))
              onchange(input.valueAsNumber);
          }}
        />
      {/if}
    </div>
  {/snippet}
</ResponsiveField>

<style>
  .preset-number {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    min-width: 0;
    width: 100%;
  }
  .preset-number :global(.input-frame) {
    width: min(12rem, 100%);
  }
</style>
