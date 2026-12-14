<script lang="ts">
  import type { AppInfo, EncoderCapabilityInfo, InputFile, Settings } from '../../../shared/types';
  import { applyPreset, defaultSettings } from '../../../shared/settings';
  import { readActiveTab, saveActiveTab } from '../lib/preferences/active-tabs';
  import { resetEncodingPage, type EncodingPage } from '../../../shared/encoding-settings';
  const defaults = defaultSettings();
  import { Button, Select } from './ui/controls';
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
  const pageDefaults = $derived(
    resetEncodingPage(settings, activeSection as EncodingPage, cpu?.recommendedJobs)
  );
  const pageIsDefault = $derived(
    (Object.keys(settings) as (keyof Settings)[]).every(
      (key) => settings[key] === pageDefaults[key]
    )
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
  const noAlphaInputs = $derived(
    files.length > 0 &&
      files.every(
        (file) => /\.(?:jpe?g|jpe|jfif)$/i.test(file.name) || file.alphaChannel === 'none'
      )
  );
  const onlyJpegTranscode = $derived(
    onlyJpegInputs && !settings.forceVardct && settings.outputBitDepth === 'auto'
  );
  function unsupported(option: string): boolean {
    return (
      capabilities?.encoderPath === settings.cjxlPath &&
      !capabilities.supportedOptions.includes(option)
    );
  }
  const unsupportedConfigured = $derived(
    (unsupported('--faster_decoding') && settings.fasterDecoding !== defaults.fasterDecoding) ||
      (unsupported('--alpha_distance') && settings.alphaDistance !== defaults.alphaDistance) ||
      (unsupported('--group_order') && settings.groupOrder !== defaults.groupOrder) ||
      (unsupported('--buffering') && settings.buffering !== defaults.buffering)
  );
  function resetUnsupported(): void {
    update({
      fasterDecoding: unsupported('--faster_decoding')
        ? defaults.fasterDecoding
        : settings.fasterDecoding,
      alphaDistance: unsupported('--alpha_distance')
        ? defaults.alphaDistance
        : settings.alphaDistance,
      groupOrder: unsupported('--group_order') ? defaults.groupOrder : settings.groupOrder,
      buffering: unsupported('--buffering') ? defaults.buffering : settings.buffering
    });
  }
  function update(patch: Partial<Settings>): void {
    onchange({ ...settings, ...patch, preset: 'custom' });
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
            disabled={disabled || pageIsDefault}
            onclick={() => (pendingReset = activeSection as EncodingPage)}
          >
            Reset this page's settings
          </Button>
        </div>
        <fieldset class="tab-content" {disabled}>
          {#if checkingCapabilities}<p class="hint" role="status">
              Checking selected encoder options…
            </p>{/if}
          {#if capabilityError}<p class="hint" role="alert">
              Encoder option check failed: {capabilityError} Options will be checked again before encoding.
            </p>{/if}
          {#if unsupportedConfigured && !onlyJpegTranscode}
            <p class="hint">
              The selected encoder does not support some configured advanced options.
            </p>
            <Button onclick={resetUnsupported}>Reset unsupported options</Button>
          {/if}
          {#if unsupported('--keep_invisible') && !onlyJpegTranscode}
            <p class="hint">
              This encoder cannot confirm transparent RGB preservation. Choose a compatible encoder
              before re-encoding pixels.
            </p>
          {/if}
          {#if settings.outputBitDepth !== 'auto'}
            <p class="hint">Explicit output depth requires JPEG pixel re-encoding.</p>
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
                        <option value="screenshot">Screenshot · lossless</option>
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
                      text: 'Auto keeps decoded precision, including supported high-bit-depth and floating-point images. Lower settings can cause banding; higher settings cannot restore detail. Bit depth does not convert HDR to SDR. Choosing a depth re-encodes JPEG pixels and disables JPEG fallback. Alpha keeps its decoded precision.',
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
                        <option value="auto">Auto (preserve precision)</option><option value="8">
                          8-bit
                        </option>
                        <option value="10">10-bit</option><option value="12">12-bit</option><option
                          value="16"
                        >
                          16-bit
                        </option>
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
              <SettingsGroup
                title="Encoding effort"
                onreset={settings.effort !== defaults.effort
                  ? () => update({ effort: defaults.effort })
                  : undefined}
                resetDisabled={disabled}
              >
                <SettingsRow>
                  <SliderField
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
                  />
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

{#if pendingReset}
  <ConfirmDialog
    open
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

<style>
  .encoding-settings {
    min-width: 0;
  }
  .encoding-actions {
    display: flex;
    justify-content: flex-end;
    margin-bottom: 16px;
  }
  fieldset {
    padding: 0;
  }
  .encoding-layout-container {
    container-type: inline-size;
    min-width: 0;
  }
  .encoding-layout {
    display: grid;
    grid-template-columns: minmax(130px, 180px) minmax(0, 1fr);
    align-items: start;
    gap: 18px;
  }
  [role='tabpanel'] {
    min-width: 0;
  }
  @container (max-width: 800px) {
    .encoding-layout {
      grid-template-columns: minmax(0, 1fr);
      gap: 12px;
    }
  }
  .tab-content {
    margin-top: 0;
  }
  .quality-settings {
    display: grid;
    gap: 18px;
    min-width: 0;
  }
  .quality-control {
    min-width: 0;
  }
</style>
