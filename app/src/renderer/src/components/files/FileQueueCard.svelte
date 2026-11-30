<script lang="ts">
  import type { InputFile } from '../../../../shared/types';
  import { bytes } from '../../lib/format';
  import IconButton from '../ui/controls/IconButton.svelte';
  import Badge from '../ui/feedback/Badge.svelte';
  import FileThumbnail from './FileThumbnail.svelte';
  let {
    file,
    status = 'Queued',
    selected,
    disabled,
    onselect,
    onremove
  }: {
    file: InputFile;
    status?: string;
    selected: boolean;
    disabled: boolean;
    onselect: () => void;
    onremove: () => void;
  } = $props();
  const format = $derived(file.extension.replace(/^\./, '').toUpperCase());
  const tone = $derived(
    status === 'success'
      ? 'success'
      : status === 'error'
        ? 'danger'
        : status === 'running'
          ? 'info'
          : 'neutral'
  );
</script>

<li class="file-card" class:selected>
  <button
    class="file-select"
    type="button"
    {disabled}
    aria-pressed={selected}
    title={file.path}
    onclick={onselect}
  >
    <FileThumbnail fileId={file.id} {format} />
    <span class="details">
      <strong class="filename" title={file.name}>{file.name}</strong>
      <span class="metadata">
        <span>{bytes(file.size)}</span><span aria-hidden="true">·</span><span>{format}</span><Badge
          {tone}
        >
          {status}
        </Badge>
      </span>
      <span class="folder" title={file.directory}>{file.directory}</span>
    </span>
  </button>
  <span class="remove">
    <IconButton size="sm" {disabled} label={`Remove ${file.name} from queue`} onclick={onremove}>
      <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4 4 8 8m0-8-8 8" /></svg>
    </IconButton>
  </span>
</li>

<style>
  .file-card {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg);
  }
  .file-card:hover {
    border-color: var(--muted);
  }
  .selected {
    border-color: var(--accent-secondary);
    background: color-mix(in srgb, var(--accent-secondary) 8%, var(--bg));
  }
  .file-select {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: 1;
    min-width: 0;
    padding: 10px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--text);
    text-align: left;
  }
  .file-select:hover:enabled {
    background: var(--hover);
  }
  .file-select:focus-visible {
    outline-offset: -2px;
  }
  .file-select:disabled {
    opacity: 1;
    cursor: default;
  }
  .details {
    display: grid;
    gap: 5px;
    min-width: 0;
    flex: 1;
    font-size: 12px;
  }
  .filename,
  .folder {
    display: block;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .filename {
    font-weight: 600;
    line-height: 17px;
  }
  .metadata {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    color: var(--muted);
    line-height: 17px;
  }
  .folder {
    color: var(--muted);
    font-size: 11px;
    line-height: 16px;
  }
  .remove {
    flex-shrink: 0;
    padding-right: 8px;
  }
  .remove :global(button:hover:enabled) {
    color: var(--danger);
  }
  svg {
    width: 16px;
    height: 16px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
  }
</style>
