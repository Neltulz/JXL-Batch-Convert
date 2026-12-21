<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { KeyboardSensor, PointerSensor } from '@dnd-kit/svelte';
  import { QueueDragActivation } from './queue-drag-activation';
  import { createSortable } from '@dnd-kit/svelte/sortable';
  import type { FileDetails, InputFile, Settings, ThumbnailPreview } from '../../../../shared/types';
  import { bytes } from '../../lib/format';
  import { fileDetailsTooltip } from '../../lib/file-details';
  import { requestFileDetails } from '../../lib/file-details-request';
  import { fileWarnings, fileWarningTooltip, isConvertibleFormat } from '../../lib/file-warnings';
  import { fileFormatColor, fileSizeCategory } from './queue-file-style';
  import IconButton from '../ui/controls/IconButton.svelte';
  import Button from '../ui/controls/Button.svelte';
  import Badge from '../ui/feedback/Badge.svelte';
  import FileThumbnail from './FileThumbnail.svelte';
  import NoLagTooltipTrigger from '../ui/overlays/NoLagTooltipTrigger.svelte';
  import { noLagTooltip } from '../ui/overlays/no-lag-tooltip';
  let {
    file,
    status = 'Queued',
    statusReason,
    selected,
    groupDragging = false,
    dropSide,
    disabled,
    settings,
    onselect,
    onremove,
    onreview,
    position,
    total,
    onmeasure,
    cachedPreview,
    cachedDetails,
    ondetails,
    onpreview
  }: {
    file: InputFile;
    status?: string;
    statusReason?: string;
    selected: boolean;
    groupDragging?: boolean;
    dropSide?: 'before' | 'after';
    disabled: boolean;
    settings?: Settings;
    onselect: (event: MouseEvent) => void;
    onremove: () => void;
    onreview?: () => void;
    position?: number;
    total?: number;
    onmeasure?: (node: HTMLLIElement) => () => void;
    cachedPreview?: ThumbnailPreview;
    cachedDetails?: FileDetails;
    ondetails?: (details: FileDetails) => void;
    onpreview?: (preview: ThumbnailPreview) => void;
  } = $props();
  const sortable = createSortable({
    get id() { return file.id; },
    get index() { return (position ?? 1) - 1; },
    get disabled() { return disabled; },
    type: 'queue-item', accept: 'queue-item',
    sensors: [
      PointerSensor.configure({
        activationConstraints: [new QueueDragActivation()],
        preventActivation: ({ target }) =>
          target instanceof Element && !!target.closest('button:not(.file-select), [role="button"]')
      }),
      KeyboardSensor.configure({
        preventActivation: ({ target, key, ctrlKey, metaKey, shiftKey, altKey }) =>
          !(target instanceof Element && target.matches('.file-select') && key === ' ' && !ctrlKey && !metaKey && !shiftKey && !altKey)
      })
    ]
  });
  function measure(node: HTMLLIElement) {
    const cleanup = onmeasure?.(node);
    return { destroy: () => cleanup?.() };
  }
  const format = $derived(file.extension.replace(/^\./, '').toUpperCase());
  let details = $state<FileDetails | undefined>(untrack(() => cachedDetails));
  const animation = $derived(details?.metadata?.isAnimated ??
    (format === 'GIF' && details?.metadata?.frameCount !== undefined ? details.metadata.frameCount > 1 : undefined));
  const showAnimation = $derived(animation !== undefined && (format !== 'PNG' || animation));
  let thumbnailFailure = $state<string | null>(null);
  let thumbnailRetry = $state(0);
  let loading = $state(false);
  let previewLoading = false;
  let requested = false;
  let alive = true;
  let hoverTimer: ReturnType<typeof setTimeout> | undefined;
  const tooltip = $derived(
    fileDetailsTooltip(file, cachedPreview ? { metadata: {}, ...details, preview: details?.preview ?? cachedPreview } : details, loading, statusReason)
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
      const result = ['GIF', 'WEBP', 'JXL', 'AVIF', 'APNG'].includes(format)
        ? await requestFileDetails(id, () => alive && file.id === id)
        : await window.desktop.getFileDetails(id);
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
  role="listitem"
  tabindex="-1"
  class:draggable={!disabled}
  class:reordering={sortable.isDragging}
  class:group-dragging={groupDragging}
  data-drop-side={dropSide}
  class:selected
  class:has-warning={warnings.length > 0}
  aria-posinset={position}
  aria-setsize={total}
  use:measure
  {@attach sortable.attach}
>
  <button
    class="file-select"
    type="button"
    aria-disabled={disabled}
    aria-pressed={selected}
    aria-keyshortcuts={disabled ? undefined : 'Enter Space Control+A Meta+A Control+Space Meta+Space Escape ArrowUp ArrowDown Home End Shift+ArrowUp Shift+ArrowDown Shift+Home Shift+End'}
    aria-describedby={disabled ? undefined : `reorder-help-${file.id}`}
    onclick={(event) => {
      if (!disabled) onselect(event);
    }}
  >
    <FileThumbnail
      fileId={file.id}
      {format}
      animated={animation === true}
      retryToken={thumbnailRetry}
      refreshPreview={details?.preview ?? cachedPreview}
      onfailure={(reason) => { thumbnailFailure = reason; }}
      onpreview={(preview) => {
        onpreview?.(preview);
        if (alive) details = { metadata: {}, ...details, preview };
      }}
      onvisible={() => {
        if (!loading && !cachedDetails) void loadMetadata();
      }}
    />
    <span class="details">
      <strong class="filename">{file.name}</strong>
      <span class="metadata">
        <span class={['file-size', fileSizeCategory(file.size)]}>{bytes(file.size)}</span><span class="format-badge" style:--format-color={fileFormatColor(format)}>{format}</span>{#if showAnimation}<Badge tone={animation ? 'info' : 'neutral'}>{animation ? 'Animated' : 'Still'}</Badge>{/if}<Badge
          {tone}
        >
          {displayStatus}
        </Badge>
      </span>
      <span class="folder">{file.directory}</span>
    </span>
  </button>
  <span id={`reorder-help-${file.id}`} class="screen-reader-only">Use arrow keys to select files, Shift with arrows to extend selection, Control or Command with arrows to move focus, and Control or Command with Space to toggle a file. Control or Command A selects all; Escape clears selection. Home and End move to the first or last file. Press Space, then arrow keys to reorder; dragging a selected file moves the selection together.</span>
  {#if thumbnailFailure}
    <button class="thumbnail-issue" type="button" aria-label={`Retry thumbnail for ${file.name}`}
      use:noLagTooltip={`${thumbnailFailure} Click to retry.`} onclick={() => { thumbnailRetry++; }}>⚠</button>
  {/if}
  <!-- The wrapper only schedules detail loading; its child is the accessible tooltip control. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <span
    class="info-icon"
    onpointerenter={() => {
      clearTimeout(hoverTimer);
      hoverTimer = setTimeout(loadDetails, 100);
    }}
    onpointerleave={() => {
      clearTimeout(hoverTimer);
      requested = false;
    }}
    onfocusin={() => {
      clearTimeout(hoverTimer);
      loadDetails();
    }}
    onfocusout={() => { requested = false; }}
  >
    <NoLagTooltipTrigger label={`File information for ${file.name}`} text={tooltip} />
  </span>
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
    <IconButton variant="danger" size="sm" {disabled} label={`Remove ${file.name} from queue`} onclick={onremove}>
      <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4 4 8 8m0-8-8 8" /></svg>
    </IconButton>
  </span>
</li>

<style>
  .screen-reader-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  .draggable,
  .draggable .file-select {
    cursor: grab;
    user-select: none;
  }
  .reordering,
  .reordering .file-select,
  .group-dragging,
  .group-dragging .file-select {
    cursor: grabbing;
  }
  .file-card {
    position: relative;
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    padding-right: 28px;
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
  .file-card.selected:hover {
    border-color: var(--accent-secondary);
    background: color-mix(in srgb, var(--accent-secondary) 16%, var(--bg));
  }
  .file-card.group-dragging {
    background: color-mix(in srgb, var(--accent-secondary) 22%, var(--bg));
    opacity: 0.45;
  }
  .file-card[data-drop-side]::after {
    content: '';
    position: absolute;
    left: 4px;
    right: 4px;
    height: 3px;
    border-radius: 2px;
    background: var(--accent-secondary);
    pointer-events: none;
    z-index: 2;
  }
  /* Keep the marker inside the card so the scroll viewport cannot clip it. */
  .file-card[data-drop-side='before']::after { top: 1px; }
  .file-card[data-drop-side='after']::after { bottom: 1px; }
  .file-card:has(> .file-select:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .warning-icon,
  .info-icon {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    padding: 4px 2px;
  }
  .thumbnail-issue {
    position: absolute;
    top: 6px;
    left: 82px;
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 1px solid #e6ad3c;
    border-radius: 50%;
    background: var(--bg);
    color: #e6ad3c;
    font-size: 12px;
    line-height: 1;
    cursor: pointer;
  }
  .thumbnail-issue:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .warning-icon :global(.warning) {
    width: 18px;
    height: 18px;
    font-size: 15px;
  }
  .file-select {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
    padding: 5px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--text);
    text-align: left;
  }
  .file-select:focus-visible {
    outline: none;
  }
  .file-select:hover:enabled {
    background: transparent;
  }
  .file-select[aria-disabled='true'] {
    opacity: 1;
    cursor: default;
  }
  .details {
    display: grid;
    gap: 3px;
    min-width: 0;
    flex: 1;
    font-size: max(11px, calc(12px * var(--text-scale, 1)));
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
    flex-wrap: wrap;
    display: flex;
    align-items: center;
    gap: 4px 6px;
    min-width: 0;
    color: var(--muted);
    line-height: max(17px, 1.4em);
  }
  .file-size { font-variant-numeric: tabular-nums; font-weight: 600; }
  .file-size.small { color: var(--success); }
  .file-size.medium { color: var(--warning, light-dark(#805400, #e3b341)); }
  .file-size.large { color: var(--danger); }
  .format-badge {
    display: inline-flex;
    align-items: center;
    border: 1px solid color-mix(in srgb, var(--format-color) 70%, var(--border));
    border-radius: 5px;
    padding: 1px 5px;
    color: var(--text);
    background: color-mix(in srgb, var(--format-color) 26%, var(--bg));
    font-size: max(11px, calc(11px * var(--text-scale, 1)));
    font-weight: 650;
    line-height: 1.4;
  }
  .folder {
    color: var(--muted);
    font-size: max(11px, calc(11px * var(--text-scale, 1)));
    line-height: max(16px, 1.4em);
  }
  .remove {
    position: absolute;
    top: 0;
    right: 0;
  }
  .remove :global(.ui-button) { width: 24px; height: 24px; min-height: 24px; padding: 0; border-top-left-radius: 0; border-bottom-right-radius: 0; }
  .remove svg { width: 14px; height: 14px; }
  .file-card :global(.ui-button) { font-size: max(11px, calc(12px * var(--text-scale, 1))); }
  @container file-list (max-width: 380px) {
    .thumbnail-issue {
      top: 4px;
      left: calc(50% + 29px);
    }
    .file-card {
      align-items: flex-start;
      justify-content: center;
      flex-wrap: wrap;
      gap: 2px;
      padding: 4px;
    }
    .file-select {
      flex-direction: column;
      align-items: center;
      text-align: center;
      gap: 4px;
      padding: 0;
      flex: 1 1 100%;
    }
    .details {
      width: 100%;
    }
    .metadata :global(.badge) {
      font-size: max(11px, calc(11px * var(--text-scale, 1)));
    }
    .metadata {
      gap: 3px 6px;
      justify-content: center;
    }
    .remove {
      top: 0;
      right: 0;
    }
  }
  @container file-list (max-width: 160px) {
    .thumbnail-issue { left: auto; right: max(4px, calc(50% - 44px)); top: 24px; }
    .metadata { flex-direction: column; }
    .file-select { padding-top: 20px; }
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
