<script lang="ts">
  import { onDestroy } from 'svelte';
  import { createSortable } from '@dnd-kit/svelte/sortable';
  import type { FileDetails, InputFile, Settings, ThumbnailPreview } from '../../../../shared/types';
  import { bytes } from '../../lib/format';
  import { fileDetailsTooltip } from '../../lib/file-details';
  import { fileWarnings, fileWarningTooltip, isConvertibleFormat } from '../../lib/file-warnings';
  import IconButton from '../ui/controls/IconButton.svelte';
  import Button from '../ui/controls/Button.svelte';
  import Badge from '../ui/feedback/Badge.svelte';
  import FileThumbnail from './FileThumbnail.svelte';
  import { noLagTooltip } from '../ui/overlays/no-lag-tooltip';
  import NoLagTooltipTrigger from '../ui/overlays/NoLagTooltipTrigger.svelte';
  let {
    file,
    status = 'Queued',
    selected,
    disabled,
    settings,
    onselect,
    onremove,
    onreview,
    position,
    total,
    onmeasure,
    cachedPreview,
    ondetails,
    onpreview
  }: {
    file: InputFile;
    status?: string;
    selected: boolean;
    disabled: boolean;
    settings?: Settings;
    onselect: () => void;
    onremove: () => void;
    onreview?: () => void;
    position?: number;
    total?: number;
    onmeasure?: (node: HTMLLIElement) => () => void;
    cachedPreview?: ThumbnailPreview;
    ondetails?: (details: FileDetails) => void;
    onpreview?: (preview: ThumbnailPreview) => void;
  } = $props();
  const sortable = createSortable({
    get id() { return file.id; },
    get index() { return (position ?? 1) - 1; },
    get disabled() { return disabled; },
    type: 'queue-item', accept: 'queue-item'
  });
  function measure(node: HTMLLIElement) {
    const cleanup = onmeasure?.(node);
    return { destroy: () => cleanup?.() };
  }
  const format = $derived(file.extension.replace(/^\./, '').toUpperCase());
  let details = $state<FileDetails>();
  let loading = $state(false);
  let previewLoading = false;
  let requested = false;
  let alive = true;
  let hoverTimer: ReturnType<typeof setTimeout> | undefined;
  const tooltip = $derived(
    fileDetailsTooltip(file, cachedPreview ? { metadata: {}, ...details, preview: details?.preview ?? cachedPreview } : details, loading)
  );
  const warnings = $derived(fileWarnings(file, details?.metadata, settings));
  const needsReview = $derived(
    details?.reviewIssue === 'iff-unknown-color'
      ? file.colorInterpretation
        ? !['srgb', 'linear-srgb', 'acescg'].includes(file.colorInterpretation)
        : settings?.iffColor === 'unknown'
      : details?.reviewIssue === 'exr-channels'
        ? !file.exrSelection || !file.reviewedSourceIdentity
        : details?.reviewIssue === 'exr-missing-color'
          ? file.colorInterpretation
            ? !['linear-srgb', 'acescg', 'linear-rec2020', 'linear-p3'].includes(
                file.colorInterpretation
              )
            : !settings?.exrAssumeSrgb
          : false
  );
  const displayStatus = $derived(
    status === 'Queued' && !isConvertibleFormat(file.extension)
      ? 'Not supported'
      : status === 'reviewed'
      ? 'Ready to retry'
      : status === 'needs-review' || (status === 'Queued' && needsReview)
        ? 'Needs review'
        : status
  );
  function loadDetails(): void {
    if (requested) return;
    requested = true;
    if (!loading) void loadMetadata();
    if (!previewLoading && !details?.preview && !cachedPreview) void loadPreview();
  }
  async function loadMetadata(): Promise<void> {
    const id = file.id;
    loading = true;
    try {
      const result = await window.desktop.getFileDetails(id);
      if (alive && file.id === id) {
        details = { ...details, ...result };
        ondetails?.({ metadata: result.metadata, metadataError: result.metadataError, reviewIssue: result.reviewIssue });
      }
    } catch {
      if (alive && file.id === id) {
        const unavailable = { metadata: {}, metadataError: 'Image details unavailable' };
        details = { ...details, ...unavailable };
        ondetails?.(unavailable);
      }
    } finally {
      if (alive) {
        loading = false;
      }
    }
  }
  async function loadPreview(): Promise<void> {
    const id = file.id;
    previewLoading = true;
    try {
      const result = await window.desktop.getPreviewDetails(id);
      if (alive && file.id === id) details = { metadata: {}, ...details, ...result };
    } catch {
      if (alive && file.id === id)
        details = { metadata: {}, ...details, previewError: 'Preview details unavailable' };
    } finally {
      previewLoading = false;
    }
  }
  onDestroy(() => {
    alive = false;
    clearTimeout(hoverTimer);
  });
  const tone = $derived(
    displayStatus === 'Needs review' || displayStatus === 'Not supported'
      ? 'warning'
      : status === 'success'
        ? 'success'
        : status === 'error'
          ? 'danger'
          : status === 'running'
            ? 'info'
            : 'neutral'
  );
</script>

<li
  class="file-card"
  class:selected
  class:has-warning={warnings.length > 0}
  aria-posinset={position}
  aria-setsize={total}
  use:measure
  {@attach sortable.attach}
>
  <button type="button" class="reorder-handle" disabled={disabled} aria-label={`Reorder ${file.name}`} {@attach sortable.attachHandle}>⋮⋮</button>
  <button
    class="file-select"
    type="button"
    aria-disabled={disabled}
    aria-pressed={selected}
    use:noLagTooltip={tooltip}
    onpointerenter={() => {
      clearTimeout(hoverTimer);
      hoverTimer = setTimeout(loadDetails, 100);
    }}
    onpointerleave={() => {
      clearTimeout(hoverTimer);
      requested = false;
    }}
    onfocus={() => {
      clearTimeout(hoverTimer);
      loadDetails();
    }}
    onblur={() => {
      requested = false;
    }}
    onclick={() => {
      if (!disabled) onselect();
    }}
  >
    <FileThumbnail
      fileId={file.id}
      {format}
      refreshPreview={details?.preview ?? cachedPreview}
      onpreview={(preview) => {
        onpreview?.(preview);
        if (alive) details = { metadata: {}, ...details, preview };
      }}
      onvisible={() => {
        if (!loading) void loadMetadata();
      }}
    />
    <span class="details">
      <strong class="filename">{file.name}</strong>
      <span class="metadata">
        <span>{bytes(file.size)}</span><span aria-hidden="true">·</span><span>{format}</span><Badge
          {tone}
        >
          {displayStatus}
        </Badge>
      </span>
      <span class="folder">{file.directory}</span>
    </span>
  </button>
  {#if warnings.length}
    <span class="warning-icon">
      <NoLagTooltipTrigger
        icon="warning"
        label={`Conversion information for ${file.name}`}
        text={fileWarningTooltip(warnings)}
      />
    </span>
  {/if}
  {#if onreview}
    <Button
      size="sm"
      disabled={status === 'running'}
      onclick={onreview}
      aria-label={`Review source interpretation for ${file.name}`}
    >
      Review…
    </Button>
  {/if}
  <span class="remove">
    <IconButton size="sm" {disabled} label={`Remove ${file.name} from queue`} onclick={onremove}>
      <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4 4 8 8m0-8-8 8" /></svg>
    </IconButton>
  </span>
</li>

<style>
  .reorder-handle {
    cursor: grab;
    touch-action: none;
    border: 0;
    background: transparent;
    color: var(--muted);
    padding: 4px;
  }
  .reorder-handle:active { cursor: grabbing; }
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
    background: var(--hover);
  }
  .selected {
    border-color: var(--accent-secondary);
    background: color-mix(in srgb, var(--accent-secondary) 8%, var(--bg));
  }
  .file-card.has-warning,
  .file-card.has-warning:hover {
    border-color: #e6ad3c;
  }
  .warning-icon {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    padding: 8px 2px;
  }
  .warning-icon :global(.warning) {
    width: 18px;
    height: 18px;
    font-size: 15px;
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
  .file-select:focus-visible {
    outline-offset: -2px;
  }
  .file-select[aria-disabled='true'] {
    opacity: 1;
    cursor: default;
  }
  .details {
    display: grid;
    gap: 5px;
    min-width: 0;
    flex: 1;
    font-size: calc(12px * var(--text-scale, 1));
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
    line-height: max(17px, 1.4em);
  }
  .metadata {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    color: var(--muted);
    line-height: max(17px, 1.4em);
  }
  .folder {
    color: var(--muted);
    font-size: calc(11px * var(--text-scale, 1));
    line-height: max(16px, 1.4em);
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
