<script lang="ts">
  import type { AppInfo, Settings } from '../../../../shared/types';
  import { balancedEncoderThreads } from '../../../../shared/cpu-recommendations';
  import { defaultSettings } from '../../../../shared/settings';
  import { settingsGroupReset } from '../../../../shared/settings-group-reset';
  import { ResponsiveField } from '../ui/layout';
  import SettingsGroup from '../ui/layout/SettingsGroup.svelte';
  import SettingsRow from '../ui/layout/SettingsRow.svelte';
  import SliderField from '../ui/controls/SliderField.svelte';
  import Switch from '../ui/controls/Switch.svelte';
  let {
    settings,
    cpu,
    update
  }: {
    settings: Settings;
    open?: boolean;
    onopenchange?: (open: boolean) => void;
    cpu?: AppInfo['cpu'];
    update: (patch: Partial<Settings>) => void;
  } = $props();
  const defaults = defaultSettings();
</script>

<SettingsGroup
  title="CPU allocation"
  onreset={settingsGroupReset(
    settings,
    { ...defaults, maxJobs: cpu?.recommendedJobs ?? defaults.maxJobs },
    ['maxJobs', 'encoderThreads', 'manualEncoderThreads'],
    update
  )}
>
  <SettingsRow>
    <ResponsiveField
      label="Automatic CPU balancing"
      helpLabel="About automatic CPU balancing"
      onreset={settings.encoderThreads !== 'auto'
        ? () =>
            update({
              encoderThreads: 'auto',
              manualEncoderThreads: settings.encoderThreads as number
            })
        : undefined}
      help={{
        heading: 'Automatic CPU balancing',
        text: cpu
          ? `Balances jobs and encoder threads for ${cpu.model} (${cpu.logicalThreads} available logical threads). Memory and batch size can reduce concurrency. Manual values are retained.`
          : 'Balances jobs and encoder threads for your CPU. Memory and batch size can reduce concurrency. Manual values are retained.',
        footer: cpu ? `Recommended: on (up to ${cpu.recommendedJobs} jobs).` : 'Recommended: on.',
        tone: 'positive'
      }}
    >
      {#snippet children(attributes)}<Switch
          {...attributes}
          label="Automatic CPU balancing"
          labelHidden
          textPosition="left"
          checked={settings.encoderThreads === 'auto'}
          oncheckedchange={(auto) =>
            update({
              encoderThreads: auto ? 'auto' : settings.manualEncoderThreads,
              manualEncoderThreads:
                typeof settings.encoderThreads === 'number'
                  ? settings.encoderThreads
                  : settings.manualEncoderThreads
            })}
        >
          {#snippet stateText({ checked })}{checked ? 'On' : 'Off'}{/snippet}
        </Switch>{/snippet}
    </ResponsiveField>
  </SettingsRow>
  <SettingsRow>
    <SliderField
      horizontal
      quietInput
      showLabelReset
      label="Jobs at once"
      help={{
        heading: 'Jobs at once',
        text: 'The maximum files converted at once in manual mode. The app may use fewer when memory is limited.',
        footer: cpu
          ? `Recommended: Auto (up to ${cpu.recommendedJobs} jobs on this CPU).`
          : 'Recommended: Auto.',
        tone: 'positive'
      }}
      min={1}
      max={32}
      disabled={settings.encoderThreads === 'auto'}
      resetValue={cpu?.recommendedJobs ?? defaults.maxJobs}
      value={settings.encoderThreads === 'auto'
        ? (cpu?.recommendedJobs ?? settings.maxJobs)
        : settings.maxJobs}
      onvaluechange={(maxJobs) => update({ maxJobs })}
    />
  </SettingsRow>
  <SettingsRow>
    <SliderField
      horizontal
      quietInput
      showLabelReset
      label="Encoder threads per job"
      help={{
        heading: 'Encoder threads per job',
        text: 'Auto shares CPU threads among active jobs; the displayed number is an estimate. In manual mode, 0 disables encoder multithreading. Decoders can use additional resources.',
        footer: 'Recommended: Auto.',
        tone: 'positive'
      }}
      min={0}
      max={64}
      disabled={settings.encoderThreads === 'auto'}
      resetValue={2}
      value={settings.encoderThreads === 'auto'
        ? balancedEncoderThreads(cpu?.logicalThreads ?? 4, cpu?.recommendedJobs ?? settings.maxJobs)
        : settings.encoderThreads}
      onvaluechange={(encoderThreads) =>
        update({ encoderThreads, manualEncoderThreads: encoderThreads })}
    />
  </SettingsRow>
</SettingsGroup>
