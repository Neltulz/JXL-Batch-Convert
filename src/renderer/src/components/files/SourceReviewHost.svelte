<script lang="ts">
  import { untrack } from 'svelte';
  import type {
    ColorChoicePreview,
    ColorInterpretation,
    IffAlphaAssociation,
    FileEncodingSettings,
    ExrChannelDiscovery,
    ThumbnailPreview
  } from '../../../../shared/types';
  import type { AppController } from '../../lib/controller.svelte';
  import SourceReviewDialog, { type SourceReviewInspection } from './SourceReviewDialog.svelte';
  import { validThumbnail, validColorPreview } from '../../lib/thumbnails';

  let { model }: { model: AppController } = $props();
  let choice = $state<ColorInterpretation>('require-metadata');
  let iffAlpha = $state<IffAlphaAssociation | undefined>();
  let overrides = $state<FileEncodingSettings>({});
  let overridesValid = $state(true);
  let previews = $state<ColorChoicePreview[]>([]);
  let sourcePreview = $state<ThumbnailPreview | null>(null);
  let inspection = $state<SourceReviewInspection>();
  let busy = $state(false);
  let error = $state('');
  let discovery = $state<ExrChannelDiscovery>();
  let exrLayer = $state('');
  let exrInspectionError = $state('');
  let request = 0;
  let previewSettings = '';
  let previewTimer: ReturnType<typeof setTimeout> | undefined;
  function schedulePreview(id: string): void {
    clearTimeout(previewTimer);
    previewTimer = setTimeout(() => {
      if (model.sourceReviewId === id) void preview();
    }, 250);
  }
  const file = $derived(model.files.find((entry) => entry.id === model.sourceReviewId) ?? null);
  const currentStatus = $derived(model.statuses[file?.id ?? ''] ?? '');
  const awaitingCurrentBatch = $derived(
    model.running &&
      !['error', 'needs-review', 'reviewed', 'success', 'skipped'].includes(currentStatus)
  );
  const unavailable = $derived(
    awaitingCurrentBatch || ['running', 'success', 'skipped'].includes(currentStatus)
  );
  const displayedInspection = $derived(
    unavailable
      ? {
          status: 'blocked' as const,
          summary: awaitingCurrentBatch
            ? 'This file is still queued or converting in the current batch. Wait for its result before applying changes.'
            : 'This file has already finished. Start a new batch to convert it with different settings.'
        }
      : inspection
  );

  function cancel(id: string): void {
    if (id) void window.desktop.cancelColorPreviews(id).catch(() => {});
  }
  function validCandidate(candidate: ColorChoicePreview): boolean {
    return file?.extension.toLowerCase() === '.iff'
      ? candidate.iffAlpha === iffAlpha && validColorPreview(candidate.preview)
      : validThumbnail(candidate.preview);
  }
  function matchesDiscovery(candidate: ColorChoicePreview): boolean {
    if (file?.extension.toLowerCase() !== '.exr') return true;
    const a = discovery?.sourceIdentity;
    const b = candidate.sourceIdentity;
    return (
      !!a &&
      !!b &&
      candidate.exrSelection?.layer === exrLayer &&
      (['device', 'inode', 'size', 'modified', 'changed', 'sha256'] as const).every(
        (key) => a[key] === b[key]
      )
    );
  }
  function assess(selected: ColorInterpretation): void {
    const candidate = previews.find((item) => item.interpretation === selected);
    if (!candidate) {
      inspection = {
        status: 'choice-required',
        summary: 'Choose an available interpretation and inspect its preview before applying it.'
      };
    } else if (
      !validCandidate(candidate) ||
      candidate.previewError ||
      !candidate.sourceIdentity ||
      !matchesDiscovery(candidate)
    ) {
      inspection = {
        status: 'blocked',
        summary:
          candidate.previewError ??
          'The source or its channels changed since inspection. Close and reopen this review to inspect it again.'
      };
    } else {
      inspection = {
        status: 'ready',
        summary: model.running
          ? 'Preview ready. This choice will apply on the next batch or retry; the current batch keeps its original settings.'
          : 'Preview ready. The choice will be used for this file when it is converted or retried.'
      };
    }
  }
  async function preview(): Promise<void> {
    const target = file;
    if (
      !target ||
      busy ||
      !overridesValid ||
      (target.extension.toLowerCase() === '.exr' &&
        !discovery?.groups.some((group) => group.layer === exrLayer))
    )
      return;
    const serial = ++request;
    const settings = { ...$state.snapshot(model.settings), ...$state.snapshot(overrides) };
    previewSettings = JSON.stringify(model.settings);
    busy = true;
    error = '';
    inspection = undefined;
    previews = [];
    try {
      await model.waitForSettingsSave();
      if (serial !== request || model.sourceReviewId !== target.id) return;
      const result = await window.desktop.getColorPreviews({
        fileId: target.id,
        settings,
        ...(target.extension.toLowerCase() === '.iff' && iffAlpha ? { iffAlpha } : {}),
        ...(target.extension.toLowerCase() === '.exr' ? { exrSelection: { layer: exrLayer } } : {})
      });
      if (serial !== request || model.sourceReviewId !== target.id) return;
      previews = result;
      if (!result.length) {
        error = 'Preview was cancelled or timed out. Try again, or keep the original.';
        inspection = { status: 'blocked', summary: 'No verified preview is available.' };
      } else assess(choice);
    } catch (cause) {
      if (serial === request && model.sourceReviewId === target.id) {
        error = cause instanceof Error ? cause.message : 'Could not create the preview.';
        inspection = { status: 'blocked', summary: 'No verified preview is available.' };
      }
    } finally {
      if (serial === request) busy = false;
    }
  }
  function close(): void {
    const id = model.sourceReviewId;
    ++request;
    clearTimeout(previewTimer);
    busy = false;
    model.sourceReviewId = '';
    cancel(id);
  }
  $effect(() => {
    const id = model.sourceReviewId;
    const current = untrack(() => model.files.find((entry) => entry.id === id));
    if (!id || !current) return;
    const initial = untrack(() => ({
      choice:
        current.colorInterpretation ??
        (current.extension.toLowerCase() === '.iff'
          ? model.settings.iffColor === 'unknown'
            ? 'require-metadata'
            : model.settings.iffColor
          : model.settings.exrAssumeSrgb
            ? 'linear-srgb'
            : 'require-metadata'),
      overrides: { ...current.encodingOverrides }
    }));
    choice = initial.choice;
    iffAlpha = current.iffAlpha;
    overrides = initial.overrides;
    overridesValid = true;
    previews = [];
    sourcePreview = null;
    inspection = undefined;
    error = '';
    previewSettings = '';
    discovery = undefined;
    exrInspectionError = '';
    exrLayer = current.exrSelection?.layer ?? '';
    let active = true;
    if (current.extension.toLowerCase() === '.exr') {
      void window.desktop
        .getExrChannels(id)
        .then((result) => {
          if (!active || model.sourceReviewId !== id) return;
          discovery = result;
          if (!result.groups.some((group) => group.layer === exrLayer))
            exrLayer = result.groups[0]?.layer ?? '';
        })
        .catch((cause) => {
          if (active && model.sourceReviewId === id)
            exrInspectionError =
              cause instanceof Error ? cause.message : 'Could not inspect EXR channels.';
        });
    }
    if (current.extension.toLowerCase() === '.iff')
      queueMicrotask(() => {
        if (active && model.sourceReviewId === id) void preview();
      });
    if (current.extension.toLowerCase() !== '.iff')
      void window.desktop
        .getPreviewDetails(id)
        .then((result) => {
          if (active && model.sourceReviewId === id) sourcePreview = result.preview;
        })
        .catch(() => {});
    return () => {
      active = false;
      clearTimeout(previewTimer);
      ++request;
      cancel(id);
    };
  });
  $effect(() => {
    if (model.sourceReviewId && !file) close();
  });
  $effect(() => {
    const currentSettings = JSON.stringify(model.settings);
    if (previewSettings && currentSettings !== previewSettings) {
      ++request;
      busy = false;
      cancel(model.sourceReviewId);
      previews = [];
      inspection = {
        status: 'choice-required',
        summary: 'Conversion settings changed. Inspect a new preview before applying.'
      };
      previewSettings = '';
      if (file?.extension.toLowerCase() === '.iff') schedulePreview(file.id);
    }
  });
</script>

{#if file}
  <SourceReviewDialog
    open={true}
    {file}
    bind:choice
    bind:iffAlpha
    oniffalphachange={() => {
      ++request;
      busy = false;
      cancel(model.sourceReviewId);
      previews = [];
      previewSettings = '';
      inspection = { status: 'choice-required', summary: 'Alpha choice changed. Inspect a matching preview before applying.' };
      if (file?.extension.toLowerCase() === '.iff') schedulePreview(file.id);
    }}
    bind:overrides
    settings={model.settings}
    {previews}
    {sourcePreview}
    exrGroups={discovery?.groups}
    bind:exrLayer
    {exrInspectionError}
    onexrlayerchange={() => {
      ++request;
      busy = false;
      cancel(model.sourceReviewId);
      previews = [];
      previewSettings = '';
      inspection = {
        status: 'choice-required',
        summary: 'Channel selection changed. Inspect a new preview before applying.'
      };
    }}
    inspection={displayedInspection}
    {busy}
    {error}
    onchoicechange={(selected) => assess(selected)}
    onoverrideschange={(_values, valid) => {
      overridesValid = valid;
      ++request;
      busy = false;
      cancel(model.sourceReviewId);
      previews = [];
      inspection = {
        status: 'choice-required',
        summary: 'Settings changed. Inspect a new preview before applying.'
      };
      previewSettings = '';
      clearTimeout(previewTimer);
      if (valid && file?.extension.toLowerCase() === '.iff') schedulePreview(file.id);
    }}
    onpreview={() => void preview()}
    onapply={(selected) => {
      const candidate = previews.find(
        (item) =>
          item.interpretation === selected &&
          validCandidate(item) &&
          !item.previewError &&
          item.sourceIdentity &&
          matchesDiscovery(item)
      );
      if (
        unavailable ||
        inspection?.status !== 'ready' ||
        !candidate?.sourceIdentity ||
        JSON.stringify(model.settings) !== previewSettings
      )
        return;
      const id = file?.id;
      if (id && overridesValid)
        model.applySourceReview(
          id,
          selected,
          overrides,
          candidate.sourceIdentity,
          file?.extension.toLowerCase() === '.exr' ? { layer: exrLayer } : undefined,
          file?.extension.toLowerCase() === '.iff' ? iffAlpha : undefined
        );
      close();
    }}
    onclear={unavailable
      ? undefined
      : () => {
          const id = file?.id;
          if (id) model.clearSourceReview(id);
          close();
        }}
    onclose={close}
  />
{/if}
