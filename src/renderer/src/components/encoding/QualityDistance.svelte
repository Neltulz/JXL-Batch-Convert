<script lang="ts">
  import { onMount } from 'svelte';
  import SettingsGroup from '../ui/layout/SettingsGroup.svelte';
  import SettingsRow from '../ui/layout/SettingsRow.svelte';
  import { distanceFromQuality, qualityFromDistance } from '../../../../shared/quality';
  import NumberInput from '../ui/controls/NumberInput.svelte';
  import RangeSlider from '../ui/controls/RangeSlider.svelte';
  import ResetIcon from '../ui/controls/ResetIcon.svelte';
  import { noLagTooltip } from '../ui/overlays/no-lag-tooltip';
  import { qualityShortcutHelp } from './quality-shortcut-help';
  import { qualityGradient } from './quality-gradient';
  import { distanceAtIndicator, shortcutIndicator } from './shortcut-indicator';
  import {
    MAX_SLIDER_DISTANCE,
    MIN_SLIDER_QUALITY,
    qualityRecommendationColor,
    positionFromQuality,
    qualityFromPosition,
    snapDistance
  } from './quality-slider';
  const id = $props.id();
  let {
    distance,
    defaultDistance,
    disabled = false,
    onchange
  }: {
    distance: number;
    defaultDistance: number;
    disabled?: boolean;
    onchange: (distance: number) => void;
  } = $props();
  let draft = $state<number | null>(null);
  let snappedDistance = $state<number | null>(null);
  let dragging = false;
  let animatePreset = $state(false);
  let animationTimer: ReturnType<typeof setTimeout> | undefined;
  const presets = [
    { label: 'Very small', shortLabel: 'V. small', distance: 5 },
    { label: 'Smaller', shortLabel: 'Smaller', distance: 3 },
    { label: 'Compact', shortLabel: 'Compact', distance: 2 },
    { label: 'Balanced', shortLabel: 'Balanced', distance: 1.5 },
    { label: 'High', shortLabel: 'High', distance: 1 },
    { label: 'Very high', shortLabel: 'V. high', distance: 0.5 },
    { label: 'Near lossless', shortLabel: 'N. Loss', distance: 0.1, snapRadius: 3 },
    { label: 'Lossless', shortLabel: 'Lossless', distance: 0 }
  ];
  let group: HTMLDivElement;
  let arrowX = $state<number | null>(null);
  let gradient = $state<string | undefined>();
  let gradientGeometry = '';
  let arrowFrame = 0;
  let arrowPointer = $state<number | null>(null);
  const shownDistance = $derived(
    draft === null ? distance : (snappedDistance ?? distanceFromQuality(draft))
  );
  const shownQuality = $derived(draft ?? qualityFromDistance(distance));
  const sliderPosition = $derived(
    shownDistance >= MAX_SLIDER_DISTANCE ? 0 : positionFromQuality(shownQuality)
  );
  const qualityColor = $derived(qualityRecommendationColor(shownDistance));
  const selectedPreset = $derived(
    presets.find((preset) => Math.abs(preset.distance - shownDistance) < 1e-9)
  );
  function arrowAnchors(): { distance: number; x: number }[] {
    if (!group) return [];
    const groupLeft = group.getBoundingClientRect().left;
    return presets.flatMap((preset, index) => {
      const rect = group
        .querySelector<HTMLElement>(`[data-shortcut-index="${index}"]`)
        ?.getBoundingClientRect();
      return rect && rect.width > 0
        ? [{ distance: preset.distance, x: rect.left - groupLeft + rect.width / 2 }]
        : [];
    });
  }
  function scheduleArrow(distance: number): void {
    if (arrowFrame) cancelAnimationFrame(arrowFrame);
    arrowFrame = requestAnimationFrame(() => {
      arrowFrame = 0;
      const anchors = arrowAnchors();
      arrowX = shortcutIndicator(distance, anchors);
      const width = group?.getBoundingClientRect().width ?? 0;
      const geometry = JSON.stringify([width, anchors]);
      if (geometry !== gradientGeometry) {
        gradientGeometry = geometry;
        gradient = qualityGradient(anchors, width);
      }
    });
  }
  $effect(() => {
    const currentDistance = shownDistance;
    scheduleArrow(currentDistance);
    return () => {
      if (arrowFrame) cancelAnimationFrame(arrowFrame);
      arrowFrame = 0;
    };
  });
  onMount(() => {
    let alive = true;
    const measure = (): void => {
      if (!alive || !group) return;
      scheduleArrow(shownDistance);
    };
    const observer = new ResizeObserver(measure);
    observer.observe(group);
    measure();
    void document.fonts?.ready.then(measure);
    return () => {
      alive = false;
      observer.disconnect();
      clearTimeout(animationTimer);
      if (arrowFrame) cancelAnimationFrame(arrowFrame);
    };
  });
  // Preserve tiny nonzero distances so they never look like lossless zero.
  const displayedDistance = $derived(
    shownDistance > 0 && shownDistance < 0.005
      ? Number(shownDistance.toPrecision(12))
      : Number(shownDistance.toFixed(2))
  );
  const displayedQuality = $derived(Number(shownQuality.toFixed(2)));
  function valid(input: HTMLInputElement): boolean {
    return input.value !== '' && input.validity.valid && Number.isFinite(input.valueAsNumber);
  }
  function applyDistance(next: number, fromPreset = false): void {
    clearTimeout(animationTimer);
    animatePreset = fromPreset;
    if (fromPreset)
      animationTimer = setTimeout(() => {
        animatePreset = false;
      }, 300);
    draft = null;
    snappedDistance = null;
    onchange(next);
  }
  function moveArrow(clientX: number): void {
    const next = distanceAtIndicator(clientX - group.getBoundingClientRect().left, arrowAnchors());
    if (next === null) return;
    const position =
      next >= MAX_SLIDER_DISTANCE ? 0 : positionFromQuality(qualityFromDistance(next));
    const snapped = snapDistance(position, presets);
    snappedDistance = snapped ?? next;
    draft = qualityFromDistance(snappedDistance);
  }
  function arrowKey(event: KeyboardEvent): void {
    if (disabled) return;
    let next: number;
    if (event.key === 'ArrowLeft' || event.key === 'ArrowDown')
      next = Math.min(5, shownDistance + 0.1);
    else if (event.key === 'ArrowRight' || event.key === 'ArrowUp')
      next = Math.max(0, shownDistance - 0.1);
    else if (event.key === 'Home') next = 5;
    else if (event.key === 'End') next = 0;
    else return;
    event.preventDefault();
    applyDistance(Number(next.toFixed(3)));
  }
</script>

<SettingsGroup
  title="Quality"
  onreset={distance !== defaultDistance ? () => applyDistance(defaultDistance) : undefined}
  resetDisabled={disabled}
>
  <SettingsRow>
    <div class="quality-presets">
      <div
        class="preset-buttons"
        role="group"
        aria-label="Quality shortcuts"
        bind:this={group}
        style:--quality-gradient={gradient}
      >
        {#each presets as preset, index}
          <span
            class="preset-item"
            data-shortcut-index={index}
            class:recommended={preset.distance === 1}
            class:lossless={preset.distance === 0}
            class:last={index === presets.length - 1}
          >
            <button
              type="button"
              {disabled}
              aria-pressed={selectedPreset?.distance === preset.distance}
              aria-label={preset.label}
              use:noLagTooltip={qualityShortcutHelp(preset.distance, preset.label)}
              onclick={() => applyDistance(preset.distance, true)}
            >
              <span class="preset-label full-label" aria-hidden="true">{preset.label}</span>
              <span class="preset-label short-label" aria-hidden="true">{preset.shortLabel}</span>
              {#if preset.distance === 1}<span class="recommendation-star" aria-hidden="true">
                  ★
                </span>{/if}
              {#if preset.distance === 0}<span class="lossless-warning" aria-hidden="true">
                  ⚠
                </span>{/if}
            </button>
          </span>
        {/each}
        {#if arrowX !== null}<span
            class="shortcut-value"
            class:animate={animatePreset && arrowPointer === null && draft === null}
            aria-hidden="true"
            style:left={`clamp(min(70px, 50%), ${arrowX}px, max(50%, calc(100% - 70px)))`}
          >
            D {displayedDistance} · Q ~{displayedQuality}%
          </span>
          <div
            class="shortcut-arrow"
            class:animate={animatePreset && arrowPointer === null && draft === null}
            role="slider"
            tabindex={disabled ? -1 : 0}
            aria-label="Adjust quality using preset indicator"
            aria-disabled={disabled}
            aria-valuemin={MIN_SLIDER_QUALITY}
            aria-valuemax="100"
            aria-valuenow={Math.max(MIN_SLIDER_QUALITY, displayedQuality)}
            aria-valuetext={`Distance ${displayedDistance}, approximate quality ${displayedQuality} percent`}
            style:left={`${arrowX}px`}
            onkeydown={arrowKey}
            onpointerdown={(event) => {
              if (disabled || event.button !== 0) return;
              event.preventDefault();
              animatePreset = false;
              arrowPointer = event.pointerId;
              event.currentTarget.setPointerCapture(event.pointerId);
              moveArrow(event.clientX);
            }}
            onpointermove={(event) => {
              if (!disabled && event.pointerId === arrowPointer) moveArrow(event.clientX);
            }}
            onpointerup={(event) => {
              if (event.pointerId !== arrowPointer) return;
              if (disabled) {
                arrowPointer = null;
                draft = null;
                snappedDistance = null;
                return;
              }
              moveArrow(event.clientX);
              arrowPointer = null;
              if (snappedDistance !== null) applyDistance(snappedDistance);
            }}
            onpointercancel={(event) => {
              if (event.pointerId !== arrowPointer) return;
              arrowPointer = null;
              draft = null;
              snappedDistance = null;
            }}
          ></div>{/if}
      </div>
    </div>
    <div class="quality-distance">
      <div class="number-field">
        <div class="value-line">
          <button
            type="button"
            class="value-help"
            aria-label="About approximate quality"
            use:noLagTooltip={{
              heading: 'Approximate quality',
              text: 'This JPEG-style scale is only an estimate. Quality 100 can still lose content if bit depth, transparency, or hidden colors are changed.',
              footer: `Recommended starting point: High (~${qualityFromDistance(defaultDistance)}%).`,
              tone: 'positive'
            }}
          >
            Quality
          </button>
          <ResetIcon visible={distance !== defaultDistance}
              label="Quality"
              {disabled}
              onreset={() => applyDistance(defaultDistance)} />
          <div class="value-input">
            <NumberInput
              id={`${id}-quality`}
              aria-label="Quality (approximate)"
              quiet
              flyoutPlacement="bottom"
              min={0}
              max={100}
              step="any"
              stepAmount={0.1}
              {disabled}
              value={displayedQuality}
              resetValue={qualityFromDistance(defaultDistance)}
              onblur={(event) => {
                if (event.currentTarget.value === '' && !event.currentTarget.validity.badInput) {
                  event.currentTarget.value = String(qualityFromDistance(defaultDistance));
                  applyDistance(defaultDistance);
                }
              }}
              onchange={(event) => {
                if (valid(event.currentTarget))
                  applyDistance(distanceFromQuality(event.currentTarget.valueAsNumber));
              }}
            />
          </div>
        </div>
      </div>
      <div class="slider-field">
        <RangeSlider
          id={`${id}-slider`}
          aria-label="Quality / distance"
          min={0}
          max={100}
          step={0.1}
          {disabled}
          value={sliderPosition}
          color={qualityColor}
          aria-valuetext={`Approximate quality ${displayedQuality}, distance ${displayedDistance}`}
          onpointerdown={() => {
            animatePreset = false;
            dragging = true;
          }}
          onpointerup={() => {
            dragging = false;
          }}
          onpointercancel={() => {
            dragging = false;
          }}
          oninput={(event) => {
            animatePreset = false;
            const position = event.currentTarget.valueAsNumber;
            snappedDistance = dragging ? snapDistance(position, presets) : null;
            draft =
              snappedDistance === null
                ? qualityFromPosition(position)
                : qualityFromDistance(snappedDistance);
          }}
          onchange={(event) => {
            if (Number.isFinite(event.currentTarget.valueAsNumber))
              onchange(
                snappedDistance ??
                  (event.currentTarget.valueAsNumber <= 0
                    ? MAX_SLIDER_DISTANCE
                    : distanceFromQuality(qualityFromPosition(event.currentTarget.valueAsNumber)))
              );
            draft = null;
            snappedDistance = null;
          }}
        />
        <div class="ends"><span>Smaller files</span><span>Higher quality</span></div>
      </div>
      <div class="number-field distance-field">
        <div class="value-line">
          <div class="value-input">
            <NumberInput
              id={`${id}-distance`}
              aria-label="Distance"
              quiet
              flyoutPlacement="bottom"
              min={0}
              max={25}
              step="any"
              stepAmount={0.1}
              {disabled}
              value={displayedDistance}
              resetValue={defaultDistance}
              onblur={(event) => {
                if (event.currentTarget.value === '' && !event.currentTarget.validity.badInput) {
                  event.currentTarget.value = String(defaultDistance);
                  applyDistance(defaultDistance);
                }
              }}
              onchange={(event) => {
                if (valid(event.currentTarget)) applyDistance(event.currentTarget.valueAsNumber);
              }}
            />
          </div>
          <button
            type="button"
            class="value-help"
            aria-label="About distance"
            use:noLagTooltip={{
              heading: 'Distance',
              text: 'Lower values preserve more image detail. At 0, decoded pixels are lossless at the selected precision; other settings can still discard content.',
              footer: `Recommended starting point: ${defaultDistance} (High).`,
              tone: 'positive'
            }}
          >
            Distance
          </button>
          <ResetIcon visible={distance !== defaultDistance}
              label="Distance"
              {disabled}
              onreset={() => applyDistance(defaultDistance)} />
        </div>
      </div>
    </div>
  </SettingsRow>
</SettingsGroup>

<style>
  .quality-presets {
    display: grid;
    position: relative;
    gap: 7px;
    margin-bottom: 12px;
  }
  .preset-buttons {
    display: flex;
    position: relative;
    flex-wrap: nowrap;
    align-items: center;
    width: 100%;
    min-width: 0;
    padding-top: 30px;
  }
  .preset-buttons::before {
    content: '';
    position: absolute;
    inset: 30px 0 0;
    border-radius: 6px;
    background: var(
      --quality-gradient,
      linear-gradient(to right, hsl(0 75% 48%), hsl(120 75% 48%), hsl(15 75% 48%))
    );
    pointer-events: none;
  }
  .preset-item {
    display: inline-flex;
    flex: 1 1 0;
    min-width: 0;
    align-items: center;
    position: relative;
    z-index: 1;
  }
  .preset-item + .preset-item {
    margin-left: -1px;
  }
  .recommendation-star {
    position: absolute;
    top: 50%;
    left: calc(50% + 5px);
    transform: translateY(-50%);
    z-index: 2;
    color: var(--accent-secondary);
    font: 600 11px/1 sans-serif;
    text-shadow: 0 1px 3px #000b;
    pointer-events: none;
  }
  .lossless-warning {
    position: absolute;
    top: 50%;
    left: calc(50% + 14px);
    transform: translateY(-50%);
    z-index: 2;
    color: #e6ad3c;
    font: 600 11px/1 sans-serif;
    text-shadow: 0 1px 3px #000b;
    pointer-events: none;
  }
  .recommended .preset-label,
  .lossless .preset-label {
    position: relative;
    left: -8px;
  }
  .shortcut-arrow.animate,
  .shortcut-value.animate {
    transition: left 220ms ease;
  }
  @media (prefers-reduced-motion: reduce) {
    .shortcut-arrow.animate,
    .shortcut-value.animate {
      transition: none;
    }
  }
  .shortcut-arrow {
    position: absolute;
    top: 14px;
    transform: translateX(-50%);
    width: 22px;
    height: 16px;
    cursor: ew-resize;
    touch-action: none;
    z-index: 3;
  }
  .shortcut-arrow::after {
    content: '';
    display: block;
    width: 0;
    height: 0;
    border-left: 5px solid transparent;
    border-right: 5px solid transparent;
    border-top: 7px solid var(--accent-secondary);
    margin: 5px auto 0;
  }
  .shortcut-arrow:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .shortcut-value {
    position: absolute;
    top: 0;
    transform: translateX(-50%);
    color: var(--muted);
    font-size: calc(11px * var(--text-scale, 1));
    white-space: nowrap;
    pointer-events: none;
  }
  .preset-buttons button {
    width: 100%;
    padding: 5px 2px;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    border: 1px solid var(--border);
    border-radius: 0;
    color: var(--text);
    background: color-mix(in srgb, var(--panel) 75%, transparent);
    font: inherit;
    font-size: calc(11px * var(--text-scale, 1));
  }
  .preset-label {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .short-label {
    display: none;
  }
  @container (max-width: 850px) {
    .full-label {
      display: none;
    }
    .short-label {
      display: block;
    }
  }
  @container (max-width: 600px) {
    .preset-item[data-shortcut-index='1'],
    .preset-item[data-shortcut-index='2'] {
      display: none;
    }
    .recommendation-star,
    .lossless-warning {
      display: none;
    }
    .recommended .preset-label,
    .lossless .preset-label {
      left: 0;
    }
  }
  @container (max-width: 450px) {
    .preset-item[data-shortcut-index='3'],
    .preset-item[data-shortcut-index='5'] {
      display: none;
    }
  }
  @container (max-width: 300px) {
    .preset-item[data-shortcut-index='6'] {
      display: none;
    }
  }
  .preset-item:first-child button {
    border-radius: 6px 0 0 6px;
  }
  .preset-item.last button {
    border-radius: 0 6px 6px 0;
  }
  .preset-item:has(button[aria-pressed='true']),
  .preset-item:focus-within {
    z-index: 2;
  }
  .preset-buttons button[aria-pressed='true'] {
    border-color: var(--text);
    background: color-mix(in srgb, var(--panel) 55%, transparent);
  }
  .preset-buttons .preset-item:hover button:enabled {
    background: color-mix(in srgb, var(--panel) 48%, transparent);
  }
  .preset-buttons button:disabled {
    opacity: 0.5;
  }
  .preset-buttons button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .quality-distance {
    display: flex;
    flex-wrap: wrap;
    align-items: start;
    gap: 12px;
    min-width: 0;
  }
  .number-field {
    flex: 1 1 145px;
    min-width: 125px;
    max-width: 180px;
  }
  .value-line {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    font-size: calc(12px * var(--text-scale, 1));
    color: var(--muted);
  }
  .distance-field .value-line {
    justify-content: flex-end;
  }
  .value-input {
    flex: 0 0 max(56px, 7.5ch);
    min-width: max(56px, 7.5ch);
  }
  .value-input :global(input) {
    text-align: center;
    padding-inline: 4px;
  }
  .value-input :global(.input-frame.quiet input) {
    transform: none;
  }
  .value-help {
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: help;
  }
  .value-help:hover:enabled {
    background: transparent;
    color: var(--text);
  }
  .slider-field {
    padding-top: 10px;
    flex: 3 1 160px;
    min-width: 120px;
    display: grid;
    gap: 6px;
  }
  .ends {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    color: var(--muted);
    font-size: calc(11px * var(--text-scale, 1));
  }
</style>
