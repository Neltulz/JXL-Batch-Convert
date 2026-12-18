<script lang="ts">
  import type { Snippet } from 'svelte';
  import NoLagTooltipTrigger from '../overlays/NoLagTooltipTrigger.svelte';
  import type { TooltipContent } from '../overlays/no-lag-tooltip';
  const generatedId = $props.id();
  let {
    label,
    hint,
    help,
    error,
    id = generatedId,
    children
  }: {
    label: string;
    hint?: string;
    help?: TooltipContent;
    error?: string;
    id?: string;
    children: Snippet<
      [{ id: string; 'aria-describedby': string | undefined; 'aria-invalid': boolean | undefined }]
    >;
  } = $props();
</script>

<div class="field">
  <div class="field-label">
    <label for={id}>{label}</label>
    {#if help}<NoLagTooltipTrigger text={help} label={`About ${label}`} />{/if}
  </div>
  {@render children({
    id,
    'aria-describedby': error ? `${id}-error` : hint ? `${id}-hint` : undefined,
    'aria-invalid': error ? true : undefined
  })}
  {#if error}<span id={`${id}-error`} class="error" role="alert">{error}</span>{:else if hint}<span
      id={`${id}-hint`}
      class="hint"
    >
      {hint}
    </span>{/if}
</div>

<style>
  .field {
    display: grid;
    align-content: start;
    gap: 6px;
    min-width: 0;
  }
  label {
    color: var(--text);
    font-size: calc(12px * var(--text-scale, 1));
  }
  .field-label {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .field:has(
      :global(:is(input:disabled, textarea:disabled, select:disabled, button[role='combobox']:disabled))
    )
    .field-label
    > label {
    opacity: 0.5;
  }
  .hint,
  .error {
    font-size: calc(12px * var(--text-scale, 1));
    line-height: 1.5;
    margin: 0;
  }
  .hint {
    color: var(--muted);
  }
  .error {
    color: var(--danger);
  }
</style>
