<script lang="ts">
  import { onMount } from 'svelte';
  import { requestThumbnail, validThumbnail } from '../../lib/thumbnails';
  import type { ThumbnailPreview } from '../../../../shared/types';
  import Spinner from '../ui/feedback/Spinner.svelte';
  let {
    fileId,
    format,
    refreshPreview,
    retryToken = 0,
    onvisible,
    onpreview,
    onfailure
  }: {
    fileId: string;
    format: string;
    refreshPreview?: ThumbnailPreview | null;
    retryToken?: number;
    onvisible?: () => void;
    onpreview?: (preview: ThumbnailPreview) => void;
    onfailure?: (reason: string | null) => void;
  } = $props();
  let host: HTMLSpanElement;
  let source = $state<string | null>(null);
  let failed = $state(false);
  let generation = 0;
  let alive = false;
  async function load(): Promise<void> {
    const started = ++generation;
    failed = false;
    source = null;
    const result = await requestThumbnail(fileId);
    if (!alive || started !== generation) return;
    if (result.preview) onpreview?.(result.preview);
    source = result.preview?.dataUrl ?? null;
    failed = !source;
    onfailure?.(result.error ?? null);
  }
  $effect(() => {
    if (retryToken > 0) void load();
  });
  $effect(() => {
    if (validThumbnail(refreshPreview)) {
      generation++;
      source = refreshPreview.dataUrl;
      failed = false;
      onfailure?.(null);
    }
  });
  onMount(() => {
    alive = true;
    let requested = false;
    function loadOnce(): void {
      if (requested || validThumbnail(refreshPreview)) return;
      requested = true;
      void load();
    }
    const observer =
      typeof IntersectionObserver === 'undefined'
        ? undefined
        : new IntersectionObserver(
            (entries) => {
              if (entries.some((entry) => entry.isIntersecting)) {
                observer?.disconnect();
                onvisible?.();
                loadOnce();
              }
            },
            { rootMargin: '96px' }
          );
    if (observer) observer.observe(host);
    else {
      onvisible?.();
      loadOnce();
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
      decoding="async"
      onerror={() => {
        source = null;
        failed = true;
        onfailure?.('The generated thumbnail could not be displayed.');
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
    width: min(96px, 100%);
    height: 64px;
    min-height: 64px;
    max-height: 64px;
    flex-shrink: 0;
    overflow: hidden;
    color: var(--muted);
  }
  .thumbnail:not([data-preview='ready']) {
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
  }
  img {
    display: block;
    width: auto;
    height: auto;
    max-width: 100%;
    max-height: 100%;
    box-sizing: border-box;
    border: 1px solid var(--border);
    border-radius: 6px;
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
    font-size: max(11px, calc(11px * var(--text-scale, 1)));
    font-weight: 650;
    letter-spacing: 0.04em;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
