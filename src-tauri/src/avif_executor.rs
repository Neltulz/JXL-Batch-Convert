//! Narrow private AVIF conversion: opaque non-ICC SDR, 16-bit intermediate,
//! pixel-lossless JXL. The decoder scratch estimate is not an OS file quota.
use crate::{
    avif_decode, avif_output,
    output_commit::AvifReceipt,
    output_transaction::{StagedOutput, VerifiedStage},
    pixel_conversion::{PngEncoding, Tools},
    resource_estimate::{JobResources, ResourceBudget},
    resource_monitor::{probe_resources, ResourceReserves},
    source_identity::{SourceIdentity, SourceSnapshot},
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
const MIB: u64 = 1024 * 1024;
pub(crate) struct AvifStage {
    stage: StagedOutput,
    verified: VerifiedStage,
    source_path: PathBuf,
    snapshot: SourceSnapshot,

    lossy: bool,
}
impl AvifStage {
    pub(crate) fn into_parts(
        self,
    ) -> ((StagedOutput, VerifiedStage, PathBuf, SourceSnapshot), bool) {
        (
            (self.stage, self.verified, self.source_path, self.snapshot),
            self.lossy,
        )
    }
}
fn resources(reserves: ResourceReserves) -> JobResources {
    JobResources {
        memory_bytes: 768u64.max(reserves.job_memory_mib()) * MIB,
        temporary_bytes: 8 * MIB,
        output_bytes: 16 * MIB,
    }
}
fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "AVIF conversion timed out"))
}
#[derive(Clone, Copy, Debug)]
pub struct AvifEncoding {
    distance: f64,
    effort: u8,
    lossy: bool,
}
impl AvifEncoding {
    pub fn distance(self) -> f64 {
        self.distance
    }
    pub fn effort(self) -> u8 {
        self.effort
    }
    pub fn is_lossy(self) -> bool {
        self.lossy
    }
    pub fn validate(settings: &PngEncoding) -> io::Result<Self> {
        let v = settings.encoder();
        let depth_ok = matches!(
            v.output_bit_depth,
            crate::encoder_arguments::OutputBitDepth::Auto
        );
        let lossless =
            v.distance == 0.0 && v.effort == 4 && !v.force_vardct && v.math_mode == "modular";
        let lossy = (0.1..=5.0).contains(&v.distance)
            && (1..=9).contains(&v.effort)
            && v.force_vardct
            && v.math_mode == "vardct";
        if settings.threads() != 1 || !depth_ok || !(lossless || lossy) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Unsupported AVIF encoding settings",
            ));
        }
        Ok(Self {
            distance: v.distance,
            effort: v.effort,
            lossy,
        })
    }
}
/// All paths and binaries are provided by trusted backend code. No source
/// mutation is permitted; the returned receipt does not authorize one.
pub(crate) async fn convert(
    source: &Path,
    destination: &Path,
    scratch: &Path,
    journal: &Path,
    avifdec: &Path,
    tools: &Tools<'_>,
    expected: &SourceIdentity,
    encoding: AvifEncoding,
    planned_source_depth: Option<u8>,
    budget: &ResourceBudget,
    reserves: ResourceReserves,
    timeout: Duration,
    cancel: &AtomicBool,
    comparison: Option<&mut crate::near_comparison::Comparison<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<AvifReceipt> {
    if ![
        source,
        destination,
        scratch,
        journal,
        avifdec,
        tools.encoder,
        tools.decoder,
        tools.inspector,
    ]
    .iter()
    .all(|p| p.is_absolute())
        || timeout.is_zero()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid AVIF request",
        ));
    }
    let output_dir = destination
        .parent()
        .ok_or_else(|| io::Error::other("Missing output directory"))?;
    let mut estimate = resources(reserves);
    estimate.output_bytes = crate::near_comparison::output_budget(estimate.output_bytes, comparison.is_some());
    let estimate = crate::near_comparison::pair_resources(estimate, comparison.as_deref());
    let _reservation = budget.reserve(estimate, cancel, |job, active| {
        probe_resources(output_dir, journal, job, active, reserves)?;
        probe_resources(scratch, journal, job, active, reserves)
    })?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::other("Invalid deadline"))?;
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    if &snapshot.identity != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Source changed since batch acceptance",
        ));
    }
    let prepared = avif_decode::prepare(
        source,
        scratch,
        avifdec,
        1,
        8 * MIB,
        remaining(deadline)?,
        cancel,
    )?;
    if planned_source_depth.is_some_and(|depth| prepared.info.source_depth != depth) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "AVIF source precision does not match its output plan; original kept.",
        ));
    }
    snapshot.assert_unchanged(cancel)?;
    let encode = |encoding: AvifEncoding| crate::stage_cleanup::prepare(
        || crate::batch_staging::create_jxl(output_dir, journal),
        |stage| {
            crate::stage_process::run_to_stage(
                tools.encoder,
                &[
                    prepared.intermediate.as_os_str().into(),
                    "-".into(),
                    format!("--distance={}", encoding.distance).into(),
                    format!("--modular={}", if encoding.lossy { 0 } else { 1 }).into(),
                    format!("--effort={}", encoding.effort).into(),
                    "--num_threads=1".into(),
                ],
                stage,
                16 * MIB,
                cancel,
                remaining(deadline)?,
            )
            .map_err(io::Error::other)?;
            let verified = stage.capture_after_encoding(cancel)?;
            let verify = if encoding.lossy {
                avif_output::verify_lossy_opaque_srgb
            } else {
                avif_output::verify_lossless_opaque_srgb
            };
            verify(
                &prepared,
                stage.path(),
                tools.decoder,
                tools.inspector,
                cancel,
                remaining(deadline)?.min(Duration::from_secs(120)),
            )?;
            verified.assert_unchanged(cancel)?;
            snapshot.assert_unchanged(cancel)?;
            Ok(verified)
        },
    );
    let mut destination = destination.to_owned();
    let mut lossy = encoding.lossy;
    let (stage, verified) = if let Some(comparison) = comparison {
        match comparison.encode(|| encode(encoding), || encode(AvifEncoding { distance: 0.0, effort: 4, lossy: false }), &destination, cancel)? {
            crate::near_comparison::Winner::Near(stage) => stage,
            crate::near_comparison::Winner::Lossless(stage) => {
                destination = comparison.plan.target.to_owned();
                lossy = false;
                stage
            }
        }
    } else { encode(encoding)? };
    drop(_reservation);
    drop(prepared);
    let (stage, verified, snapshot) =
        crate::publication_phase::Detached::new(stage, verified, snapshot)
            .resume(cancel)
            .await?;
    crate::output_commit::commit_avif(
        AvifStage {
            stage,
            verified,
            source_path: source.to_owned(),
            snapshot,
            lossy,
        },
        source,
        &destination,
        cancel,
        timestamps,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{encoder_arguments::EncoderSettings, process_runner::run_tool, settings::Settings};
    use std::fs;
    fn encoding(distance: f64, effort: u8, force: bool, mode: &str) -> PngEncoding {
        let mut value = serde_json::to_value(Settings::defaults("", 4)).unwrap();
        value["distance"] = serde_json::json!(distance);
        value["effort"] = serde_json::json!(effort);
        value["forceVardct"] = serde_json::json!(force);
        value["mathMode"] = serde_json::json!(mode);
        value["outputBitDepth"] = serde_json::json!("auto");
        PngEncoding::new(serde_json::from_value::<EncoderSettings>(value).unwrap(), 1).unwrap()
    }
    #[test]
    fn reservation_fails_closed_under_resource_pressure() {
        let reserves = ResourceReserves::new(64, 128).unwrap();
        let estimate = resources(reserves);
        assert!(crate::resource_estimate::check_headroom(
            &[0],
            0,
            reserves.disk_mib(),
            reserves.memory_mib(),
            estimate,
            JobResources {
                memory_bytes: 0,
                temporary_bytes: 0,
                output_bytes: 0
            }
        )
        .is_err());
        assert!(estimate.memory_bytes >= 768 * MIB);
        assert_eq!(estimate.temporary_bytes, 8 * MIB);
        assert_eq!(estimate.output_bytes, 16 * MIB);
    }
    #[test]
    fn rejects_unsupported_effort_distance_and_precision() {
        assert!(AvifEncoding::validate(&encoding(0.0, 4, false, "modular")).is_ok());
        assert!(AvifEncoding::validate(&encoding(1.5, 5, true, "vardct")).is_ok());
        assert!(AvifEncoding::validate(&encoding(8.0, 5, true, "vardct")).is_err());
        assert!(AvifEncoding::validate(&encoding(1.5, 10, true, "vardct")).is_err());
        assert!(AvifEncoding::validate(&encoding(0.0, 5, false, "modular")).is_err());
    }
    #[test]
    fn real_lossy_avif_records_loss_and_never_authorizes_source_action() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (magick, avifenc, avifdec, cjxl, djxl, jxlinfo) = (
            bin.join("imagemagick/magick.exe"),
            bin.join("avifenc.exe"),
            bin.join("avifdec.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if [&magick, &avifenc, &avifdec, &cjxl, &djxl, &jxlinfo]
            .iter()
            .any(|p| !p.is_file())
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-avif-lossy-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let png = root.join("in.png");
        let source = root.join("in.avif");
        let output = root.join("out.jxl");
        let cancel = AtomicBool::new(false);
        let timeout = Duration::from_secs(30);
        run_tool(
            &magick,
            &[
                "-size".into(),
                "16x16".into(),
                "gradient:red-blue".into(),
                png.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        run_tool(
            &avifenc,
            &[
                "--depth".into(),
                "10".into(),
                "--cicp".into(),
                "1/13/1".into(),
                png.as_os_str().into(),
                source.as_os_str().into(),
            ],
            &cancel,
            timeout,
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        let tools = Tools {
            encoder: &cjxl,
            decoder: &djxl,
            inspector: &jxlinfo,
        };
        let selected = AvifEncoding::validate(&encoding(1.5, 5, true, "vardct")).unwrap();
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(crate::publication_phase::single(convert(
            &source,
            &output,
            &root,
            &root.join("journal"),
            &avifdec,
            &tools,
            &identity,
            selected,
            None,
            &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(),
            timeout,
            &cancel,
            None,
            None
        ))
        .is_err());
        assert!(!output.exists());
        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        let mut changed = identity.clone();
        changed.sha256 = "0".repeat(64);
        assert!(crate::publication_phase::single(convert(
            &source,
            &output,
            &root,
            &root.join("journal"),
            &avifdec,
            &tools,
            &changed,
            selected,
            None,
            &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(),
            timeout,
            &cancel,
            None,
            None
        ))
        .is_err());
        assert!(!output.exists());
        assert!(crate::publication_phase::single(convert(
            &source,
            &output,
            &root,
            &root.join("journal"),
            &avifdec,
            &tools,
            &identity,
            selected,
            Some(8),
            &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(),
            timeout,
            &cancel,
            None,
            None,
        ))
        .is_err());
        assert!(!output.exists());
        let date_helper = bin.join("remove-original.exe");
        let receipt = crate::publication_phase::single(convert(
            &source,
            &output,
            &root,
            &root.join("journal"),
            &avifdec,
            &tools,
            &identity,
            selected,
            None,
            &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(),
            timeout,
            &cancel,
            None,
            Some(crate::output_times::TimestampPolicy {
                helper: &date_helper,
                creation: true,
                modified: true,
                timeout,
            }),
        ))
        .unwrap();
        assert_eq!(
            fs::metadata(&source).unwrap().modified().unwrap(),
            fs::metadata(&output).unwrap().modified().unwrap()
        );
        let review = crate::output_commit::review_intent(&receipt.intent_path).unwrap();
        assert!(review.completion_marker_present);
        assert_eq!(
            review.intent.encoding_evidence,
            Some(crate::output_commit::EncodingEvidence::LossyPixels)
        );
        assert_eq!(fs::read(&source).unwrap(), original);
        assert!(output.exists());
        let expected = fs::read(&output).unwrap();
        let another = crate::publication_phase::single(convert(
            &source,
            &output,
            &root,
            &root.join("journal"),
            &avifdec,
            &tools,
            &identity,
            selected,
            None,
            &ResourceBudget::default(),
            ResourceReserves::new(64, 128).unwrap(),
            timeout,
            &cancel,
            None,
            None,
        ));
        assert!(another.is_err());
        assert_eq!(fs::read(&output).unwrap(), expected);
        assert_eq!(fs::read(&source).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }
}
