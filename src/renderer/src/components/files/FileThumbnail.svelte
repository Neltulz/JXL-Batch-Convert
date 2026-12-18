<script lang="ts">
  import { onMount } from 'svelte';
  import { requestThumbnail, validThumbnail } from '../../lib/thumbnails';
  import type { ThumbnailPreview } from '../../../../shared/types';
  import Spinner from '../ui/feedback/Spinner.svelte';
  let {
    fileId,
    format,
    refreshPreview,
    onvisible,
    onpreview
  }: {
    fileId: string;
    format: string;
    refreshPreview?: ThumbnailPreview | null;
    onvisible?: () => void;
    onpreview?: (preview: ThumbnailPreview) => void;
  } = $props();
  let host: HTMLSpanElement;
  let source = $state<string | null>(null);
  let failed = $state(false);
  let generation = 0;
  $effect(() => {
    if (validThumbnail(refreshPreview)) {
      generation++;
      source = refreshPreview.dataUrl;
      failed = false;
    }
  });
  onMount(() => {
    let alive = true;
    let requested = false;
    async function load(): Promise<void> {
      if (requested || validThumbnail(refreshPreview)) return;
      requested = true;
      const started = generation;
      const result = await requestThumbnail(fileId);
      if (result) onpreview?.(result);
      if (alive && started === generation) {
        source = result?.dataUrl ?? null;
        failed = !source;
      }
    }
    const observer =
      typeof IntersectionObserver === 'undefined'
        ? undefined
        : new IntersectionObserver(
            (entries) => {
              if (entries.some((entry) => entry.isIntersecting)) {
                observer?.disconnect();
                onvisible?.();
                void load();
              }
            },
            { rootMargin: '96px' }
          );
    if (observer) observer.observe(host);
    else {
      onvisible?.();
      void load();
    }
    return () => {
      alive = false;
      observer?.disconnect();
    };
  });
</script>

<span
  bind:this={host}
  class="thumbnail"
  aria-hidden="true"
  data-preview={failed ? 'unavailable' : source ? 'ready' : 'pending'}
>
  {#if source}<img
      src={source}
      alt=""
      width="96"
      height="64"
      decoding="async"
      onerror={() => {
        source = null;
        failed = true;
      }}
    />
  {:else if failed}<svg viewBox="0 0 24 24">
      <path d="M4 4h16v16H4zM4 17l5-5 4 4 3-3 4 4" /><circle cx="15.5" cy="8.5" r="1.5" />
    </svg>
    <span class="format">{format}</span>
  {:else}<Spinner label="Loading preview" size={24} />{/if}
</span>

<style>
  .thumbnail {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 3px;
    width: 96px;
    height: 64px;
    aspect-ratio: 3 / 2;
    flex-shrink: 0;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--muted);
    background: var(--bg);
  }
  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
    background-color: color-mix(in srgb, var(--text) 22%, var(--bg));
    background-image: conic-gradient(
      color-mix(in srgb, var(--text) 38%, var(--bg)) 25%,
      transparent 0 50%,
      color-mix(in srgb, var(--text) 38%, var(--bg)) 0 75%,
      transparent 0
    );
    background-size: 12px 12px;
  }
  svg {
    width: 25px;
    height: 25px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.3;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .format {
    max-width: 100%;
    padding: 0 3px;
    font-size: calc(11px * var(--text-scale, 1));
    font-weight: 650;
    letter-spacing: 0.04em;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
