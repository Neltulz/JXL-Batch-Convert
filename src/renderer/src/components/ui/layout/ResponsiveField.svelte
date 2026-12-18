<script lang="ts">
  import type { Snippet } from 'svelte';
  import NoLagTooltipTrigger from '../overlays/NoLagTooltipTrigger.svelte';
  import ResetIcon from '../controls/ResetIcon.svelte';
  import type { TooltipContent } from '../overlays/no-lag-tooltip';

  type Columns = 'balanced' | 'label-narrow' | 'control-narrow';
  const presets: Record<Columns, [string, string]> = {
    balanced: ['1fr', '1fr'],
    'label-narrow': ['1fr', '2fr'],
    'control-narrow': ['2fr', '1fr']
  };
  const generatedId = $props.id();
  let {
    label,
    help,
    helpLabel,
    onreset,
    resetDisabled = false,
    id = generatedId,
    columns = 'label-narrow',
    labelWidth,
    controlWidth,
    children
  }: {
    label: string;
    help?: TooltipContent;
    helpLabel?: string;
    onreset?: () => void;
    resetDisabled?: boolean;
    id?: string;
    columns?: Columns;
    labelWidth?: string;
    controlWidth?: string;
    children: Snippet<[{ id: string }]>;
  } = $props();
</script>

<div class="field-container">
  <div
    class="field-row"
    style:--label-width={labelWidth ?? presets[columns][0]}
    style:--control-width={controlWidth ?? presets[columns][1]}
  >
    <div class="field-label">
      <label for={id}>{label}</label>
      {#if help}<NoLagTooltipTrigger text={help} label={helpLabel ?? `About ${label}`} />{/if}
      <ResetIcon {label} disabled={resetDisabled} {onreset} />
    </div>
    <div class="control">{@render children({ id })}</div>
  </div>
</div>

<style>
  .field-container {
    min-width: 0;
  }
  .field-row {
    display: grid;
    grid-template-columns: minmax(0, var(--label-width)) minmax(0, var(--control-width));
    align-items: center;
    gap: var(--row-space);
  }
  .field-label {
    display: flex;
    align-items: center;
    gap: var(--field-gap);
  }
  label {
    font-size: calc(12px * var(--text-scale, 1));
    text-align: left;
  }
  .field-row:has(
      .control
        :global(:is(input:disabled, textarea:disabled, select:disabled, button[role='combobox']:disabled))
    )
    .field-label
    > label {
    opacity: 0.5;
  }
  .control {
    display: flex;
    justify-content: flex-end;
    min-width: 0;
    width: 100%;
    justify-self: end;
  }
  .control > :global(.select-host),
  .control > :global(.input-frame) {
    width: 100%;
  }
  .control > :global(.input-frame) {
    max-width: 24rem;
  }
  .control > :global(.select-host.fit-options) {
    width: max-content;
    max-width: 100%;
  }
  @container (max-width: 420px) {
    .field-row {
      grid-template-columns: minmax(0, 1fr);
      gap: var(--field-gap);
    }
  }
</style>
