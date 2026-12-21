<script lang="ts">
  interface DragPreviewFile { id: string; name: string; format: string; thumbnail?: string }
  let { files, total, offset = { x: 0, y: 0 } }: { files: DragPreviewFile[]; total: number; offset?: { x: number; y: number } } = $props();
</script>

<div class="drag-preview" aria-hidden="true" style:left={`${offset.x}px`} style:top={`${offset.y}px`}>
  <div class="caption">{total === 1 ? 'Moving 1 file' : `Moving ${total} files`}</div>
  <div class="tiles">
    {#each files as file (file.id)}
      <div class="tile">
        <div class="thumbnail">
          {#if file.thumbnail}<img src={file.thumbnail} alt="" />{:else}<span>{file.format}</span>{/if}
        </div>
        <span class="name">{file.name}</span>
      </div>
    {/each}
    {#if total > files.length}<div class="more">+{total - files.length} more</div>{/if}
  </div>
</div>

<style>
  .drag-preview { position: relative; width: min(320px, calc(100vw - 24px)); box-sizing: border-box; padding: 7px; border: 1px solid var(--accent-secondary); border-radius: 8px; background: var(--panel); color: var(--text); box-shadow: 0 8px 24px #0008; pointer-events: none; transform: scale(.75); transform-origin: top left; animation: collect-preview 220ms ease-out both; }
  @keyframes collect-preview { from { opacity: 0; transform: scale(.62); } to { opacity: 1; transform: scale(.75); } }
  @media (prefers-reduced-motion: reduce) { .drag-preview { animation: none; } }
  .caption { padding: 0 2px 6px; font-size: 12px; font-weight: 650; }
  .tiles { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 5px; }
  .tile { min-width: 0; padding: 3px; border: 1px solid var(--border); border-radius: 5px; background: var(--bg); }
  .thumbnail { height: 38px; display: flex; align-items: center; justify-content: center; overflow: hidden; border-radius: 3px; color: var(--muted); font-size: 11px; font-weight: 650; }
  .thumbnail img { display: block; max-width: 100%; max-height: 100%; object-fit: contain; }
  .name { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 10px; }
  .more { display: grid; place-items: center; min-height: 58px; border: 1px solid var(--border); border-radius: 5px; color: var(--muted); font-size: 11px; }
</style>
