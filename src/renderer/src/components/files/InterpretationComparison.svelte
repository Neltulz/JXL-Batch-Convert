<script lang="ts">
  import type { ThumbnailPreview } from '../../../../shared/types';
  let {
    selected,
    reference,
    selectedLabel,
    referenceLabel,
    fileName
  }: {
    selected: ThumbnailPreview;
    reference?: ThumbnailPreview | null;
    selectedLabel: string;
    referenceLabel: string;
    fileName: string;
  } = $props();
  let position = $state(50);
</script>

<div class="comparison" style={`--split: ${position}%`}>
  <img
    class="selected"
    class:split={!!reference}
    src={selected.dataUrl}
    alt={`${fileName}: ${selectedLabel}`}
  />
  {#if reference}
    <img
      class="reference"
      src={reference.dataUrl}
      alt={`${fileName}: ${referenceLabel} comparison`}
    />
    <span class="image-label reference-label">{referenceLabel}</span>
    <span class="image-label selected-label">{selectedLabel}</span>
    <span class="divider" aria-hidden="true"><span>↔</span></span>
    <input
      type="range"
      min="0"
      max="100"
      step="1"
      bind:value={position}
      aria-label={`Compare ${referenceLabel} with ${selectedLabel}`}
      aria-valuetext={`${position}% ${referenceLabel}, ${100 - position}% ${selectedLabel}`}
    />
  {:else}
    <span class="image-label selected-label">{selectedLabel}</span>
  {/if}
</div>

<style>
  .comparison {
    position: relative;
    height: clamp(220px, 44dvh, 520px);
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: repeating-conic-gradient(#7773 0% 25%, transparent 0% 50%) 0 0 / 16px 16px;
  }
  img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
    user-select: none;
    pointer-events: none;
  }
  .reference {
    clip-path: inset(0 calc(100% - var(--split)) 0 0);
  }
  .selected.split {
    clip-path: inset(0 0 0 var(--split));
  }
  .image-label {
    position: absolute;
    top: 10px;
    padding: 2px 7px;
    border-radius: 4px;
    color: white;
    background: #000b;
    font-size: calc(12px * var(--text-scale, 1));
    pointer-events: none;
  }
  .reference-label {
    left: 10px;
  }
  .selected-label {
    right: 10px;
  }
  .divider {
    position: absolute;
    inset-block: 0;
    left: var(--split);
    width: 2px;
    transform: translateX(-50%);
    background: white;
    box-shadow: 0 0 3px #000;
    pointer-events: none;
  }
  .divider span {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    display: grid;
    place-items: center;
    width: 30px;
    height: 36px;
    border: 1px solid white;
    border-radius: 6px;
    color: white;
    background: #222c;
  }
  input {
    position: absolute;
    inset: 0 -15px;
    width: calc(100% + 30px);
    height: 100%;
    margin: 0;
    opacity: 0;
    cursor: ew-resize;
    appearance: none;
  }
  input::-webkit-slider-thumb {
    appearance: none;
    width: 30px;
    height: 36px;
  }
  input::-moz-range-thumb {
    width: 30px;
    height: 36px;
  }
  .comparison:has(input:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 3px;
  }
</style>
