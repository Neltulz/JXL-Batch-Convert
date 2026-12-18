import { defaultSettings } from './settings';
import type { Settings } from './types';

export type OutputPage =
  | 'output-filenames'
  | 'output-folder'
  | 'original-handling'
  | 'protected-originals'
  | 'moved-original-filenames';

/** Reset the options belonging to one Output page. */
export function resetOutputPage(settings: Settings, page: OutputPage): Settings {
  const defaults = defaultSettings();
  switch (page) {
    case 'output-filenames':
      return {
        ...settings,
        appendNames: defaults.appendNames,
        filenameHdr: defaults.filenameHdr,
        filenameMode: defaults.filenameMode,
        filenameBitDepth: defaults.filenameBitDepth,
        filenameColor: defaults.filenameColor,
        filenameProgressive: defaults.filenameProgressive,
        filenameNoise: defaults.filenameNoise,
        stripFilenameBrackets: defaults.stripFilenameBrackets,
        outputPrefix: defaults.outputPrefix,
        outputSuffix: defaults.outputSuffix,
        existingAction: defaults.existingAction
      };
    case 'output-folder':
      return {
        ...settings,
        outputMode: defaults.outputMode,
        outputDir: defaults.outputDir,
        subfolder: defaults.subfolder,
        copyOutputCreationTime: defaults.copyOutputCreationTime,
        copyOutputModifiedTime: defaults.copyOutputModifiedTime
      };
    case 'original-handling':
      return {
        ...settings,
        originalAction: defaults.originalAction,
        originalSubfolder: defaults.originalSubfolder,
        allowAssumedSrgbOriginalActions: defaults.allowAssumedSrgbOriginalActions,
        keepOriginalIfNotSmaller: defaults.keepOriginalIfNotSmaller
      };
    case 'protected-originals':
      return {
        ...settings,
        protectOriginals: defaults.protectOriginals,
        protectedOriginalAction: defaults.protectedOriginalAction,
        protectedUseConfiguredSubfolder: defaults.protectedUseConfiguredSubfolder,
        protectedOriginalDestination: defaults.protectedOriginalDestination,
        protectedCustomSubfolder: defaults.protectedCustomSubfolder,
        archivePreset: defaults.archivePreset,
        archiveThreads: defaults.archiveThreads,
        archiveThumbnail: defaults.archiveThumbnail
      };
    case 'moved-original-filenames':
      return {
        ...settings,
        originalPrefix: defaults.originalPrefix,
        originalSuffix: defaults.originalSuffix
      };
  }
}
