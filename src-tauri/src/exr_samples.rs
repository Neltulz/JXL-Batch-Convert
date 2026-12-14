//! Validation of decoded EXR float samples and PFM intermediates.
//!
//! This module does not decode EXR or JXL, check source identity, select
//! channels, inspect color metadata, or authorize any filesystem action.
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_SAFE_BYTES: u64 = (1u64 << 53) - 1;
const MAX_HEADER_BYTES: usize = 256;
const ALPHA_TOLERANCE: f32 = 0.0001;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "EXR validation cancelled",
        ))
    } else {
        Ok(())
    }
}
fn pixel_count(width: u32, height: u32, channels: u64) -> io::Result<u64> {
    if width == 0 || height == 0 {
        return Err(invalid("Invalid EXR dimensions"));
    }
    u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|n| n.checked_mul(channels))
        .and_then(|n| n.checked_mul(4))
        .filter(|n| *n <= MAX_SAFE_BYTES)
        .ok_or_else(|| invalid("EXR image size exceeds supported bounds"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PfmInfo {
    pub width: u32,
    pub height: u32,
    pub little_endian: bool,
}

/// Reads a color PFM stream without collecting its pixels. The header must fit
/// within 256 bytes and represent exactly the expected dimensions and a unit
/// magnitude scale. Every float must be finite and no trailing bytes may exist.
pub fn validate_pfm(
    mut input: impl Read,
    expected_width: u32,
    expected_height: u32,
    cancel: &AtomicBool,
) -> io::Result<PfmInfo> {
    let size = pixel_count(expected_width, expected_height, 3)?;
    let mut tokens = Vec::with_capacity(4);
    let mut token = Vec::new();
    let mut header_length = 0;
    while tokens.len() < 4 {
        check_cancel(cancel)?;
        let mut byte = [0];
        input
            .read_exact(&mut byte)
            .map_err(|_| invalid("Truncated PFM header"))?;
        header_length += 1;
        if header_length > MAX_HEADER_BYTES {
            return Err(invalid("PFM header too long"));
        }
        if byte[0].is_ascii_whitespace() {
            if !token.is_empty() {
                tokens.push(std::mem::take(&mut token));
            }
        } else if byte[0].is_ascii_graphic() {
            token.push(byte[0]);
        } else {
            return Err(invalid("Invalid PFM header"));
        }
    }
    let text = |index: usize| {
        std::str::from_utf8(tokens[index].as_slice()).map_err(|_| invalid("Invalid PFM header"))
    };
    if text(0)? != "PF" {
        return Err(invalid("PFM must contain RGB floats"));
    }
    let width = text(1)?
        .parse::<u32>()
        .map_err(|_| invalid("Invalid PFM width"))?;
    let height = text(2)?
        .parse::<u32>()
        .map_err(|_| invalid("Invalid PFM height"))?;
    let scale = text(3)?
        .parse::<f32>()
        .map_err(|_| invalid("Invalid PFM scale"))?;
    if width != expected_width
        || height != expected_height
        || !scale.is_finite()
        || scale.abs() != 1.0
    {
        return Err(invalid("PFM geometry or scale mismatch"));
    }
    let little = scale < 0.0;
    let mut remaining = size;
    let mut buffer = [0u8; 64 * 1024];
    while remaining > 0 {
        check_cancel(cancel)?;
        let count = remaining.min(buffer.len() as u64) as usize;
        input
            .read_exact(&mut buffer[..count])
            .map_err(|_| invalid("Truncated PFM samples"))?;
        for bytes in buffer[..count].chunks_exact(4) {
            let data: [u8; 4] = bytes.try_into().unwrap();
            let sample = if little {
                f32::from_le_bytes(data)
            } else {
                f32::from_be_bytes(data)
            };
            if !sample.is_finite() {
                return Err(invalid("EXR contains non-finite RGB samples"));
            }
        }
        remaining -= count as u64;
    }
    let mut trailing = [0];
    if input.read(&mut trailing)? != 0 {
        return Err(invalid("PFM contains trailing data"));
    }
    check_cancel(cancel)?;
    Ok(PfmInfo {
        width,
        height,
        little_endian: little,
    })
}

/// Validates interleaved RGB or associated RGBA source floats. Alpha just
/// outside 0–1 within EXR's tolerance is clamped only after all values pass.
/// Return value indicates whether any alpha value was clamped.
pub fn validate_source_samples(
    samples: &mut [f32],
    width: u32,
    height: u32,
    alpha: bool,
    cancel: &AtomicBool,
) -> io::Result<bool> {
    let channels = if alpha { 4 } else { 3 };
    let bytes = pixel_count(width, height, channels)?;
    if usize::try_from(bytes / 4).ok() != Some(samples.len()) {
        return Err(invalid("EXR sample count mismatch"));
    }
    for (i, value) in samples.iter().enumerate() {
        if i % 16384 == 0 {
            check_cancel(cancel)?;
        }
        if !value.is_finite() {
            return Err(invalid("EXR contains non-finite samples"));
        }
        if alpha && i % 4 == 3 && (*value < -ALPHA_TOLERANCE || *value > 1.0 + ALPHA_TOLERANCE) {
            return Err(invalid("EXR alpha must be between 0 and 1"));
        }
    }
    check_cancel(cancel)?;
    let mut clamped = false;
    if alpha {
        for value in samples.iter_mut().skip(3).step_by(4) {
            if *value < 0.0 || *value > 1.0 {
                *value = value.clamp(0.0, 1.0);
                clamped = true;
            }
        }
    }
    Ok(clamped)
}

/// Compare an independently decoded RGBA JXL buffer to the validated source.
/// Exact modes compare floating-point bits, including signed zero, as the
/// Electron helper does. Lossy modes still require finite values and valid alpha.
pub fn verify_rgba(
    source: &[f32],
    decoded: &[f32],
    width: u32,
    height: u32,
    exact_rgb: bool,
    exact_alpha: bool,
    cancel: &AtomicBool,
) -> io::Result<()> {
    let expected = usize::try_from(pixel_count(width, height, 4)? / 4)
        .map_err(|_| invalid("EXR sample count too large"))?;
    if source.len() != expected || decoded.len() != expected {
        return Err(invalid("RGBA sample count mismatch"));
    }
    for (i, (&original, &output)) in source.iter().zip(decoded).enumerate() {
        if i % 16384 == 0 {
            check_cancel(cancel)?;
        }
        if !original.is_finite() || !output.is_finite() {
            return Err(invalid("EXR contains non-finite samples"));
        }
        let alpha = i % 4 == 3;
        if alpha && (!(0.0..=1.0).contains(&original) || !(0.0..=1.0).contains(&output)) {
            return Err(invalid("EXR alpha is outside 0 to 1"));
        }
        if (if alpha { exact_alpha } else { exact_rgb }) && original.to_bits() != output.to_bits() {
            return Err(invalid("EXR samples changed during exact encoding"));
        }
    }
    check_cancel(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pfm(samples: &[f32], little: bool) -> Vec<u8> {
        let mut data = format!("PF\n1 1\n{}\n", if little { "-1" } else { "1" }).into_bytes();
        for value in samples {
            data.extend_from_slice(&if little {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            });
        }
        data
    }
    #[test]
    fn validates_little_and_big_endian_pfm() {
        for little in [false, true] {
            assert_eq!(
                validate_pfm(
                    &pfm(&[-0.5, 0.0, 2.0], little)[..],
                    1,
                    1,
                    &AtomicBool::new(false)
                )
                .unwrap()
                .little_endian,
                little
            );
        }
    }
    #[test]
    fn rejects_truncated_trailing_nonfinite_and_wrong_geometry() {
        for data in [
            pfm(&[0.0, 1.0], true),
            pfm(&[0.0, f32::NAN, 1.0], true),
            pfm(&[0.0, f32::INFINITY, 1.0], false),
            pfm(&[0.0, 1.0, 2.0, 3.0], true),
        ] {
            assert!(validate_pfm(&data[..], 1, 1, &AtomicBool::new(false)).is_err());
        }
        assert!(validate_pfm(
            &pfm(&[0.0, 1.0, 2.0], true)[..],
            2,
            1,
            &AtomicBool::new(false)
        )
        .is_err());
    }
    #[test]
    fn rejects_invalid_scale_dimensions_and_precancel() {
        assert!(validate_pfm(
            &b"PF\n1 1\n2\n000000000000"[..],
            1,
            1,
            &AtomicBool::new(false)
        )
        .is_err());
        assert!(validate_pfm(&b""[..], 0, 1, &AtomicBool::new(false)).is_err());
        assert_eq!(
            validate_pfm(&b""[..], 1, 1, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert!(pixel_count(u32::MAX, u32::MAX, 4).is_err());
    }
    #[test]
    fn alpha_clamps_only_small_rounding_error() {
        let mut samples = [3.0, -2.0, 0.0, -0.00001, 0.0, 1.0, 2.0, 1.00001];
        assert!(
            validate_source_samples(&mut samples, 2, 1, true, &AtomicBool::new(false)).unwrap()
        );
        assert_eq!(samples[3], 0.0);
        assert_eq!(samples[7], 1.0);
        let mut bad = [1.0, 2.0, 3.0, -0.001];
        let before = bad;
        assert!(validate_source_samples(&mut bad, 1, 1, true, &AtomicBool::new(false)).is_err());
        assert_eq!(bad, before);
    }
    #[test]
    fn rejects_nonfinite_source_without_partial_clamping() {
        let mut samples = [1.0, 2.0, 3.0, -0.00001, 0.0, f32::NAN, 2.0, 1.0];
        assert!(
            validate_source_samples(&mut samples, 2, 1, true, &AtomicBool::new(false)).is_err()
        );
        assert_eq!(samples[3], -0.00001);
    }
    #[test]
    fn exact_verification_checks_bits_and_lossy_still_checks_alpha() {
        let source = [0.0, 0.5, 1.0, 0.75];
        let mut output = source;
        assert!(verify_rgba(&source, &output, 1, 1, true, true, &AtomicBool::new(false)).is_ok());
        output[0] = -0.0;
        assert!(verify_rgba(&source, &output, 1, 1, true, true, &AtomicBool::new(false)).is_err());
        assert!(verify_rgba(&source, &output, 1, 1, false, true, &AtomicBool::new(false)).is_ok());
        output[3] = 1.1;
        assert!(verify_rgba(
            &source,
            &output,
            1,
            1,
            false,
            false,
            &AtomicBool::new(false)
        )
        .is_err());
    }
}
