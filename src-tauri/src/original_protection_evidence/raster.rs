//! A format receipt holds the original commit privately. Only an exact recheck
//! of the published winner, while holding both pins, can grant automatic actions.
use super::{assess_content, AutomaticReceipt, CommitReceipt, VerifiedKind};
use crate::{mixed_batch::MixedReceipt, process_runner, verification};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::AtomicBool,
    time::Duration,
};

#[derive(Debug)]
pub(crate) struct PendingRaster(Box<CommitReceipt>, bool);

impl PendingRaster {
    #[cfg(windows)]
    pub(crate) fn publication_id(&self) -> Option<&str> {
        crate::original_retry_store::id(&self.0).ok()
    }

    pub(crate) fn new(receipt: CommitReceipt, may_verify: bool) -> Self {
        Self(Box::new(receipt), may_verify)
    }

    pub(crate) fn into_commit(self) -> CommitReceipt { *self.0 }
}

impl AutomaticReceipt {
    pub(crate) fn raster(
        mut receipt: MixedReceipt,
        decoder: &Path,
        inspector: &Path,
        allow_assumed: bool,
        cancel: &AtomicBool,
    ) -> Result<Self, MixedReceipt> {
        let slot = match &mut receipt {
            MixedReceipt::Webp(Some(v)) => &mut v.pending,
            MixedReceipt::BmpPixel(Some(v)) => &mut v.pending,
            MixedReceipt::Gif(Some(v)) => &mut v.pending,
            MixedReceipt::Tga(Some(v)) => &mut v.pending,
            MixedReceipt::Tiff(Some(v)) => &mut v.pending,
            _ => return Err(receipt),
        };
        let Some(pending) = slot.as_ref() else {
            return Err(receipt);
        };
        if !pending.1
            || crate::retry::retry_evidence(cancel, || {
                verify(&pending.0, decoder, inspector, allow_assumed, cancel)
            })
            .is_err()
        {
            return Err(receipt);
        }
        Ok(Self {
            commit: *slot.take().unwrap().0,
            kind: VerifiedKind::Raster { allow_assumed },
        })
    }
}

const TIMEOUT: Duration = Duration::from_secs(60);
fn uncertain() -> io::Error {
    io::Error::other("Raster preservation not proven")
}

struct Samples {
    width: u32,
    height: u32,
    alpha: bool,
    pixels: Vec<u8>,
}

fn read_samples(
    path: &Path,
    extension: &str,
    bin: &Path,
    cancel: &AtomicBool,
) -> io::Result<Samples> {
    Ok(match extension {
        "bmp" => {
            // Conversion accepts physical resolution. A plain JXL does not retain it.
            let mut file = File::open(path)?;
            file.seek(SeekFrom::Start(38))?;
            let mut resolution = [0; 8];
            file.read_exact(&mut resolution)?;
            if resolution != [0; 8] {
                return Err(uncertain());
            }
            let v = crate::bmp_verify::read_bmp(path, cancel)?;
            Samples {
                width: v.width,
                height: v.height,
                alpha: false,
                pixels: v.pixels,
            }
        }
        "gif" => {
            let v = crate::gif_reference::read(path, cancel)?;
            Samples {
                width: v.width,
                height: v.height,
                alpha: false,
                pixels: v.pixels,
            }
        }
        "tga" | "icb" | "vda" | "vst" => {
            let v = crate::tga_reference::read(path, cancel)?;
            Samples {
                width: v.width,
                height: v.height,
                alpha: v.alpha,
                pixels: v.pixels,
            }
        }
        "webp" => {
            let v =
                crate::webp_reference::read(path, &bin.join("webp_reference.exe"), true, cancel)?;
            Samples {
                width: v.width,
                height: v.height,
                alpha: v.alpha,
                pixels: v.pixels,
            }
        }
        _ => return Err(uncertain()),
    })
}

fn compare(reference: Samples, decoded: &[u8], cancel: &AtomicBool) -> io::Result<()> {
    let mut reader = png::Decoder::new_with_limits(
        decoded,
        png::Limits {
            bytes: super::MAX_DECODED_BYTES,
        },
    )
    .read_info()
    .map_err(io::Error::other)?;
    let info = reader.info();
    let color = if reference.alpha {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    };
    if info.width != reference.width
        || info.height != reference.height
        || info.color_type != color
        || info.bit_depth != png::BitDepth::Eight
        || info.interlaced
        || info.animation_control.is_some()
        || info.srgb.is_none()
        || info.icc_profile.is_some()
        || reader.output_buffer_size() != reference.pixels.len()
    {
        return Err(uncertain());
    }
    let stride = reader.output_line_size(reference.width);
    for row in reference.pixels.chunks_exact(stride) {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Verification cancelled",
            ));
        }
        if reader
            .next_row()
            .map_err(io::Error::other)?
            .is_none_or(|line| line.data() != row)
        {
            return Err(uncertain());
        }
    }
    if reader.next_row().map_err(io::Error::other)?.is_some() {
        return Err(uncertain());
    }
    Ok(())
}

// The conversion helper validates the complete classic TIFF directory. Only
// structural image tags and an independently matched ICC profile can survive
// this second gate. Resolution, page labels and chromaticity tags need review.
fn check_tiff_tags(path: &Path) -> io::Result<()> {
    let mut file = File::open(path)?;
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    let little = match &header[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Err(uncertain()),
    };
    let u16_at = |b| {
        if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    let u32_at = |b| {
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let start = u32_at(header[4..8].try_into().unwrap());
    file.seek(SeekFrom::Start(start.into()))?;
    let mut count = [0; 2];
    file.read_exact(&mut count)?;
    let count = u16_at(count);
    if !(1..=256).contains(&count) {
        return Err(uncertain());
    }
    let mut unitless = false;
    let mut axes = 0;
    for _ in 0..count {
        let mut entry = [0; 12];
        file.read_exact(&mut entry)?;
        let tag = u16_at([entry[0], entry[1]]);
        let ty = u16_at([entry[2], entry[3]]);
        let n = u32_at(entry[4..8].try_into().unwrap());
        match tag {
            254..=259 | 262 | 266 | 273 | 274 | 277..=279 | 284 | 317 | 338 | 339 | 34675 => (),
            // The TIFF encoder's default 1:1 unitless pixels carry no density.
            296 if ty == 3 && n == 1 && u16_at([entry[8], entry[9]]) == 1 => unitless = true,
            282 | 283 if ty == 5 && n == 1 => {
                let next = file.stream_position()?;
                file.seek(SeekFrom::Start(
                    u32_at(entry[8..].try_into().unwrap()).into(),
                ))?;
                let mut rational = [0; 8];
                file.read_exact(&mut rational)?;
                if u32_at(rational[..4].try_into().unwrap()) != 1
                    || u32_at(rational[4..].try_into().unwrap()) != 1
                {
                    return Err(uncertain());
                }
                file.seek(SeekFrom::Start(next))?;
                axes += 1;
            }
            _ => return Err(uncertain()),
        }
    }
    if axes != 0 && (!unitless || axes != 2) {
        return Err(uncertain());
    }
    Ok(())
}

pub(super) fn verify(
    commit: &CommitReceipt,
    decoder: &Path,
    inspector: &Path,
    allow_assumed: bool,
    cancel: &AtomicBool,
) -> io::Result<()> {
    let path = commit.source_path();
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .ok_or_else(uncertain)?
        .to_ascii_lowercase();
    let tiff = matches!(ext.as_str(), "tif" | "tiff");
    if !allow_assumed && !tiff {
        return Err(uncertain());
    }
    let (evidence, _) = assess_content(commit, false, cancel)?;
    if evidence.source.identity.size > super::MAX_PNG_BYTES {
        return Err(uncertain());
    }
    let bin = decoder.parent().ok_or_else(uncertain)?;
    let output = commit.destination.as_os_str();
    let result =
        process_runner::run_tool(inspector, &["-v".into(), output.into()], cancel, TIMEOUT)
            .map_err(io::Error::other)?;
    let report = format!("{}\n{}", result.stdout, result.stderr);
    if !verification::jxl_can_use_reference_png(&report) {
        return Err(uncertain());
    }
    let decode = |depth: u8| {
        process_runner::run_png_verification_binary(
            decoder,
            &[
                output.into(),
                "-".into(),
                "--output_format=png".into(),
                format!("--bits_per_sample={depth}").into(),
                "--num_threads=1".into(),
            ],
            cancel,
            TIMEOUT,
            super::MAX_DECODED_BYTES,
        )
        .map_err(io::Error::other)
    };
    if tiff {
        check_tiff_tags(path)?;
        let reference = crate::tiff_reference::read(
            path,
            &evidence.source.identity,
            &bin.join("tiff_reference.exe"),
            allow_assumed,
            cancel,
            TIMEOUT,
        )?;
        if reference.ancillary || (reference.icc.is_none() && !allow_assumed) {
            return Err(uncertain());
        }
        // Publication already compared the encoder's original ICC byte for byte.
        // Recheck the actual decoded profile, samples and unassociated alpha.
        crate::tiff_conversion::verify_report(&reference, &report)?;
        if reference.alpha
            && !verification::unique_field(&report, "alpha premultiplied")
                .is_some_and(|s| s.starts_with("0 ("))
        {
            return Err(uncertain());
        }
        reference.verify_png(&decode(reference.depth)?, true, cancel)?;
    } else {
        let source = read_samples(path, &ext, bin, cancel)?;
        let actual = verification::inspect_jxl_source(&report).map_err(io::Error::other)?;
        if actual.width != source.width
            || actual.height != source.height
            || actual.depth != 8
            || actual.has_alpha != source.alpha
            || actual.colorspace != "sRGB"
            || verification::unique_field(&report, "Rendering intent") != Some("Perceptual")
        {
            return Err(uncertain());
        }
        compare(source, &decode(8)?, cancel)?;
    }
    evidence.revalidate(cancel)
}
