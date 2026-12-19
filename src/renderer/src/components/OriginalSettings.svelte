<script lang="ts">
  import type { AppController } from '../lib/controller.svelte';
  import type { Settings } from '../../../shared/types';
  import { defaultSettings } from '../../../shared/settings';
  import { settingsObjectSchema } from '../../../shared/settings-schema';
  import { resetOutputPage, type OutputPage } from '../../../shared/output-settings';
  import { settingsGroupReset } from '../../../shared/settings-group-reset';
  import { Checkbox, Select, TextInput } from './ui/controls';
  import { ResponsiveField } from './ui/layout';
  import SettingsGroup from './ui/layout/SettingsGroup.svelte';
  import SettingsRow from './ui/layout/SettingsRow.svelte';
  import NoLagTooltipTrigger from './ui/overlays/NoLagTooltipTrigger.svelte';
  import ResetIcon from './ui/controls/ResetIcon.svelte';
  let {
    model,
    section = 'all'
  }: {
    model: AppController;
    section?: 'all' | 'original-handling' | 'protected-originals' | 'moved-original-filenames';
  } = $props();
  function update(patch: Partial<Settings>): void {
    model.updateSettings({ ...model.settings, ...patch });
  }
  const defaults = defaultSettings();
  function groupReset(page: OutputPage): (() => void) | undefined {
    const reset = resetOutputPage(model.settings, page);
    return (Object.keys(reset) as (keyof Settings)[]).some(
      (key) => reset[key] !== model.settings[key]
    )
      ? () => model.updateSettings(resetOutputPage(model.settings, page))
      : undefined;
  }
</script>

<div class="original-settings">
  {#if section === 'all' || section === 'original-handling'}
    <SettingsGroup
      title="Original handling"
      onreset={groupReset('original-handling')}
      resetDisabled={model.running || !model.ready}
    >
      <SettingsRow>
        <ResponsiveField
          label="After successful conversion"
          onreset={model.settings.originalAction !== defaults.originalAction
            ? () => update({ originalAction: defaults.originalAction })
            : undefined}
          resetDisabled={model.running || !model.ready}
          help={{
            heading: 'Original files',
            text: 'Move, Recycle Bin and permanent deletion require protection enabled. JPEG reconstruction must match every byte. Supported still images must match in pixels, transparency, precision and color, with no unverified metadata. Windows restores recycled files to a staging folder beside the source. Permanent deletion cannot be undone.'
          }}
        >
          {#snippet children(attributes)}<Select
              fitOptions
              {...attributes}
              value={model.settings.originalAction}
              onchange={(event) =>
                update({
                  originalAction: event.currentTarget.value as Settings['originalAction']
                })}
            >
              <option value="keep">Keep original in place</option>
              <option value="recycle">Recycle Bin</option>
              <option value="move">Move original to a subfolder</option>
              <option value="delete">Permanently delete original</option>
            </Select>{/snippet}
        </ResponsiveField>
      </SettingsRow>
      {#if model.settings.originalAction === 'recycle'}
        <p class="hint">
          Windows restores files to a .jxl-recycle-… folder beside the original. Check recycle
          staging records in Recovery if the operation is interrupted.
        </p>
      {/if}
      <SettingsRow>
        <div class="checkbox-help">
          <Checkbox
            label="Keep original in place when output isn't smaller (delete, recycle, or archive)"
            checked={model.settings.keepOriginalIfNotSmaller}
            oncheckedchange={(keepOriginalIfNotSmaller) => update({ keepOriginalIfNotSmaller })}
          /><ResetIcon visible={model.settings.keepOriginalIfNotSmaller !== defaults.keepOriginalIfNotSmaller}
              label="Keep original in place when output isn't smaller (delete, recycle, or archive)"
              disabled={model.running || !model.ready}
              onreset={() =>
                update({ keepOriginalIfNotSmaller: defaults.keepOriginalIfNotSmaller })} />
        </div>
      </SettingsRow>
      <SettingsRow>
        <div class="checkbox-help">
          <Checkbox
            label="Allow original actions when sRGB is assumed"
            checked={model.settings.allowAssumedSrgbOriginalActions}
            oncheckedchange={(allowAssumedSrgbOriginalActions) => update({ allowAssumedSrgbOriginalActions })}
          />
          <NoLagTooltipTrigger
            label="About original actions on untagged images"
            text={{
              heading: 'Untagged images',
              text: 'Enable only if you know your untagged images use sRGB. With “Assume untagged images are sRGB” enabled, supported PNG, BMP, GIF, WebP, TGA and TIFF files can qualify for the selected action, including permanent deletion. Exact sample and metadata checks still apply. The original color space cannot be proven without a tag.'
            }}
          />
          <ResetIcon visible={model.settings.allowAssumedSrgbOriginalActions}
            label="Allow original actions when sRGB is assumed"
            disabled={model.running || !model.ready}
            onreset={() => update({ allowAssumedSrgbOriginalActions: false })} />
        </div>
      </SettingsRow>
      {#if model.settings.originalAction === 'move' || (model.settings.protectOriginals && model.settings.protectedOriginalAction === 'archive')}
        <SettingsRow>
          <ResponsiveField
            label="Originals subfolder"
            onreset={model.settings.originalSubfolder !== defaults.originalSubfolder
              ? () => update({ originalSubfolder: defaults.originalSubfolder })
              : undefined}
            resetDisabled={model.running || !model.ready}
          >
            {#snippet children(attributes)}<TextInput
                {...attributes}
                value={model.settings.originalSubfolder}
                resetValue={defaults.originalSubfolder}
                maxlength={100}
                onchange={(event) => {
                  if (event.currentTarget.value)
                    update({ originalSubfolder: event.currentTarget.value });
                }}
              />{/snippet}
          </ResponsiveField>
        </SettingsRow>
      {/if}
    </SettingsGroup>
  {/if}
  {#if section === 'all' || section === 'protected-originals'}
    <SettingsGroup
      title="Protected originals"
      onreset={settingsGroupReset(
        model.settings,
        defaults,
        ['protectOriginals', 'protectedOriginalAction'],
        update
      )}
      resetDisabled={model.running || !model.ready}
    >
      <SettingsRow>
        <div class="checkbox-help">
          <Checkbox
            label="Protect originals with content JXL won't preserve"
            checked={model.settings.protectOriginals}
            oncheckedchange={(protectOriginals) => update({ protectOriginals })}
          /><ResetIcon visible={model.settings.protectOriginals !== defaults.protectOriginals}
              label="Protect originals with content JXL won't preserve"
              disabled={model.running || !model.ready}
              onreset={() => update({ protectOriginals: defaults.protectOriginals })} />
        </div>
      </SettingsRow>
      {#if model.settings.protectOriginals}
        <SettingsRow>
          <ResponsiveField
            label="Protected originals"
            onreset={model.settings.protectedOriginalAction !== defaults.protectedOriginalAction
              ? () => update({ protectedOriginalAction: defaults.protectedOriginalAction })
              : undefined}
            resetDisabled={model.running || !model.ready}
            help={{
              heading: 'Protected originals',
              text: 'Move preserves the original in a subfolder without overwriting existing files. It requires a verified PNG, raster, EXR or IFF conversion with matching source and output identities. Archive verifies a 7-Zip copy and keeps the source. Unsupported conversions stay in place for review.'
            }}
          >
            {#snippet children(attributes)}<Select
                fitOptions
                {...attributes}
                value={model.settings.protectedOriginalAction}
                onchange={(event) =>
                  update({
                    protectedOriginalAction: event.currentTarget
                      .value as Settings['protectedOriginalAction']
                  })}
              >
                <option value="keep">Keep in place for review</option>
                <option value="move">Move to a subfolder</option>
                <option value="archive">Archive with 7-Zip; retain original</option>
              </Select>{/snippet}
          </ResponsiveField>
        </SettingsRow>
      {/if}
    </SettingsGroup>
    {#if model.settings.protectOriginals && ['move', 'archive'].includes(model.settings.protectedOriginalAction)}
      <SettingsGroup
        title="Originals destination"
        onreset={settingsGroupReset(
          model.settings,
          defaults,
          ['protectedOriginalDestination', 'protectedCustomSubfolder', 'originalSubfolder'],
          update
        )}
        resetDisabled={model.running || !model.ready}
      >
        <SettingsRow>
          <ResponsiveField
            label="Destination"
            help="The input folder option keeps protected files in place, or puts 7-Zip archives beside them."
          >
            {#snippet children(attributes)}<Select
                {...attributes}
                fitOptions
                value={model.settings.protectedOriginalDestination}
                onchange={(event) =>
                  update({
                    protectedOriginalDestination: event.currentTarget
                      .value as Settings['protectedOriginalDestination']
                  })}
              >
                <option value="configured">Use Configured Originals Subfolder</option>
                <option value="custom">Use Custom Originals Subfolder</option>
                <option value="input">Input folder (no subfolder)</option>
              </Select>{/snippet}
          </ResponsiveField>
        </SettingsRow>
        {#if model.settings.protectedOriginalDestination !== 'input'}
          {@const custom = model.settings.protectedOriginalDestination === 'custom'}
          <SettingsRow>
            <ResponsiveField
              label={custom ? 'Custom originals subfolder' : 'Originals subfolder'}
              help={custom
                ? 'Used only for protected originals and their 7-Zip archives.'
                : 'This folder is also used for non-protected originals.'}
              onreset={custom
                ? model.settings.protectedCustomSubfolder !== defaults.protectedCustomSubfolder
                  ? () => update({ protectedCustomSubfolder: defaults.protectedCustomSubfolder })
                  : undefined
                : model.settings.originalSubfolder !== defaults.originalSubfolder
                  ? () => update({ originalSubfolder: defaults.originalSubfolder })
                  : undefined}
              resetDisabled={model.running || !model.ready}
            >
              {#snippet children(attributes)}<TextInput
                  {...attributes}
                  value={custom
                    ? model.settings.protectedCustomSubfolder
                    : model.settings.originalSubfolder}
                  resetValue={custom
                    ? defaults.protectedCustomSubfolder
                    : defaults.originalSubfolder}
                  maxlength={100}
                  required
                  onchange={(event) => {
                    const value = event.currentTarget.value;
                    if (settingsObjectSchema.shape.originalSubfolder.safeParse(value).success)
                      update(
                        custom ? { protectedCustomSubfolder: value } : { originalSubfolder: value }
                      );
                  }}
                />{/snippet}
            </ResponsiveField>
          </SettingsRow>
        {/if}
      </SettingsGroup>
    {/if}
    {#if model.settings.protectOriginals && model.settings.protectedOriginalAction === 'archive'}
      <SettingsGroup
        title="7-Zip archive"
        onreset={settingsGroupReset(
          model.settings,
          defaults,
          ['archivePreset', 'archiveThreads', 'archiveThumbnail'],
          update
        )}
        resetDisabled={model.running || !model.ready}
      >
        <SettingsRow>
          <ResponsiveField
            label="7-Zip compression preset"
            onreset={model.settings.archivePreset !== defaults.archivePreset
              ? () => update({ archivePreset: defaults.archivePreset })
              : undefined}
            resetDisabled={model.running || !model.ready}
            help={{
              heading: '7-Zip compression',
              text: 'Higher compression can take more time and memory. Store saves the original without compression.'
            }}
          >
            {#snippet children(attributes)}<Select
                fitOptions
                {...attributes}
                value={model.settings.archivePreset}
                onchange={(event) =>
                  update({
                    archivePreset: event.currentTarget.value as Settings['archivePreset']
                  })}
              >
                <option value="store">Store</option>
                <option value="fastest">Fastest</option>
                <option value="fast">Fast</option>
                <option value="normal">Normal</option>
                <option value="maximum">Maximum</option>
                <option value="ultra">Ultra</option>
              </Select>{/snippet}
          </ResponsiveField>
        </SettingsRow>
        <SettingsRow>
          <ResponsiveField
            label="7-Zip CPU threads"
            onreset={model.settings.archiveThreads !== defaults.archiveThreads
              ? () => update({ archiveThreads: defaults.archiveThreads })
              : undefined}
            resetDisabled={model.running || !model.ready}
            help={{
              heading: '7-Zip CPU threads',
              text: 'Limits the number of threads used when compressing each original.'
            }}
          >
            {#snippet children(attributes)}<Select
                fitOptions
                {...attributes}
                value={String(model.settings.archiveThreads)}
                onchange={(event) => update({ archiveThreads: Number(event.currentTarget.value) })}
              >
                {#each Array.from({ length: 16 }, (_, index) => index + 1) as threads}<option
                    value={String(threads)}
                  >
                    {threads}
                  </option>{/each}
              </Select>{/snippet}
          </ResponsiveField>
        </SettingsRow>
        <SettingsRow>
          <div class="checkbox-help">
            <Checkbox
              label="Include a medium JXL preview in the archive"
              checked={model.settings.archiveThumbnail}
              oncheckedchange={(archiveThumbnail) => update({ archiveThumbnail })}
            />
            <NoLagTooltipTrigger
              label="About archive preview"
              text={{
                heading: 'Archive preview',
                text: 'An 8-bit display-ready preview is included at up to 1600 pixels on its longest side, without enlarging smaller images. HDR previews are tone-mapped. If generation fails, the original is kept.'
              }}
            />
            <ResetIcon visible={model.settings.archiveThumbnail !== defaults.archiveThumbnail}
                label="Include a medium JXL preview in the archive"
                disabled={model.running || !model.ready}
                onreset={() => update({ archiveThumbnail: defaults.archiveThumbnail })} />
          </div>
        </SettingsRow>
      </SettingsGroup>
    {/if}
  {/if}
  {#if section === 'all' || section === 'moved-original-filenames'}
    <SettingsGroup
      title="Moved original filenames"
      onreset={groupReset('moved-original-filenames')}
      resetDisabled={model.running || !model.ready}
    >
      {#if model.settings.originalAction !== 'move' && !(model.settings.protectOriginals && model.settings.protectedOriginalAction === 'move')}
        <SettingsRow>
          <p class="hint">
            These filename settings apply when originals or protected originals are moved.
          </p>
        </SettingsRow>
      {/if}
      <SettingsRow>
        <ResponsiveField
          label="Moved original prefix"
          onreset={model.settings.originalPrefix !== defaults.originalPrefix
            ? () => update({ originalPrefix: defaults.originalPrefix })
            : undefined}
          resetDisabled={model.running || !model.ready}
        >
          {#snippet children(attributes)}<TextInput
              {...attributes}
              value={model.settings.originalPrefix}
              maxlength={100}
              onchange={(event) => update({ originalPrefix: event.currentTarget.value })}
            />{/snippet}
        </ResponsiveField>
      </SettingsRow>
      <SettingsRow>
        <ResponsiveField
          label="Moved original suffix"
          onreset={model.settings.originalSuffix !== defaults.originalSuffix
            ? () => update({ originalSuffix: defaults.originalSuffix })
            : undefined}
          resetDisabled={model.running || !model.ready}
        >
          {#snippet children(attributes)}<TextInput
              {...attributes}
              value={model.settings.originalSuffix}
              maxlength={100}
              onchange={(event) => update({ originalSuffix: event.currentTarget.value })}
            />{/snippet}
        </ResponsiveField>
      </SettingsRow>
      <SettingsRow>
        <p class="hint">
          Example: {model.settings.originalPrefix}photo{model.settings.originalSuffix}.png
        </p>
      </SettingsRow>
    </SettingsGroup>
  {/if}
</div>

<style>
  .checkbox-help {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .original-settings {
    display: grid;
    gap: 12px;
    margin-top: 0;
  }
</style>
