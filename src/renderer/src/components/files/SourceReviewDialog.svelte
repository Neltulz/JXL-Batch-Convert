<script module lang="ts">
  import type { ColorInterpretation, ThumbnailPreview } from '../../../../shared/types';

  export interface SourceReviewInspection {
    status: 'ready' | 'choice-required' | 'blocked';
    summary: string;
    details?: { label: string; value: string }[];
  }
  export interface SourceReviewPreview {
    interpretation: ColorInterpretation;
    preview: ThumbnailPreview | null;
    previewError?: string;
    previewNote?: string;
  }
</script>

<script lang="ts">
  import type {
    ExrChannelGroup,
    FileEncodingSettings,
    InputFile,
    Settings,
    IffAlphaAssociation
  } from '../../../../shared/types';
  import { defaultSettings } from '../../../../shared/settings';
  import Dialog from '../ui/overlays/Dialog.svelte';
  import ConfirmDialog from '../ui/overlays/ConfirmDialog.svelte';
  import Button from '../ui/controls/Button.svelte';
  import Checkbox from '../ui/controls/Checkbox.svelte';
  import NumberInput from '../ui/controls/NumberInput.svelte';
  import Select from '../ui/controls/Select.svelte';
  import Field from '../ui/layout/Field.svelte';
  import Alert from '../ui/feedback/Alert.svelte';
  import Spinner from '../ui/feedback/Spinner.svelte';
  import IffSourceReview from './IffSourceReview.svelte';
  import Disclosure from '../ui/layout/Disclosure.svelte';
  import SettingsGroup from '../ui/layout/SettingsGroup.svelte';
  import { validColorPreview, validThumbnail } from '../../lib/thumbnails';

  let {
    open = $bindable(false),
    file,
    choice = $bindable<ColorInterpretation>('require-metadata'),
    inspection,
    previews = [],
    sourcePreview = null,
    exrGroups,
    exrLayer = $bindable(''),
    iffAlpha = $bindable<IffAlphaAssociation | undefined>(),
    oniffalphachange,
    exrInspectionError = '',
    onexrlayerchange,
    busy = false,
    error = '',
    settings,
    overrides = $bindable<FileEncodingSettings>({}),
    onoverrideschange,
    onchoicechange,
    onpreview,
    onapply,
    onclear,
    onclose
  }: {
    open?: boolean;
    file: InputFile | null;
    choice?: ColorInterpretation;
    inspection?: SourceReviewInspection;
    previews?: SourceReviewPreview[];
    sourcePreview?: ThumbnailPreview | null;
    exrGroups?: ExrChannelGroup[];
    exrLayer?: string;
    iffAlpha?: IffAlphaAssociation;
    oniffalphachange?: (value: IffAlphaAssociation | undefined) => void;
    exrInspectionError?: string;
    onexrlayerchange?: (layer: string) => void;
    busy?: boolean;
    error?: string;
    settings?: Settings;
    overrides?: FileEncodingSettings;
    onoverrideschange?: (overrides: FileEncodingSettings, valid: boolean) => void;
    onchoicechange?: (choice: ColorInterpretation) => void;
    onpreview?: (choice: ColorInterpretation) => void;
    onapply: (choice: ColorInterpretation) => void;
    onclear?: () => void;
    onclose?: () => void;
  } = $props();
  const id = $props.id();
  let dialog = $state<HTMLDialogElement>();
  let pendingClearId = $state<string | null>(null);
  let overrideErrors = $state<Partial<Record<keyof FileEncodingSettings, string>>>({});
  const globals = $derived(settings ?? defaultSettings());
  const isIff = $derived(file?.extension.toLowerCase() === '.iff');
  const exrGroup = $derived(exrGroups?.find((group) => group.layer === exrLayer));
  const validExrGroup = $derived(isIff || !!exrGroup);
  let acknowledgeOmissions = $state(false);
  $effect(() => {
    exrLayer;
    file?.id;
    acknowledgeOmissions = false;
  });
  const validOverrides = $derived(
    Object.values(overrideErrors).every((message) => !message) &&
      (overrides.distance === undefined ||
        (Number.isFinite(overrides.distance) &&
          overrides.distance >= 0 &&
          overrides.distance <= 25)) &&
      (overrides.effort === undefined ||
        (Number.isInteger(overrides.effort) && overrides.effort >= 1 && overrides.effort <= 11)) &&
      (overrides.outputBitDepth === undefined ||
        (['auto', 8, 10, 12, 16].includes(overrides.outputBitDepth) &&
          (isIff || overrides.outputBitDepth === 'auto')))
  );
  const choices = $derived<{ value: ColorInterpretation; label: string; description: string }[]>(
    isIff
      ? [
          {
            value: 'srgb',
            label: 'sRGB',
            description: 'Interpret source values with the sRGB transfer function.'
          },
          {
            value: 'linear-srgb',
            label: 'Linear sRGB',
            description: 'Interpret source values as linear light with sRGB / Rec.709 primaries.'
          },
          {
            value: 'acescg',
            label: 'ACEScg (linear AP1)',
            description:
              'Interpret source values as linear ACEScg with AP1 primaries and the ACES white point.'
          }
        ]
      : [
          {
            value: 'require-metadata',
            label: 'Use source color metadata',
            description: 'Require supported color information in the EXR header.'
          },
          {
            value: 'linear-srgb',
            label: 'Assume linear sRGB when metadata is missing',
            description:
              'Use this only when you know the source uses linear sRGB / Rec.709. Conflicting metadata is still rejected.'
          },
          {
            value: 'acescg',
            label: 'Assume ACEScg when metadata is missing',
            description:
              'Use linear AP1 primaries and the ACES D60 white point only for untagged source values. Tagged metadata takes precedence.'
          },
          {
            value: 'linear-rec2020',
            label: 'Assume linear Rec.2020 when metadata is missing',
            description:
              'Use linear Rec.2020 primaries and D65 only for untagged source values. Tagged metadata takes precedence.'
          },
          {
            value: 'linear-p3',
            label: 'Assume linear P3-D65 when metadata is missing',
            description:
              'Use linear P3 primaries and D65 only for untagged source values. Tagged metadata takes precedence.'
          }
        ]
  );
  const validChoice = $derived(choices.some((option) => option.value === choice));
  function label(interpretation: ColorInterpretation): string {
    return interpretation === 'acescg'
      ? 'ACEScg interpretation'
      : interpretation === 'srgb'
        ? 'sRGB interpretation'
        : interpretation === 'linear-srgb'
          ? 'Linear sRGB interpretation'
          : interpretation === 'linear-rec2020'
            ? 'Linear Rec.2020 interpretation'
            : interpretation === 'linear-p3'
              ? 'Linear P3-D65 interpretation'
              : 'Source metadata interpretation';
  }
  function select(value: ColorInterpretation): void {
    choice = value;
    onchoicechange?.(value);
  }
  function toggleOverride(key: keyof FileEncodingSettings, useGlobal: boolean): void {
    const next = { ...overrides };
    if (useGlobal) delete next[key];
    else if (key === 'distance') next.distance = globals.distance;
    else if (key === 'effort') next.effort = globals.effort;
    else next.outputBitDepth = isIff ? globals.outputBitDepth : 'auto';
    overrideErrors = { ...overrideErrors, [key]: undefined };
    overrides = next;
    onoverrideschange?.(next, validOverrides);
  }
  function changeNumber(key: 'distance' | 'effort', value: number | undefined): void {
    const valid =
      value !== undefined &&
      Number.isFinite(value) &&
      (key === 'distance'
        ? value >= 0 && value <= 25
        : Number.isInteger(value) && value >= 1 && value <= 11);
    overrideErrors = {
      ...overrideErrors,
      [key]: valid
        ? undefined
        : key === 'distance'
          ? 'Enter a distance from 0 to 25.'
          : 'Enter a whole-number effort from 1 to 11.'
    };
    if (valid) overrides = { ...overrides, [key]: value };
    onoverrideschange?.({ ...overrides }, valid && validOverrides);
  }
  function changeDepth(value: string): void {
    if (!['auto', '8', '10', '12', '16'].includes(value) || (!isIff && value !== 'auto')) return;
    overrides = {
      ...overrides,
      outputBitDepth: value === 'auto' ? 'auto' : (Number(value) as 8 | 10 | 12 | 16)
    };
    onoverrideschange?.({ ...overrides }, validOverrides);
  }
</script>

{#snippet encodingSettings()}
  {#if !isIff}<p class="preview-note">
      Use the global settings or override individual values. Changing a value requires a new preview
      before applying.
    </p>{/if}
  <div class="encoding-options">
    <div class="encoding-option">
      <Checkbox
        label="Use global quality distance"
        checked={overrides.distance === undefined}
        oncheckedchange={(checked) => toggleOverride('distance', checked)}
      />
      <Field
        label="Quality distance"
        error={overrideErrors.distance}
        hint={isIff ? undefined : '0 is lossless pixel distance; higher values reduce quality.'}
        help={isIff ? '0 is lossless pixel distance; higher values reduce quality.' : undefined}
      >
        {#snippet children(attributes)}
          <NumberInput
            {...attributes}
            value={overrides.distance ?? globals.distance}
            disabled={overrides.distance === undefined}
            min={0}
            max={25}
            step="any"
            clearable={false}
            resettable={false}
            onvaluechange={(value) => changeNumber('distance', value)}
          />
        {/snippet}
      </Field>
    </div>
    <div class="encoding-option">
      <Checkbox
        label="Use global effort"
        checked={overrides.effort === undefined}
        oncheckedchange={(checked) => toggleOverride('effort', checked)}
      />
      <Field
        label="Encoder effort"
        error={overrideErrors.effort}
        hint={isIff ? undefined : '1–11; higher values spend more time encoding.'}
        help={isIff ? '1–11; higher values spend more time encoding.' : undefined}
      >
        {#snippet children(attributes)}
          <NumberInput
            {...attributes}
            value={overrides.effort ?? globals.effort}
            disabled={overrides.effort === undefined}
            min={1}
            max={11}
            step={1}
            clearable={false}
            resettable={false}
            onvaluechange={(value) => changeNumber('effort', value)}
          />
        {/snippet}
      </Field>
    </div>
    <div class="encoding-option">
      <Checkbox
        label="Use global output bit depth"
        checked={overrides.outputBitDepth === undefined}
        oncheckedchange={(checked) => toggleOverride('outputBitDepth', checked)}
      />
      <Field
        label="Output bit depth"
        help={isIff ? 'Auto retains the source precision.' : undefined}
        hint={isIff
          ? undefined
          : 'EXR requires Auto. Override a global fixed depth with Auto for this file.'}
      >
        {#snippet children(attributes)}
          <Select
            {...attributes}
            value={String(overrides.outputBitDepth ?? globals.outputBitDepth)}
            disabled={overrides.outputBitDepth === undefined}
            onvaluechange={changeDepth}
          >
            <option value="auto">Auto</option>
            {#if isIff}{#each [8, 10, 12, 16] as depth}<option value={String(depth)}>
                  {depth}-bit
                </option>{/each}{/if}
          </Select>
        {/snippet}
      </Field>
    </div>
  </div>
{/snippet}

<Dialog
  bind:open
  bind:element={dialog}
  wide
  title={`Review source${file ? `: ${file.name}` : ''}`}
  {onclose}
>
  {#if file}
    {#if isIff}
      {#key file.id}
        <IffSourceReview {choice} {previews} {busy} fileName={file.name} onselect={select} />
        {#if error}<Alert tone="danger">{error}</Alert>
        {:else if inspection?.status === 'blocked'}<Alert tone="warning">
            {inspection.summary}
          </Alert>{/if}
        {#if !busy && onpreview && (error || inspection?.status === 'blocked' || !previews.some((item) => validColorPreview(item.preview) && !item.previewError))}
          <Button disabled={!validOverrides} onclick={() => onpreview?.(choice)}>
            Retry previews
          </Button>
        {/if}
        <Disclosure label="Compression settings" compact separator={false}>
          <SettingsGroup
            title="Encoding settings for this file"
            help="Use global settings or override individual values. Settings changes regenerate the previews before applying."
          >
            <Field label="IFF alpha association">
              {#snippet children(attributes)}
                <Select {...attributes} value={iffAlpha ?? ''} onvaluechange={(value) => {
                  iffAlpha = value === 'straight' || value === 'premultiplied' ? value : undefined;
                  oniffalphachange?.(iffAlpha);
                }}>
                  <option value="">Not specified</option>
                  <option value="straight">Straight alpha</option>
                  <option value="premultiplied">Premultiplied alpha — conversion not supported</option>
                </Select>
              {/snippet}
            </Field>
            <fieldset class="iff-encoding" disabled={busy}>
              <legend class="sr-only">Encoding overrides</legend>
              {@render encodingSettings()}
            </fieldset>
            {#if onclear}<Button variant="danger" disabled={busy || !file} onclick={() => { pendingClearId = file?.id ?? null; }}>Use global settings</Button>{/if}
          </SettingsGroup>
        </Disclosure>
      {/key}
    {:else}
      <p class="source-path">{file.path}</p>
      <p class="explanation">
        {isIff
          ? 'Maya IFF does not reliably identify its color space. Choose the interpretation that matches how the image was created.'
          : 'EXR conversion supports a limited set of RGB layouts and color metadata. Inspect this file before choosing a color interpretation.'}
      </p>
      {#if busy}<div class="loading" role="status">
          <Spinner label="Inspecting source and rendering previews" size={20} /><span>
            Inspecting source and rendering previews…
          </span>
        </div>{/if}
      {#if error}<Alert tone="danger">{error}</Alert>{/if}
      {#if inspection}
        <Alert tone={inspection.status === 'ready' ? 'success' : 'warning'}>
          {inspection.summary}
        </Alert>
        {#if inspection.details?.length}<dl class="facts">
            {#each inspection.details as row}<div>
                <dt>{row.label}</dt>
                <dd>{row.value}</dd>
              </div>{/each}
          </dl>{/if}
      {/if}
      <fieldset disabled={busy}>
        <legend>Source color interpretation for this file</legend>
        {#each choices as option}
          <label class="choice">
            <input
              type="radio"
              name={`${id}-interpretation`}
              value={option.value}
              checked={choice === option.value}
              onchange={() => select(option.value)}
            />
            <span>
              <strong>{option.label}</strong><span class="choice-description">
                {option.description}
              </span>
            </span>
          </label>
        {/each}
      </fieldset>
      {#if !isIff && (exrGroups !== undefined || exrInspectionError)}
        <fieldset disabled={busy}>
          <legend>EXR channels for this file</legend>
          {#if exrInspectionError}<Alert tone="warning">{exrInspectionError}</Alert>{/if}
          {#if exrGroups?.length}
            <Field label="RGB layer or channel group">
              {#snippet children(attributes)}
                <Select
                  {...attributes}
                  value={exrLayer}
                  onvaluechange={(value) => {
                    exrLayer = value;
                    acknowledgeOmissions = false;
                    onexrlayerchange?.(value);
                  }}
                >
                  {#each exrGroups as group}<option value={group.layer}>
                      {group.layer || 'Root RGB'} — {group.channels.join(', ')}
                    </option>{/each}
                </Select>
              {/snippet}
            </Field>
            {#if exrGroup?.omittedChannels.length}
              <Alert tone="warning">
                The JXL will contain only {exrGroup.channels.join(', ')}. These source channels will
                be omitted: {exrGroup.omittedChannels.join(', ')}. The original EXR must be
                retained.
              </Alert>
              <Checkbox
                label="I understand the other layers and channels will not be in the JXL"
                bind:checked={acknowledgeOmissions}
              />
            {:else}
              <p class="preview-note">
                The JXL contains the selected RGB group and its alpha, when present. EXR document
                attributes require preserving the original.
              </p>
            {/if}
          {:else if !exrInspectionError}
            <p class="preview-note">
              No supported full-resolution RGB channel group is available. Multipart, tiled and deep
              EXR require an external workflow; retain the original.
            </p>
          {/if}
        </fieldset>
      {/if}
      <fieldset disabled={busy}>
        <legend>Encoding settings for this file</legend>
        {@render encodingSettings()}
      </fieldset>
      <section aria-labelledby={`${id}-preview-heading`}>
        {#if validThumbnail(sourcePreview)}
          <figure class="source-preview">
            <div class="preview-image">
              <img
                src={sourcePreview.dataUrl}
                width={sourcePreview.width}
                height={sourcePreview.height}
                alt={`${file.name} automatic source preview`}
              />
            </div>
            <figcaption>
              Automatic source preview; its color interpretation may be guessed and is not a trusted
              reference.
            </figcaption>
          </figure>
        {/if}
        <div class="preview-heading">
          <h3 id={`${id}-preview-heading`}>Interpretation previews</h3>
          {#if onpreview}<Button
              disabled={busy || !validChoice || !validOverrides || !validExrGroup}
              onclick={() => onpreview?.(choice)}
            >
              Inspect and preview
            </Button>{/if}
        </div>
        <p class="preview-note">
          These display previews show how each interpretation renders. Appearance cannot establish
          the source color space. HDR previews are mapped for display and do not show the full
          source range.
        </p>
        <div class="previews" aria-busy={busy}>
          {#each previews as item (item.interpretation)}
            <figure>
              <div class="preview-image">
                {#if validThumbnail(item.preview)}<img
                    src={item.preview.dataUrl}
                    width={item.preview.width}
                    height={item.preview.height}
                    alt={`${file.name} rendered with ${label(item.interpretation).toLowerCase()}`}
                  />
                {:else}<p>
                    {item.previewError || (busy ? 'Rendering preview…' : 'Preview unavailable')}
                  </p>{/if}
              </div>
              {#if item.previewError && validThumbnail(item.preview)}<p class="preview-error">
                  {item.previewError}
                </p>{/if}
              <figcaption>
                {label(item.interpretation)}{#if item.previewNote}<span
                    class="preview-note scaled-note"
                  >
                    {item.previewNote}
                  </span>{/if}
              </figcaption>
            </figure>
          {:else}<p class="preview-note">
              Inspect this file to load the available previews.
            </p>{/each}
        </div>
      </section>
      <p class="preview-note">
        Unsupported layouts, channels, alpha, or color metadata remain blocked. This choice applies
        to this file when it is next submitted for conversion. A batch already in progress keeps its
        submitted choices; retry this file afterward.
      </p>
    {/if}
  {/if}
  {#snippet footer()}
    <Button onclick={() => dialog?.close('cancel')}>Close</Button>
    {#if onclear && !isIff}<Button variant="danger" disabled={busy || !file} onclick={() => { pendingClearId = file?.id ?? null; }}>
        Use global settings
      </Button>{/if}
    <Button
      variant="primary"
      disabled={busy ||
        !file ||
        !validChoice ||
        !validOverrides ||
        !validExrGroup ||
        (!!exrGroup?.omittedChannels.length && !acknowledgeOmissions) ||
        inspection?.status !== 'ready'}
      onclick={() => onapply(choice)}
    >
      Use for this file
    </Button>
  {/snippet}
</Dialog>
{#if pendingClearId}<ConfirmDialog open destructive title="Use global settings?"
  message="Clear this file's saved source review and per-file settings? The file will use the global settings instead."
  confirmLabel="Clear file settings"
  oncancel={() => { pendingClearId = null; }}
  onconfirm={() => { const id = pendingClearId; pendingClearId = null; if (!busy && file?.id === id) onclear?.(); }} />{/if}

<style>
  .iff-encoding {
    border: 0;
    padding: 0;
    margin: 0;
    min-width: 0;
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }
  .encoding-options {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(210px, 100%), 1fr));
    gap: 16px;
  }
  .encoding-option {
    min-width: 0;
    font-size: calc(12px * var(--text-scale, 1));
  }
  .source-preview {
    max-width: 300px;
    margin-bottom: 16px;
  }
  .source-path {
    color: var(--muted);
    overflow-wrap: anywhere;
    font-size: calc(12px * var(--text-scale, 1));
    margin-top: 0;
  }
  .explanation,
  .preview-note {
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
  }
  .loading {
    display: flex;
    gap: 10px;
    align-items: center;
    margin-block: 12px;
  }
  .facts {
    margin-block: 12px;
    font-size: calc(12px * var(--text-scale, 1));
  }
  .facts > div {
    display: grid;
    grid-template-columns: minmax(100px, 1fr) 3fr;
    gap: 12px;
    padding-block: 4px;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  fieldset {
    border: 1px solid var(--border);
    border-radius: 8px;
    margin: 16px 0;
    padding: 12px;
  }
  legend {
    padding-inline: 6px;
    font-size: calc(12px * var(--text-scale, 1));
  }
  .choice {
    display: flex;
    gap: 10px;
    align-items: start;
    padding: 8px 4px;
    cursor: pointer;
  }
  .choice input {
    margin-top: 6px;
    accent-color: var(--accent-secondary);
  }
  .choice-description {
    display: block;
    color: var(--muted);
    font-size: calc(12px * var(--text-scale, 1));
  }
  .preview-heading {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  h3 {
    font-size: calc(12px * var(--text-scale, 1));
    margin: 0;
  }
  .previews {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(220px, 100%), 1fr));
    gap: 16px;
  }
  figure {
    margin: 0;
    min-width: 0;
  }
  .preview-image {
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 192px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: repeating-conic-gradient(#7773 0% 25%, transparent 0% 50%) 0 0 / 16px 16px;
    overflow: hidden;
  }
  .preview-image img {
    display: block;
    max-width: 100%;
    height: auto;
    object-fit: contain;
  }
  .preview-image p {
    padding: 12px;
    font-size: calc(12px * var(--text-scale, 1));
    overflow-wrap: anywhere;
  }
  figcaption {
    margin-top: 6px;
    font-size: calc(12px * var(--text-scale, 1));
    font-weight: 600;
  }
  .preview-error {
    font-size: calc(12px * var(--text-scale, 1));
    color: var(--danger);
  }
  .scaled-note {
    display: block;
    margin-top: 6px;
    font-weight: 400;
  }
</style>
