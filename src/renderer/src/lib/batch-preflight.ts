import type { AppInfo, ConversionResult, EncoderCapabilityInfo, FileDetails, InputFile, Settings } from '../../../shared/types';
import { duplicateOutputs } from './preflight-output';
import { admissionIssue, formatIssue, sourceIssue } from './preflight-formats';

type Issue = { path: string; reason: string; category: 'Needs review' | 'Unsupported'; blocking?: boolean };
export interface BatchPreflight {
  checkingPublication?: boolean;
  ready: number;
  uninspected: number;
  review: number;
  unsupported: number;
  excluded: number;
  issues: Issue[];
  blockers: string[];
  originalAction: Settings['originalAction'];
  originals: string[];
  originalDetails: string[];
  output: string;
  outputOverwrite: boolean;
  encoderWarning?: string;
}

function originalPolicy(s: Settings, candidates: InputFile[]): Pick<BatchPreflight, 'originals' | 'originalDetails'> {
  const archiveProtected = s.protectOriginals && s.protectedOriginalAction === 'archive';
  const moveProtected = s.protectOriginals && s.protectedOriginalAction === 'move' && s.protectedOriginalDestination !== 'input';
  if (s.originalAction === 'keep' && !archiveProtected && !moveProtected)
    return { originals: ['Keep all originals in place.'], originalDetails: [] };

  const folder = s.protectedOriginalDestination === 'custom' ? s.protectedCustomSubfolder : s.originalSubfolder;
  const sharedMove = s.originalAction === 'move' && moveProtected && folder === s.originalSubfolder;
  const originals = [sharedMove ? `Move eligible originals, including protected files, to “${folder}” under each input folder.` : {
    keep: 'Keep verified originals in place.',
    move: `Move eligible originals to “${s.originalSubfolder}” under each input folder.`,
    recycle: 'Send eligible originals to the Recycle Bin. Restore returns them to a separate folder beside the source.',
    delete: 'Permanently delete eligible originals.'
  }[s.originalAction]];
  if (archiveProtected) {
    const destination = s.protectedOriginalDestination === 'input' ? 'each input folder' : `“${folder}” under each input folder`;
    originals.push(`Archive eligible protected files as .7z in ${destination} and retain the originals.`);
  } else if (moveProtected && !sharedMove) {
    originals.push(`Move eligible protected originals to “${folder}” under each input folder.`);
  } else if (s.protectOriginals && !moveProtected) {
    originals.push('Keep protected originals in place for review.');
  }

  if (s.keepOriginalIfNotSmaller) {
    const conditionalAction = (s.originalAction === 'delete' || s.originalAction === 'recycle') ? s.originalAction : undefined;
    const actions = [conditionalAction, archiveProtected ? 'archive' : undefined].filter(Boolean).join(' or ');
    if (actions) originals.push(`Only ${actions} when the output is smaller.`);
  }
  originals.push(s.assumeUntaggedSrgb && s.allowAssumedSrgbOriginalActions
    ? 'Untagged PNG, BMP, GIF, WebP, TGA and TIFF can qualify. Their original color space is assumed to be sRGB.'
    : 'Images that rely on assumed sRGB stay protected.');

  const originalDetails = ['Exactly reconstructable JPEGs and supported static PNGs and TIFFs qualify after verification of image data and metadata.'];
  const usesProtectedPolicy = ['EXR', 'IFF'].filter(format =>
    candidates.some(file => file.extension.toLowerCase() === '.' + format.toLowerCase()));
  if (usesProtectedPolicy.length) originalDetails.push(`${usesProtectedPolicy.join(' and ')} files use the protected-original policy.`);
  return { originals, originalDetails };
}

function output(s: Settings, candidates: InputFile[]): string {
  let folder = s.outputMode === 'original' ? 'Each input folder' : `“${s.subfolder}” under each input folder`;
  if (s.outputMode === 'specific') {
    folder = s.outputDir.trim() ? s.outputDir : 'No folder selected';
    if (s.outputDir.trim() && candidates.some(file => file.relativeDirectory))
      folder += ' (preserves relative folders)';
  }
  const collision = {
    skip: 'Skip when an output exists.', overwrite: 'Overwrite existing outputs.',
    'rename-old': 'Rename the existing output on conflict.', 'rename-new': 'Rename the new output on conflict.'
  }[s.existingAction];
  return `${folder}. ${collision ?? 'Choose how to handle existing outputs.'}`;
}

interface PreflightContext {
  statuses: Record<string, string>;
  results: Record<string, ConversionResult>;
  recovered: ReadonlySet<string>;
  registryState: AppInfo['recoveryRegistryState'];
  inspected: WeakMap<InputFile, FileDetails>;
  encoderExists: boolean;
  capabilities: EncoderCapabilityInfo | null;
}

export function summarizeBatch(candidates: InputFile[], s: Settings, context: PreflightContext): BatchPreflight {
  const { statuses, results, inspected, encoderExists, capabilities } = context;
  const issues: Issue[] = [];
  const conflicts: Issue[] = [];
  const blockers = new Set<string>();
  let uninspected = 0, ready = 0, review = 0, unsupported = 0, excluded = 0;
  if (!encoderExists) blockers.add('Select an available encoder.');
  if (!['skip', 'rename-new', 'overwrite', 'rename-old'].includes(s.existingAction))
    blockers.add('Choose a supported action for existing outputs.');
  if (s.outputMode === 'specific' && !s.outputDir.trim()) blockers.add('Choose an output folder.');
  if (s.noise && (s.mathMode !== 'vardct' || s.distance <= 0 || s.noiseIso <= 0))
    blockers.add('Photon noise needs VarDCT, a distance above 0, and an ISO above 0.');
  if (!s.protectOriginals && s.originalAction !== 'keep')
    blockers.add('Enable original protection or choose Keep originals.');
  const duplicates = duplicateOutputs(candidates, s);
  for (const file of candidates) {
    const result = results[file.id];
    const details = inspected.get(file);
    if (!details) uninspected++;
    const blocked = duplicates.has(file.id)
      ? 'Duplicate planned output. Choose Rename new, change the naming settings or remove conflicting files.'
      : admissionIssue(file, s);
    if (blocked) blockers.add('Resolve the marked batch conflicts below before continuing.');
    const conflict = blocked ?? formatIssue(file, s, details);
    const previous = ['needs-review', 'error'].includes(statuses[file.id])
      ? result?.message || 'Check the previous result before retrying.' : undefined;
    const inspection = details?.metadataError ? 'Could not read file details. ' + details.metadataError : undefined;
    const reason = [inspection, sourceIssue(file, s, details) ?? previous].filter(Boolean).join(' ');
    if (conflict) {
      unsupported++;
      const group = blocked ? conflicts : issues;
      group.push({
        path: file.path,
        category: 'Unsupported',
        ...(blocked ? { blocking: true } : {}),
        reason: conflict + (reason ? ' ' + reason : '')
      });
    } else if (reason) {
      review++;
      issues.push({ path: file.path, category: 'Needs review', reason });
    } else ready++;
  }
  if (excluded === candidates.length) blockers.add('Check these files’ outputs in Recovery before retrying.');
  if (candidates.length - excluded > 10000) blockers.add('Reduce the batch to 10,000 files or fewer.');
  const missing: string[] = [];
  if (capabilities?.encoderPath === s.cjxlPath) {
    const check = (active: boolean, option: string, label: string) => {
      if (active && !capabilities.supportedOptions.includes(option)) missing.push(label);
    };
    check(s.progressive, '--progressive', 'progressive encoding');
    check(s.progressive && s.groupOrder !== 'auto', '--group_order', 'group order');
    check(s.fasterDecoding !== 0, '--faster_decoding', 'faster decoding');
    check(s.alphaDistance !== 0, '--alpha_distance', 'alpha distance');
    check(!s.keepInvisible, '--keep_invisible', 'invisible RGB handling');
    check(s.buffering !== 'auto', '--buffering', 'buffering');
    check(s.noise, '--photon_noise_iso', 'photon noise');
    check(s.outputBitDepth !== 'auto', '--override_bitdepth', 'output bit depth');
  }
  const encoderWarning = missing.length
    ? 'Encoder support is unconfirmed for ' + missing.join(', ') + '. Reset these options in Encoding or select another encoder.'
    : undefined;
  return {
    ready, uninspected, review, unsupported, excluded, issues: conflicts.concat(issues), encoderWarning,
    blockers: [...blockers], originalAction: s.originalAction, ...originalPolicy(s, candidates),
    output: output(s, candidates), outputOverwrite: s.existingAction === 'overwrite'
  };
}
