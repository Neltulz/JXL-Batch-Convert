<script lang="ts">
  import type { AppInfo, EncoderCapabilityInfo, InputFile, Settings } from '../../../shared/types';
  import { applyPreset, defaultSettings, matchingPreset } from '../../../shared/settings';
  import { readActiveTab, saveActiveTab } from '../lib/preferences/active-tabs';
  import { resetAllEncodingPages, resetEncodingPage, type EncodingPage } from '../../../shared/encoding-settings';
  const defaults = defaultSettings();
  import { Button, Checkbox, Select } from './ui/controls';
  import { ResponsiveField } from './ui/layout';
  import SettingsGroup from './ui/layout/SettingsGroup.svelte';
  import SettingsRow from './ui/layout/SettingsRow.svelte';
  import SliderField from './ui/controls/SliderField.svelte';
  import AdvancedEncoding from './encoding/AdvancedEncoding.svelte';
  import ResourceLimits from './encoding/ResourceLimits.svelte';
  import CpuSettings from './encoding/CpuSettings.svelte';
  import SettingsTabs from './ui/layout/SettingsTabs.svelte';
  import ConfirmDialog from './ui/overlays/ConfirmDialog.svelte';
  import QualityDistance from './encoding/QualityDistance.svelte';
  import { effortColor, effortName } from './encoding/effort-display';
  let {
    settings,
    cpu,
    disabled,
    files = [],
    capabilities = null,
    checkingCapabilities = false,
    capabilityError = '',
    onchange
  }: {
    settings: Settings;
    cpu?: AppInfo['cpu'];
    disabled: boolean;
    files?: InputFile[];
    capabilities?: EncoderCapabilityInfo | null;
    checkingCapabilities?: boolean;
    capabilityError?: string;
    onchange: (settings: Settings) => void;
  } = $props();
  let activeSection = $state(readActiveTab('encoding'));
  let pendingReset = $state<EncodingPage | null>(null);
  let confirmResetAll = $state(false);
  let confirmUnsupportedReset = $state(false);
  const pageDefaults = $derived(
    resetEncodingPage(settings, activeSection as EncodingPage, cpu?.recommendedJobs)
  );
  const pageIsDefault = $derived(
    (Object.keys(settings) as (keyof Settings)[]).every(
      (key) => settings[key] === pageDefaults[key]
    )
  );
  const allDefaults = $derived(resetAllEncodingPages(settings, cpu?.recommendedJobs));
  const allPagesDefault = $derived(
    (Object.keys(settings) as (keyof Settings)[]).every((key) => settings[key] === allDefaults[key])
  );
  const tabs = [
    { id: 'quality', label: 'Quality' },
    { id: 'cpu', label: 'CPU & Jobs' },
    { id: 'advanced', label: 'Advanced Encoding' },
    { id: 'resources', label: 'Resource Limits' }
  ];
  const onlyJpegInputs = $derived(
    files.length > 0 && files.every((file) => /\.(?:jpe?g|jpe|jfif)$/i.test(file.name))
  );
  const comparisonAvailable = $derived(
    settings.distance > 0 || files.some((file) => (file.encodingOverrides?.distance ?? 0) > 0)
  );
  const noAlphaInputs = $derived(
    files.length > 0 &&
      files.every(
        (file) => !/\.(?:png|jxl)$/i.test(file.name) || file.alphaChannel === 'none'
      )
  );
  const onlyJpegTranscode = $derived(
    onlyJpegInputs && !settings.forceVardct && settings.outputBitDepth === 'auto'
  );
  const noPerformanceInputs = $derived(
    files.length > 0 && files.every((file) =>
      !/\.(?:png|jxl|tiff?)$/i.test(file.name) &&
      !(/\.(?:jpe?g|jpe|jfif)$/i.test(file.name) && settings.distance > 0 &&
        (settings.forceVardct || settings.outputBitDepth !== 'auto'))
    )
  );
  function unsupported(option: string): boolean {
    return (
      capabilities?.encoderPath === settings.cjxlPath &&
      !capabilities.supportedOptions.includes(option)
    );
  }
  const encoderOptions = {
    progressive: '--progressive',
    groupOrder: '--group_order',
    fasterDecoding: '--faster_decoding',
    alphaDistance: '--alpha_distance',
    keepInvisible: '--keep_invisible',
    buffering: '--buffering',
    noise: '--photon_noise_iso',
    outputBitDepth: '--override_bitdepth'
  } as const;
  const unsupportedConfigured = $derived(
    (Object.keys(encoderOptions) as (keyof typeof encoderOptions)[]).filter(
      (key) => settings[key] !== defaults[key] && unsupported(encoderOptions[key])
    )
  );
  function resetUnsupported(): void {
    update(Object.fromEntries(unsupportedConfigured.map((key) => [key, defaults[key]])));
  }
  function update(patch: Partial<Settings>): void {
    const next = { ...settings, ...patch };
    const presetFields: (keyof Settings)[] = [
      'distance', 'effort', 'mathMode', 'forceVardct', 'progressive',
      'noise', 'fasterDecoding', 'alphaDistance', 'keepInvisible', 'groupOrder', 'buffering'
    ];
    const encodingChanged = presetFields.some((key) => key in patch && next[key] !== settings[key]);
    onchange({ ...next, preset: encodingChanged ? matchingPreset(next) : settings.preset });
  }
  function updateNumber(
    key:
      | 'distance'
      | 'effort'
      | 'maxJobs'
      | 'noiseIso'
      | 'fasterDecoding'
      | 'alphaDistance'
      | 'encoderTimeoutMinutes'
      | 'minFreeDiskMiB'
      | 'minFreeMemoryMiB'
      | 'estimatedJobMemoryMiB',
    input: HTMLInputElement
  ): void {
    if (input.validity.valid && Number.isFinite(input.valueAsNumber))
      update({ [key]: input.valueAsNumber });
  }
</script>

<div class="encoding-settings">
  <div class="encoding-layout-container">
    <div class="encoding-layout">
      <SettingsTabs
        orientation="vertical"
        {tabs}
        bind:value={activeSection}
        onvaluechange={(value) => saveActiveTab('encoding', value)}
        label="Encoding settings"
        idPrefix="encoding-settings"
      />
      {#each tabs as tab (tab.id)}
        {#if tab.id !== activeSection}<div
            role="tabpanel"
            id={`encoding-settings-${tab.id}-panel`}
            aria-labelledby={`encoding-settings-${tab.id}-tab`}
            hidden
          ></div>{/if}
      {/each}
      <div
        role="tabpanel"
        id={`encoding-settings-${activeSection}-panel`}
        aria-labelledby={`encoding-settings-${activeSection}-tab`}
      >
        <div class="encoding-actions">
          <Button
            size="sm"
            variant="danger"
            disabled={disabled || allPagesDefault}
            onclick={() => (confirmResetAll = true)}
          >Reset all pages</Button>
          <Button
            size="sm"
            variant="danger"
            disabled={disabled || pageIsDefault}
            onclick={() => (pendingReset = activeSection as EncodingPage)}
          >
            Reset this page's settings
          </Button>
        </div>
        <div class="settings-page-scroll">
        <fieldset class="tab-content" {disabled}>
          {#if checkingCapabilities}<p class="hint" role="status">
              Checking selected encoder options…
            </p>{/if}
          {#if capabilityError}<p class="hint" role="alert">
              Encoder option check failed: {capabilityError} Options will be checked again before encoding.
            </p>{/if}
          {#if unsupportedConfigured.length > 0}
            <p class="hint">
              The selected encoder does not support some configured options.
            </p>
            <Button variant="danger" onclick={() => (confirmUnsupportedReset = true)}>Reset unsupported options</Button>
          {/if}
          {#if unsupported('--keep_invisible') && !onlyJpegTranscode}
            <p class="hint">
              This encoder cannot confirm transparent RGB preservation. Choose a compatible encoder
              before re-encoding pixels.
            </p>
          {/if}
          {#if settings.outputBitDepth !== 'auto'}
              <p class="hint">Explicit output depth uses JPEG pixel re-encoding with no lossless fallback.</p>
          {/if}
          {#if activeSection === 'quality'}
            <div class="quality-settings">
              <SettingsGroup
                title="Image settings"
                onreset={settings.preset !== defaults.preset ||
                settings.outputBitDepth !== defaults.outputBitDepth
                  ? () =>
                      onchange({
                        ...(settings.preset !== defaults.preset
                          ? applyPreset(settings, 'default')
                          : settings),
                        outputBitDepth: defaults.outputBitDepth
                      })
                  : undefined}
                resetDisabled={disabled}
              >
                <SettingsRow>
                  <ResponsiveField
                    label="Preset"
                    onreset={settings.preset !== defaults.preset
                      ? () => onchange(applyPreset(settings, 'default'))
                      : undefined}
                    resetDisabled={disabled}
                  >
                    {#snippet children(attributes)}<Select
                        {...attributes}
                        fitOptions
                        {disabled}
                        value={settings.preset}
                        onchange={(event) =>
                          onchange(
                            applyPreset(settings, event.currentTarget.value as Settings['preset'])
                          )}
                      >
                        <option value="default">Default · d1.0 / e7</option>
                        <option value="middle">Middle Road · d1.5 / e5</option>
                        <option value="lossless">Lossless</option>
                        <option value="near-lossless">Near lossless · d0.1</option>
                        <option value="custom">Custom</option>
                      </Select>{/snippet}
                  </ResponsiveField>
                </SettingsRow>
                <SettingsRow>
                  <ResponsiveField
                    label="Output bit depth"
                    onreset={settings.outputBitDepth !== defaults.outputBitDepth
                      ? () => onchange({ ...settings, outputBitDepth: defaults.outputBitDepth })
                      : undefined}
                    resetDisabled={disabled}
                    help={{
                      heading: 'Output bit depth',
                      text: 'Auto keeps decoded precision. PNG and supported lossy JPEG re-encoding accept all listed depths. Other formats have their own precision limits. Lower settings can cause banding; higher settings cannot restore detail. Alpha keeps its decoded precision.',
                      footer: 'Recommended: Auto.',
                      tone: 'positive'
                    }}
                  >
                    {#snippet children(attributes)}<Select
                        {...attributes}
                        fitOptions
                        value={String(settings.outputBitDepth)}
                        onchange={(event) =>
                          onchange({
                            ...settings,
                            outputBitDepth:
                              event.currentTarget.value === 'auto'
                                ? 'auto'
                                : (Number(event.currentTarget.value) as 8 | 10 | 12 | 16)
                          })}
                      >
                        <option value="auto">Auto (preserve precision)</option>
                        {#each [8, 10, 12, 16] as depth}
                          <option value={String(depth)} disabled={unsupported('--override_bitdepth')}>
                            {depth}-bit
                          </option>
                        {/each}
                      </Select>{/snippet}
                  </ResponsiveField>
                </SettingsRow>
              </SettingsGroup>
              <div class="quality-control">
                <QualityDistance
                  distance={settings.distance}
                  defaultDistance={defaults.distance}
                  disabled={disabled || onlyJpegTranscode}
                  onchange={(distance) => update({ distance })}
                />
              </div>
              <div class="comparison-section" class:inactive={!comparisonAvailable}>
                <SettingsGroup
                  title="Lossless comparison"
                  help={{
                    heading: 'Compare output file sizes',
                    text: 'Compare the chosen quality with optional pixel-lossless encoding and, for JPEG pixel re-encoding, a lossless JPEG transcode. Pixel lossless preserves the decoded image pixels; a JPEG transcode also allows recovery of the exact original JPEG file. The size limit is measured against the smallest result: prefer the JPEG transcode if it qualifies, then pixel lossless, then the chosen quality. Extra conversions can make compression take much longer and use more temporary disk space. IFF pixel-lossless comparison supports RGB8, not RGBA16. Format and verification limits still apply.',
                    footer: 'Default: off.'
                  }}
                >
                  <SettingsRow>
                    <Checkbox
                      label="Prefer pixel lossless when file sizes are close"
                      checked={settings.compareNearLossless}
                      disabled={disabled || !comparisonAvailable}
                      oncheckedchange={(compareNearLossless) => onchange({ ...settings, compareNearLossless })}
                    />
                  </SettingsRow>
                  <SettingsRow>
                    <Checkbox
                      label="Also compare lossless JPEG transcode"
                      checked={settings.compareJpegTranscode}
                      disabled={disabled || !comparisonAvailable}
                      oncheckedchange={(compareJpegTranscode) => onchange({ ...settings, compareJpegTranscode })}
                    />
                  </SettingsRow>
                  <SettingsRow>
                    <SliderField
                      horizontal
                      label="Allow lossless to be larger (%)"
                      value={settings.compareLosslessThresholdPercent}
                      min={0}
                      max={10}
                      step={1}
                      resetValue={defaults.compareLosslessThresholdPercent}
                      describeValue={(value) => `${value}%`}
                      disabled={disabled || !comparisonAvailable || !(settings.compareNearLossless || settings.compareJpegTranscode)}
                      onvaluechange={(compareLosslessThresholdPercent) => update({ compareLosslessThresholdPercent })}
                    />
                  </SettingsRow>
                </SettingsGroup>
              </div>
              <SettingsGroup
                title="Encoding effort"
                onreset={settings.effort !== defaults.effort
                  ? () => update({ effort: defaults.effort })
                  : undefined}
                resetDisabled={disabled}
              >
                <SettingsRow>
                  {#key settings.preset}<SliderField
                    horizontal
                    label="Effort"
                    quietInput
                    showLabelReset
                    help={{
                      heading: 'Encoding effort',
                      text: 'Lower effort is faster but can make larger files. Higher effort takes longer for potentially smaller files. In lossless mode, pixels remain lossless at every effort.',
                      footer: `Recommended: ${defaults.effort} (default).`,
                      tone: 'positive'
                    }}
                    min={1}
                    max={11}
                    resetValue={defaults.effort}
                    value={settings.effort}
                    colorForValue={effortColor}
                    describeValue={effortName}
                    warningForValue={(effort) =>
                      effort >= 10
                        ? {
                            heading: `Effort ${effort}`,
                            text:
                              effort === 11
                                ? 'Expert mode can take exceptionally long for modest savings. It is intended for lossless compression; encoder support varies.'
                                : 'This setting can take much longer for relatively small file-size savings.',
                            footer: 'Recommended for most batches: 7.',
                            tone: 'warning'
                          }
                        : undefined}
                    onvaluechange={(effort) => update({ effort })}
                  />{/key}
                </SettingsRow>
              </SettingsGroup>
            </div>
          {:else if activeSection === 'cpu'}
            <CpuSettings {settings} {cpu} {update} />
          {:else if activeSection === 'advanced'}
            <AdvancedEncoding
              {settings}
              {onlyJpegTranscode}
              {noAlphaInputs}
              {noPerformanceInputs}
              {unsupported}
              {update}
              {updateNumber}
            />
          {:else if activeSection === 'resources'}
            <ResourceLimits {settings} {update} />
          {/if}
        </fieldset>
        </div>
      </div>
    </div>
  </div>
</div>

{#if pendingReset}
  <ConfirmDialog
    open
    destructive
    title="Reset page settings?"
    message={`Reset ${tabs.find((tab) => tab.id === pendingReset)?.label ?? 'this page'} settings to their defaults? Other pages will not change.`}
    confirmLabel="Reset settings"
    oncancel={() => (pendingReset = null)}
    onconfirm={() => {
      const page = pendingReset;
      pendingReset = null;
      if (!disabled && page) onchange(resetEncodingPage(settings, page, cpu?.recommendedJobs));
    }}
  />
{/if}
{#if confirmResetAll}
  <ConfirmDialog
    open
    destructive
    title="Reset all encoding pages?"
    message="Reset Quality, CPU & Jobs, Advanced Encoding, and Resource Limits to their defaults? Output, other application settings, and per-file choices will not change."
    confirmLabel="Reset all pages"
    oncancel={() => (confirmResetAll = false)}
    onconfirm={() => {
      confirmResetAll = false;
      if (!disabled) onchange(resetAllEncodingPages(settings, cpu?.recommendedJobs));
    }}
  />
{/if}
{#if confirmUnsupportedReset}
  <ConfirmDialog
    open
    destructive
    title="Reset unsupported options?"
    message="Reset the unsupported configured encoder options to their defaults? Your current values for those options will be lost."
    confirmLabel="Reset options"
    oncancel={() => (confirmUnsupportedReset = false)}
    onconfirm={() => {
      confirmUnsupportedReset = false;
      if (!disabled) resetUnsupported();
    }}
  />
{/if}

<style>
  .encoding-settings {
    min-width: 0;
    height: 100%;
    min-height: 0;
  }
  .encoding-actions {
    display: flex;
    flex: none;
    justify-content: flex-end;
    flex-wrap: wrap;
    gap: 6px;
    padding: var(--section-space) var(--section-space) 16px 0;
  }
  fieldset {
    padding: 0;
  }
  .encoding-layout-container {
    container-type: inline-size;
    min-width: 0;
    height: 100%;
  }
  .encoding-layout {
    display: grid;
    height: 100%;
    min-height: 0;
    grid-template-columns: minmax(130px, 180px) minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr);
    align-items: stretch;
    gap: var(--section-space);
    padding: 0 0 0 var(--section-space);
  }
  [role='tabpanel']:not([hidden]) {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .settings-page-scroll {
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: auto;
    scrollbar-gutter: stable both-edges;
    padding-inline-end: var(--section-space);
    padding-block-end: var(--section-space);
  }
  @container (max-width: 800px) {
    .encoding-layout {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: auto minmax(0, 1fr);
      row-gap: 0;
    }
  }
  .tab-content {
    margin-top: 0;
  }
  .quality-settings {
    display: grid;
    gap: var(--section-space);
    min-width: 0;
  }
  .quality-control {
    min-width: 0;
  }
  .comparison-section.inactive :global(.group-heading h3) {
    opacity: 0.5;
  }
</style>
