import { describe, expect, it } from 'vitest';
import { defaultSettings } from '../../src/shared/settings';
import { outputFilenamePreview } from '../../src/renderer/src/lib/output-filename-preview';

describe('output filename preview', () => {
  const file = { id: '1', name: 'wasserfassstelle_original [d0 e7] [sRGB-assumed].jxl', path: 'C:\\images\\wasserfassstelle_original [d0 e7] [sRGB-assumed].jxl', directory: 'C:\\images', extension: '.jxl', size: 1 };
  it('removes old bracketed details by default and previews the chosen settings', () => {
    const settings = defaultSettings();
    expect(outputFilenamePreview(settings, file)).toBe('wasserfassstelle_original [d1 e7 VarDCT].jxl');
    settings.stripFilenameBrackets = false;
    expect(outputFilenamePreview(settings, file)).toContain('[d0 e7] [sRGB-assumed]');
    settings.filenameMode = false;
    expect(outputFilenamePreview(settings, file)).not.toContain('VarDCT');
  });
  it('omits disabled details and labels JPEG transcodes separately', () => {
    const settings = defaultSettings(); settings.noise = true; settings.noiseIso = 400;
    expect(outputFilenamePreview(settings)).toContain('noise400');
    settings.filenameNoise = false;
    expect(outputFilenamePreview(settings)).not.toContain('noise400');
    settings.forceVardct = false;
    expect(outputFilenamePreview(settings, { ...file, name: 'photo.jpg' })).toBe('photo [JPEG transcode e7].jxl');
  });
  it('avoids promising lossless pixels when precision or transparency may change', () => {
    const settings = defaultSettings();
    settings.distance = 0;
    expect(outputFilenamePreview(settings, file)).toContain('pixel lossless');
    settings.outputBitDepth = 10;
    expect(outputFilenamePreview(settings, file)).not.toContain('pixel lossless');
    settings.outputBitDepth = 'auto';
    settings.keepInvisible = false;
    expect(outputFilenamePreview(settings, file)).not.toContain('pixel lossless');
  });
});
