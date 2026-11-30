<script lang="ts">
  import { onMount } from 'svelte';
  import { requestThumbnail } from '../../lib/thumbnails';
  let { fileId, format }: { fileId: string; format: string } = $props();
  let host: HTMLSpanElement;
  let source = $state<string | null>(null);
  let failed = $state(false);
  onMount(() => {
    let alive = true;
    let requested = false;
    async function load(): Promise<void> {
      if (requested) return;
      requested = true;
      const result = await requestThumbnail(fileId);
      if (alive) {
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
                void load();
              }
            },
            { rootMargin: '96px' }
          );
    if (observer) observer.observe(host);
    else void load();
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
  title={failed ? 'Preview unavailable' : 'Display preview'}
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
  {:else}<svg viewBox="0 0 24 24">
      <path d="M4 4h16v16H4zM4 17l5-5 4 4 3-3 4 4" /><circle cx="15.5" cy="8.5" r="1.5" />
    </svg>
    <span class="format">{format}</span>{/if}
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
    object-fit: cover;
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
    font-size: 9px;
    font-weight: 650;
    letter-spacing: 0.04em;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
