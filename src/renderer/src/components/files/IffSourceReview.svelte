<script lang="ts">
  import type { ColorInterpretation } from '../../../../shared/types';
  import type { SourceReviewPreview } from './SourceReviewDialog.svelte';
  import { validColorPreview } from '../../lib/thumbnails';
  import InterpretationComparison from './InterpretationComparison.svelte';
  import NoLagTooltipTrigger from '../ui/overlays/NoLagTooltipTrigger.svelte';
  import Spinner from '../ui/feedback/Spinner.svelte';

  let {
    choice,
    previews,
    busy,
    fileName,
    onselect
  }: {
    choice: ColorInterpretation;
    previews: SourceReviewPreview[];
    busy: boolean;
    fileName: string;
    onselect: (choice: ColorInterpretation) => void;
  } = $props();
  const id = $props.id();
  const choices = [
    { value: 'srgb', label: 'sRGB' },
    { value: 'linear-srgb', label: 'Linear sRGB' },
    { value: 'acescg', label: 'ACEScg' }
  ] as const;
  let referenceChoice = $state<ColorInterpretation>('linear-srgb');
  const displayedChoice = $derived(choices.some((item) => item.value === choice) ? choice : 'srgb');
  const selected = $derived(previews.find((item) => item.interpretation === displayedChoice));
  const comparisonChoice = $derived(
    referenceChoice !== displayedChoice
      ? referenceChoice
      : displayedChoice === 'srgb'
        ? 'linear-srgb'
        : 'srgb'
  );
  const reference = $derived(previews.find((item) => item.interpretation === comparisonChoice));
  const selectedLabel = $derived(choices.find((item) => item.value === displayedChoice)!.label);
  const referenceLabel = $derived(choices.find((item) => item.value === comparisonChoice)!.label);
  function select(value: ColorInterpretation): void {
    if (value !== displayedChoice) referenceChoice = displayedChoice;
    onselect(value);
  }
  function navigate(event: KeyboardEvent, index: number): void {
    let next: number;
    if (event.key === 'ArrowRight' || event.key === 'ArrowDown') next = (index + 1) % 3;
    else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') next = (index + 2) % 3;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = 2;
    else return;
    event.preventDefault();
    select(choices[next].value);
    document.getElementById(`${id}-${choices[next].value}`)?.focus();
  }
</script>

<section class="iff-review" aria-label="IFF color previews" aria-busy={busy}>
  {#if validColorPreview(selected?.preview)}
    <InterpretationComparison
      selected={selected.preview}
      reference={reference?.previewError || !validColorPreview(reference?.preview)
        ? null
        : reference.preview}
      {selectedLabel}
      {referenceLabel}
      {fileName}
    />
  {:else}
    <div class="preview-placeholder" role="status">
      {#if busy}<Spinner label="Rendering previews" size={24} />{/if}
      <span>
        {selected?.previewError || (busy ? 'Rendering previews…' : 'Preview unavailable')}
      </span>
    </div>
  {/if}
  <div class="choice-heading">
    <span>Color interpretation</span>
    <NoLagTooltipTrigger
      label="About IFF color previews"
      text="Choose the color space used to create this IFF. Drag the divider or use its arrow keys to compare with the previous selection. Display previews cannot establish the source color space; HDR is mapped for display."
    />
  </div>
  <fieldset disabled={busy}>
    <legend class="sr-only">Source color interpretation for this file</legend>
    {#each choices as option, index}
      {@const item = previews.find((entry) => entry.interpretation === option.value)}
      <label class="tile" class:selected={choice === option.value}>
        <input
          id={`${id}-${option.value}`}
          type="radio"
          name={`${id}-interpretation`}
          value={option.value}
          checked={choice === option.value}
          onchange={() => select(option.value)}
          onkeydown={(event) => navigate(event, index)}
        />
        <span class="tile-image">
          {#if validColorPreview(item?.preview)}
            <img src={item.preview.dataUrl} alt="" />
          {:else}<span>{busy ? 'Rendering…' : 'Unavailable'}</span>{/if}
        </span>
        <span class="tile-label">{option.label}</span>
      </label>
    {/each}
  </fieldset>
  {#if selected?.previewError && validColorPreview(selected.preview)}
    <p class="preview-error" role="alert">{selected.previewError}</p>
  {/if}
</section>

<style>
  .iff-review {
    display: grid;
    gap: 10px;
  }
  .preview-placeholder {
    height: clamp(220px, 44dvh, 520px);
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 10px;
    border: 1px solid var(--border);
    border-radius: 8px;
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
    padding: 16px;
    box-sizing: border-box;
    overflow-wrap: anywhere;
  }
  .choice-heading {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: calc(12px * var(--text-scale, 1));
  }
  fieldset {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
    padding: 0;
    margin: 0;
    border: 0;
    min-width: 0;
  }
  .tile {
    position: relative;
    display: grid;
    overflow: hidden;
    border: 2px solid var(--border);
    border-radius: 7px;
    cursor: pointer;
    min-width: 0;
  }
  .tile.selected {
    border-color: var(--accent-secondary);
    background: var(--hover);
  }
  .tile:has(input:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
  }
  .tile:has(input:disabled) {
    cursor: wait;
  }
  input,
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }
  .tile-image {
    display: grid;
    place-items: center;
    height: clamp(65px, 12dvh, 130px);
    background: repeating-conic-gradient(#7773 0% 25%, transparent 0% 50%) 0 0 / 12px 12px;
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
  }
  img {
    width: 100%;
    height: 100%;
    object-fit: contain;
    min-height: 0;
  }
  .tile-label {
    padding: 5px;
    text-align: center;
    font-size: calc(12px * var(--text-scale, 1));
    font-weight: 600;
  }
  .preview-error {
    color: var(--danger);
    margin: 0;
    font-size: calc(12px * var(--text-scale, 1));
  }
</style>
