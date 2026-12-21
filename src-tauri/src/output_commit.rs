//! Review-first coordinator for the experimental verified PNG path.
//!
//! A synced intent precedes no-clobber publication. A synced completion marker
//! follows it. Recovery only returns untrusted records for review: it never
//! publishes, removes, moves, or resumes any action. Neither outcome authorizes
//! action on an original. Journal creation holds checked directory
//! handles against rename and syncs each record. Windows does not provide a
//! portable, reliable parent directory fsync here, so metadata durability over
//! power loss still requires further work before production use.

use crate::{
    output_publish::publish_planned,
    pixel_conversion::ConvertedStage,
    source_identity::{same_verified_output, SourceIdentity, SourceSnapshot},
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::fs;
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_RECORD_BYTES: u64 = 64 * 1024;

#[cfg(windows)]
pub(crate) mod journal_io {
    use super::*;
    use std::{
        fs::OpenOptions,
        mem::zeroed,
        os::windows::{
            ffi::OsStringExt,
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        path::{Component, Prefix},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION,
        FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        FILE_SHARE_WRITE,
    };

    fn normal(path: &Path) -> io::Result<String> {
        let value = path
            .to_str()
            .ok_or_else(|| invalid("Journal path is not valid Unicode"))?
            .replace('/', "\\");
        Ok(value
            .strip_prefix(r"\\?\")
            .unwrap_or(&value)
            .to_ascii_lowercase())
    }
    pub(crate) fn actual_path(file: &File) -> io::Result<PathBuf> {
        let mut bytes = vec![0u16; 32768];
        let size = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle() as _,
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                0,
            )
        };
        if size == 0 {
            return Err(io::Error::last_os_error());
        }
        if size as usize >= bytes.len() {
            return Err(invalid("Journal path is too long"));
        }
        bytes.truncate(size as usize);
        Ok(std::ffi::OsString::from_wide(&bytes).into())
    }
    fn local_components(path: &Path) -> io::Result<Vec<PathBuf>> {
        let mut parts = path.components();
        let prefix = match parts.next() {
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
            {
                prefix.as_os_str()
            }
            _ => return Err(invalid("Journal must be on a local absolute path")),
        };
        if !matches!(parts.next(), Some(Component::RootDir)) {
            return Err(invalid("Journal path is not absolute"));
        }
        let mut current = PathBuf::from(prefix);
        current.push(r"\");
        let mut paths = vec![current.clone()];
        for part in parts {
            match part {
                Component::Normal(name) => {
                    current.push(name);
                    paths.push(current.clone());
                }
                _ => return Err(invalid("Journal path traversal is not allowed")),
            }
        }
        Ok(paths)
    }
    fn checked_file(file: &File, expected: &Path) -> io::Result<()> {
        let metadata = file.metadata()?;
        crate::windows_cloud::validate(file, metadata.file_attributes())?;
        if !metadata.is_file() || normal(&actual_path(file)?)? != normal(expected)? {
            return Err(invalid("Journal record path is ambiguous"));
        }
        Ok(())
    }
    /// Handles deny delete sharing, preventing a checked path component from
    /// being renamed or replaced while the journal operation is in flight.
    pub struct LockedDirectory {
        path: PathBuf,
        _ancestors: Vec<File>,
        identity: (String, String),
    }
    impl LockedDirectory {
        pub fn open(path: &Path) -> io::Result<Self> {
            let mut ancestors = Vec::new();
            for component in local_components(path)? {
                let file = OpenOptions::new()
                    .read(true)
                    .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
                    .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(&component)?;
                let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
                if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0
                {
                    return Err(io::Error::last_os_error());
                }
                crate::windows_cloud::validate(&file, info.dwFileAttributes)?;
                if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0
                    || normal(&actual_path(&file)?)? != normal(&component)?
                {
                    return Err(invalid("Directory path is ambiguous"));
                }
                ancestors.push(file);
            }
            let directory = ancestors
                .last()
                .ok_or_else(|| invalid("Journal directory missing"))?;
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
            if unsafe { GetFileInformationByHandle(directory.as_raw_handle() as _, &mut info) } == 0
            {
                return Err(io::Error::last_os_error());
            }
            let inode = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
            if inode == 0 || info.dwVolumeSerialNumber == 0 {
                return Err(invalid("Journal directory identity is unavailable"));
            }
            Ok(Self {
                path: path.to_owned(),
                _ancestors: ancestors,
                identity: (info.dwVolumeSerialNumber.to_string(), inode.to_string()),
            })
        }
        pub fn identity(&self) -> &(String, String) {
            &self.identity
        }
        fn check_child(&self, path: &Path) -> io::Result<()> {
            if path.parent() != Some(self.path.as_path()) || path.file_name().is_none() {
                return Err(invalid("Journal record is outside the locked directory"));
            }
            Ok(())
        }
        pub fn create_new(&self, path: &Path) -> io::Result<File> {
            self.check_child(path)?;
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)?;
            checked_file(&file, path)?;
            Ok(file)
        }
        pub fn read_locked(&self, path: &Path) -> io::Result<File> {
            self.check_child(path)?;
            let file = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)?;
            checked_file(&file, path)?;
            Ok(file)
        }
    }
}

#[cfg(not(windows))]
pub(crate) mod journal_io {
    use super::*;
    pub struct LockedDirectory;
    impl LockedDirectory {
        pub fn open(_: &Path) -> io::Result<Self> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Secure journal access requires Windows",
            ))
        }
        pub fn identity(&self) -> &(String, String) {
            unreachable!("Secure journal access requires Windows")
        }
        pub fn create_new(&self, _: &Path) -> io::Result<File> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Secure journal access requires Windows",
            ))
        }
        pub fn read_locked(&self, _: &Path) -> io::Result<File> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Secure journal access requires Windows",
            ))
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitIntent {
    pub version: u8,
    pub id: String,
    pub source: PathBuf,
    pub stage: PathBuf,
    pub destination: PathBuf,
    /// Review hint only. A crash can leave the previous output at this path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_output_backup: Option<PathBuf>,
    pub source_identity: SourceIdentity,
    pub stage_identity: SourceIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding_evidence: Option<EncodingEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_chain_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_sequence: Option<u32>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EncodingEvidence {
    LossyPixels,
    JpegTranscodeFallback,
    JpegTranscodeComparison,
    IffRgba16StraightSrgb,
    IffRgba16StraightLinearSrgb,
    IffRgba16StraightAcesCg,
    JxrOpaqueSrgb8Lossless,
    JxrOpaqueSrgb8Lossy,
    JxrOpaqueIcc8Lossless,
    JxrOpaqueIcc8Lossy,
    WebpOpaqueSrgb8Lossless,
    WebpSrgb8Lossy,
    GifSrgb8Lossy,
    GifSrgb8Lossless,
    BmpPixelSrgb8Lossy,
    BmpPixelSrgb8Lossless,
    TgaSrgb8Lossy,
    TgaSrgb8Lossless,
    WebpSrgb8Lossless,
    HeicSrgb8Lossless,
    HeicSrgb8Lossy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CompletionMarker {
    version: u8,
    id: String,
    source_identity: SourceIdentity,
    output_identity: SourceIdentity,
}

/// Journal evidence is never authorization to act. Even records with a marker
/// require separate identity and output verification during recovery.
#[derive(Debug)]
pub struct RecoveryReview {
    pub intent: CommitIntent,
    pub completion_marker_present: bool,
    /// A verified collision marker describes a rejected rename, not publication.
    pub collision_marker_present: bool,
}

#[derive(Debug)]
pub struct CommitReceipt {
    #[cfg(windows)]
    pub(crate) mutation_possible: AtomicBool,
    pub intent_path: PathBuf,
    pub completion_path: PathBuf,
    pub destination: PathBuf,
    source_path: PathBuf,
    source_identity: SourceIdentity,
    stage_identity: SourceIdentity,
    output_identity: SourceIdentity,
}
/// Read-only evidence for archiving while retaining the original. Deliberately
/// cannot be converted into the capability accepted by original-file actions.
#[derive(Debug, Clone)]
pub struct ArchiveEvidence {
    intent_path: PathBuf,
    source_path: PathBuf,
    destination: PathBuf,
    source_identity: SourceIdentity,
    output_identity: SourceIdentity,
}
impl ArchiveEvidence {
    fn from_commit(receipt: &CommitReceipt) -> Self {
        Self {
            intent_path: receipt.intent_path.clone(),
            source_path: receipt.source_path.clone(),
            destination: receipt.destination.clone(),
            source_identity: receipt.source_identity.clone(),
            output_identity: receipt.output_identity.clone(),
        }
    }
    pub(crate) fn intent_path(&self) -> &Path {
        &self.intent_path
    }
    pub(crate) fn source_path(&self) -> &Path {
        &self.source_path
    }
    pub(crate) fn destination(&self) -> &Path {
        &self.destination
    }
    pub(crate) fn source_identity(&self) -> &SourceIdentity {
        &self.source_identity
    }
    pub(crate) fn output_identity(&self) -> &SourceIdentity {
        &self.output_identity
    }
}
/// Lossy publication evidence retains its commit receipt for configured protected
/// moves. Destructive original actions still require independent verification.
#[derive(Debug)]
pub struct LossyJfifReceipt {
    commit: CommitReceipt,
    archive_evidence: ArchiveEvidence,
    pub intent_path: PathBuf,
    pub completion_path: PathBuf,
    pub destination: PathBuf,
    source_bytes: u64,
    output_bytes: u64,
    pub(crate) ancillary_metadata: bool,
}
/// WebP publication evidence also supports configured protected moves.
#[derive(Debug)]
pub struct WebpReceipt {
    #[cfg(windows)]
    pub(crate) pending: Option<crate::original_protection_evidence::PendingRaster>,
    pub source_bytes: u64,
    pub output_bytes: u64,
    pub destination: PathBuf,
}
/// TGA publication evidence also supports configured protected moves.
#[derive(Debug)]
pub struct TgaReceipt {
    #[cfg(windows)]
    pub(crate) pending: Option<crate::original_protection_evidence::PendingRaster>,
    pub source_bytes: u64,
    pub output_bytes: u64,
    pub destination: PathBuf,
}
/// BMP publication evidence also supports configured protected moves.
#[derive(Debug)]
pub struct BmpPixelReceipt {
    #[cfg(windows)]
    pub(crate) pending: Option<crate::original_protection_evidence::PendingRaster>,
    pub source_bytes: u64,
    pub output_bytes: u64,
    pub destination: PathBuf,
}
/// GIF publication evidence also supports configured protected moves.
#[derive(Debug)]
pub struct GifReceipt {
    #[cfg(windows)]
    pub(crate) pending: Option<crate::original_protection_evidence::PendingRaster>,
    pub source_bytes: u64,
    pub output_bytes: u64,
    pub destination: PathBuf,
}
/// HEIC publication evidence supports configured protected moves.
#[derive(Debug)]
pub struct HeicReceipt {
    pub(crate) commit: CommitReceipt,
    pub source_bytes: u64,
    pub output_bytes: u64,
    pub destination: PathBuf,
}
/// TIFF publication evidence also supports configured protected moves.
#[derive(Debug)]
pub struct TiffReceipt {
    #[cfg(windows)]
    pub(crate) pending: Option<crate::original_protection_evidence::PendingRaster>,
    pub source_bytes: u64,
    pub output_bytes: u64,
    pub destination: PathBuf,
    pub depth: u8,
}
#[cfg(windows)]
pub(crate) fn commit_tiff(
    converted: crate::tiff_conversion::TiffStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<TiffReceipt> {
    let (parts, depth, lossy) = converted.into_parts();
    let receipt = commit_parts_with_hook(
        prepare_timestamps(parts, timestamps, cancel)?,
        source,
        destination,
        cancel,
        if lossy {
            Some(EncodingEvidence::LossyPixels)
        } else {
            None
        },
        |_| Ok(()),
    )?;
    Ok(TiffReceipt {
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        destination: receipt.destination.clone(),
        pending: Some(crate::original_protection_evidence::PendingRaster::new(receipt, !lossy)),
        depth,
    })
}
#[cfg(windows)]
pub(crate) fn commit_heic(
    converted: crate::pixel_conversion::HeicConverted,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<HeicReceipt> {
    let evidence = if converted.lossy {
        EncodingEvidence::HeicSrgb8Lossy
    } else {
        EncodingEvidence::HeicSrgb8Lossless
    };
    let receipt = commit_converted_with_policy(
        converted.into_converted(),
        source,
        destination,
        cancel,
        None,
        timestamps,
        Some(evidence),
    )?;
    Ok(HeicReceipt {
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        destination: receipt.destination.clone(),
        commit: receipt,
    })
}
#[cfg(windows)]
pub(crate) fn commit_webp(
    converted: crate::pixel_conversion::WebpConverted,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<WebpReceipt> {
    let animated = converted.animated;
    let evidence = if converted.lossy {
        EncodingEvidence::WebpSrgb8Lossy
    } else {
        EncodingEvidence::WebpSrgb8Lossless
    };
    let receipt = commit_converted_with_policy(
        converted.into_converted(),
        source,
        destination,
        cancel,
        None,
        timestamps,
        if animated { None } else { Some(evidence) },
    )?;
    Ok(WebpReceipt {
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        destination: receipt.destination.clone(),
        pending: if animated { None } else { Some(crate::original_protection_evidence::PendingRaster::new(receipt, matches!(evidence, EncodingEvidence::WebpSrgb8Lossless))) },
    })
}
#[cfg(windows)]
pub(crate) fn commit_tga(
    converted: crate::pixel_conversion::TgaConverted,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<TgaReceipt> {
    let evidence = if converted.lossy {
        EncodingEvidence::TgaSrgb8Lossy
    } else {
        EncodingEvidence::TgaSrgb8Lossless
    };
    let receipt = commit_converted_with_policy(
        converted.into_converted(),
        source,
        destination,
        cancel,
        None,
        timestamps,
        Some(evidence),
    )?;
    Ok(TgaReceipt {
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        destination: receipt.destination.clone(),
        pending: Some(crate::original_protection_evidence::PendingRaster::new(receipt, matches!(evidence, EncodingEvidence::TgaSrgb8Lossless))),
    })
}
#[cfg(windows)]
pub(crate) fn commit_bmp_pixel(
    converted: crate::pixel_conversion::BmpPixelConverted,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<BmpPixelReceipt> {
    let evidence = if converted.lossy {
        EncodingEvidence::BmpPixelSrgb8Lossy
    } else {
        EncodingEvidence::BmpPixelSrgb8Lossless
    };
    let receipt = commit_converted_with_policy(
        converted.into_converted(),
        source,
        destination,
        cancel,
        None,
        timestamps,
        Some(evidence),
    )?;
    Ok(BmpPixelReceipt {
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        destination: receipt.destination.clone(),
        pending: Some(crate::original_protection_evidence::PendingRaster::new(receipt, matches!(evidence, EncodingEvidence::BmpPixelSrgb8Lossless))),
    })
}
#[cfg(windows)]
pub(crate) fn commit_gif(
    converted: crate::pixel_conversion::GifConverted,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<GifReceipt> {
    let animated = converted.animated;
    let evidence = if converted.lossy {
        EncodingEvidence::GifSrgb8Lossy
    } else {
        EncodingEvidence::GifSrgb8Lossless
    };
    let receipt = commit_converted_with_policy(
        converted.into_converted(),
        source,
        destination,
        cancel,
        None,
        timestamps,
        if animated { None } else { Some(evidence) },
    )?;
    Ok(GifReceipt {
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        destination: receipt.destination.clone(),
        pending: if animated { None } else { Some(crate::original_protection_evidence::PendingRaster::new(receipt, matches!(evidence, EncodingEvidence::GifSrgb8Lossless))) },
    })
}
/// AVIF publication evidence supports configured protected moves.
#[derive(Debug)]
pub struct AvifReceipt {
    commit: CommitReceipt,
    archive_evidence: ArchiveEvidence,
    pub destination: PathBuf,
    pub intent_path: PathBuf,
    pub completion_path: PathBuf,
    source_bytes: u64,
    output_bytes: u64,
}
impl AvifReceipt {
    pub(crate) fn into_commit(self) -> CommitReceipt { self.commit }
    pub(crate) fn archive_evidence(&self) -> &ArchiveEvidence {
        &self.archive_evidence
    }
    pub fn source_bytes(&self) -> u64 {
        self.source_bytes
    }
    pub fn output_bytes(&self) -> u64 {
        self.output_bytes
    }
}
#[cfg(windows)]
pub(crate) fn commit_avif(
    converted: crate::avif_executor::AvifStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<AvifReceipt> {
    let (parts, lossy) = converted.into_parts();
    let receipt = commit_parts_with_hook(
        prepare_timestamps(parts, timestamps, cancel)?,
        source,
        destination,
        cancel,
        if lossy {
            Some(EncodingEvidence::LossyPixels)
        } else {
            None
        },
        |_| Ok(()),
    )?;
    Ok(AvifReceipt {
        archive_evidence: ArchiveEvidence::from_commit(&receipt),
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        destination: receipt.destination.clone(),
        intent_path: receipt.intent_path.clone(),
        completion_path: receipt.completion_path.clone(),
        commit: receipt,
    })
}
impl LossyJfifReceipt {
    pub(crate) fn into_commit(self) -> CommitReceipt { self.commit }
    pub(crate) fn archive_evidence(&self) -> &ArchiveEvidence {
        &self.archive_evidence
    }
    pub fn source_bytes(&self) -> u64 {
        self.source_bytes
    }
    pub fn output_bytes(&self) -> u64 {
        self.output_bytes
    }
}
/// IFF RGBA16 publication evidence supports configured protected moves.
#[derive(Debug)]
pub struct IffRgba16Receipt {
    commit: CommitReceipt,
    archive_evidence: ArchiveEvidence,
    pub intent_path: PathBuf,
    pub completion_path: PathBuf,
    pub destination: PathBuf,
    pub color: crate::iff_inspection::IffColor,
    pub source_bytes: u64,
    pub output_bytes: u64,
}
impl IffRgba16Receipt {
    pub(crate) fn into_commit(self) -> CommitReceipt { self.commit }
    pub(crate) fn archive_evidence(&self) -> &ArchiveEvidence {
        &self.archive_evidence
    }
}
/// JXR publication evidence supports configured protected moves.
#[derive(Debug)]
pub struct JxrSdrReceipt {
    commit: CommitReceipt,
    archive_evidence: ArchiveEvidence,
    pub intent_path: PathBuf,
    pub completion_path: PathBuf,
    pub destination: PathBuf,
    pub source_bytes: u64,
    pub output_bytes: u64,
}
impl JxrSdrReceipt {
    pub(crate) fn into_commit(self) -> CommitReceipt { self.commit }
    pub(crate) fn archive_evidence(&self) -> &ArchiveEvidence {
        &self.archive_evidence
    }
}
impl CommitReceipt {
    /// Only authenticated failure evidence may bind a publication back to a retry.
    #[cfg(windows)]
    pub(crate) fn for_retry(proof: &crate::original_retry_store::Authenticated, journal: &Path) -> io::Result<Self> {
        let intent_path = record_path(journal, proof.id(), "intent");
        let review = review_intent(&intent_path)?;
        let intent = review.intent;
        let completion_path = record_path(journal, &intent.id, "committed");
        let marker: CompletionMarker = read_record(&journal_io::LockedDirectory::open(journal)?, &completion_path)?;
        if !review.completion_marker_present || review.collision_marker_present
            || marker.id != intent.id || marker.version != 1 || marker.source_identity != intent.source_identity
            || !same_verified_output(&marker.output_identity, &intent.stage_identity)
            || !proof.matches(&intent, &marker.output_identity) {
            return Err(invalid("Published conversion evidence changed"));
        }
        Ok(Self { intent_path, completion_path, destination: intent.destination, source_path: intent.source,
            source_identity: intent.source_identity, stage_identity: intent.stage_identity,
            output_identity: marker.output_identity, mutation_possible: AtomicBool::new(false) })
    }

    pub(crate) fn archive_evidence(&self) -> ArchiveEvidence {
        ArchiveEvidence::from_commit(self)
    }
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }
    pub fn source_identity(&self) -> &SourceIdentity {
        &self.source_identity
    }
    pub fn stage_identity(&self) -> &SourceIdentity {
        &self.stage_identity
    }
    pub fn output_identity(&self) -> &SourceIdentity {
        &self.output_identity
    }
}

#[derive(Clone, Copy)]
enum CommitPoint {
    IntentSynced,
    Published,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn record_path(directory: &Path, id: &str, suffix: &str) -> PathBuf {
    directory.join(format!("{id}.{suffix}.json"))
}
fn write_new<T: Serialize>(
    directory: &journal_io::LockedDirectory,
    path: &Path,
    value: &T,
) -> io::Result<File> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(invalid("Commit journal record is too large"));
    }
    let mut file = directory.create_new(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(file)
}
fn valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|value| value.to_string() == id)
}
fn valid_intent(record: &CommitIntent) -> bool {
    record.version == 1
        && valid_id(&record.id)
        && record.source.is_absolute()
        && record.stage.is_absolute()
        && record.destination.is_absolute()
        && record.stage != record.destination
        && record.previous_output_backup.as_ref().is_none_or(|backup| {
            record.attempt_chain_id.is_none()
                && backup != &record.destination
                && backup.parent() == record.destination.parent()
                && backup.extension().is_some_and(|ext| ext == "jxl")
        })
        && crate::output_transaction::valid_stage_location(
            &record.source,
            &record.stage,
            &record.destination,
        )
        && valid_identity(&record.source_identity)
        && valid_identity(&record.stage_identity)
        && match (&record.attempt_chain_id, record.attempt_sequence) {
            (None, None) => true,
            (Some(id), Some(sequence)) => valid_id(id) && sequence <= 10_000,
            _ => false,
        }
}
fn valid_identity(identity: &SourceIdentity) -> bool {
    !identity.device.is_empty()
        && identity.device != "0"
        && !identity.inode.is_empty()
        && identity.inode != "0"
        && identity.sha256.len() == 64
        && identity.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Runs synchronously on a backend worker. On any error, originals and the
/// staged or published output are retained for review.
pub fn commit_png(
    converted: ConvertedStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> io::Result<CommitReceipt> {
    commit_with_hook(converted, source, destination, cancel, |_| Ok(()))
}

fn commit_with_hook<F: FnMut(CommitPoint) -> io::Result<()>>(
    converted: ConvertedStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    hook: F,
) -> io::Result<CommitReceipt> {
    commit_parts_with_hook(
        converted.into_parts(),
        source,
        destination,
        cancel,
        None,
        hook,
    )
}

#[cfg(windows)]
pub(crate) fn commit_exr_rgb(
    converted: crate::exr_rgb_executor::RgbConvertedStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<CommitReceipt> {
    let parts = converted.into_parts();
    commit_parts_with_hook(
        prepare_timestamps(parts, timestamps, cancel)?,
        source,
        destination,
        cancel,
        None,
        |_| Ok(()),
    )
}

#[derive(Debug)]
pub struct LossyExrReceipt {
    commit: CommitReceipt,
    archive_evidence: ArchiveEvidence,
    pub destination: PathBuf,
    pub intent_path: PathBuf,
    pub completion_path: PathBuf,
    source_bytes: u64,
    output_bytes: u64,
}
impl LossyExrReceipt {
    pub(crate) fn into_commit(self) -> CommitReceipt { self.commit }
    pub(crate) fn archive_evidence(&self) -> &ArchiveEvidence {
        &self.archive_evidence
    }
    pub fn source_bytes(&self) -> u64 {
        self.source_bytes
    }
    pub fn output_bytes(&self) -> u64 {
        self.output_bytes
    }
}
#[cfg(windows)]
pub(crate) fn commit_lossy_exr(
    converted: crate::exr_rgb_executor::RgbConvertedStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<LossyExrReceipt> {
    let parts = converted.into_parts();
    let receipt = commit_parts_with_hook(
        prepare_timestamps(parts, timestamps, cancel)?,
        source,
        destination,
        cancel,
        Some(EncodingEvidence::LossyPixels),
        |_| Ok(()),
    )?;
    Ok(LossyExrReceipt {
        archive_evidence: ArchiveEvidence::from_commit(&receipt),
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        destination: receipt.destination.clone(),
        intent_path: receipt.intent_path.clone(),
        completion_path: receipt.completion_path.clone(),
        commit: receipt,
    })
}
#[cfg(windows)]
pub(crate) fn commit_iff_rgb(
    converted: crate::iff_rgb_executor::IffConvertedStage,
    source: &Path,
    destination: &Path,
    lossy: bool,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<CommitReceipt> {
    commit_parts_with_hook(
        prepare_timestamps(converted.into_parts(), timestamps, cancel)?,
        source,
        destination,
        cancel,
        lossy.then_some(EncodingEvidence::LossyPixels),
        |_| Ok(()),
    )
}

#[cfg(windows)]
pub(crate) fn commit_lossy_jfif(
    converted: crate::jfif_lossy::LossyJfifStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> io::Result<LossyJfifReceipt> {
    commit_lossy_jfif_with_policy(converted, source, destination, cancel, None, None)
}
#[cfg(windows)]
pub(crate) fn commit_lossy_jfif_with_policy(
    converted: crate::jfif_lossy::LossyJfifStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    retry: Option<RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<LossyJfifReceipt> {
    let evidence = (!converted.pixel_lossless()).then_some(EncodingEvidence::LossyPixels);
    let ancillary_metadata = converted.has_ancillary_metadata();
    let (parts, _source_pin) = converted.into_commit_parts();
    let receipt = commit_parts_with_retry(
        prepare_timestamps(parts, timestamps, cancel)?,
        source,
        destination,
        cancel,
        evidence,
        retry,
        |_| Ok(()),
    )?;
    Ok(LossyJfifReceipt {
        archive_evidence: ArchiveEvidence::from_commit(&receipt),
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        ancillary_metadata,
        intent_path: receipt.intent_path.clone(),
        completion_path: receipt.completion_path.clone(),
        destination: receipt.destination.clone(),
        commit: receipt,
    })
}

#[cfg(windows)]
pub(crate) fn commit_iff_rgba16(
    converted: crate::iff_rgba16_conversion::VerifiedRgba16,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> io::Result<IffRgba16Receipt> {
    commit_iff_rgba16_with_times(converted, source, destination, cancel, None)
}
#[cfg(windows)]
pub(crate) fn commit_iff_rgba16_with_times(
    converted: crate::iff_rgba16_conversion::VerifiedRgba16,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<IffRgba16Receipt> {
    let (parts, _source_pin, color) = converted.into_commit_parts();
    let evidence = match color {
        crate::iff_inspection::IffColor::Srgb => EncodingEvidence::IffRgba16StraightSrgb,
        crate::iff_inspection::IffColor::LinearSrgb => {
            EncodingEvidence::IffRgba16StraightLinearSrgb
        }
        crate::iff_inspection::IffColor::AcesCg => EncodingEvidence::IffRgba16StraightAcesCg,
    };
    let receipt = commit_parts_with_hook(
        prepare_timestamps(parts, timestamps, cancel)?,
        source,
        destination,
        cancel,
        Some(evidence),
        |_| Ok(()),
    )?;
    Ok(IffRgba16Receipt {
        archive_evidence: ArchiveEvidence::from_commit(&receipt),
        intent_path: receipt.intent_path.clone(),
        completion_path: receipt.completion_path.clone(),
        destination: receipt.destination.clone(),
        color,
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        commit: receipt,
    })
}

#[cfg(windows)]
pub(crate) fn commit_jxr_sdr(
    converted: crate::jxr_sdr_conversion::VerifiedJxr,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> io::Result<JxrSdrReceipt> {
    commit_jxr_sdr_with_times(converted, source, destination, cancel, None)
}
#[cfg(windows)]
pub(crate) fn commit_jxr_sdr_with_times(
    converted: crate::jxr_sdr_conversion::VerifiedJxr,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<JxrSdrReceipt> {
    let (parts, _source_pin, encoding, embedded_icc) = converted.into_commit_parts();
    let receipt = commit_parts_with_hook(
        prepare_timestamps(parts, timestamps, cancel)?,
        source,
        destination,
        cancel,
        Some(if embedded_icc && encoding.lossless() {
            EncodingEvidence::JxrOpaqueIcc8Lossless
        } else if embedded_icc {
            EncodingEvidence::JxrOpaqueIcc8Lossy
        } else if encoding.lossless() {
            EncodingEvidence::JxrOpaqueSrgb8Lossless
        } else {
            EncodingEvidence::JxrOpaqueSrgb8Lossy
        }),
        |_| Ok(()),
    )?;
    Ok(JxrSdrReceipt {
        archive_evidence: ArchiveEvidence::from_commit(&receipt),
        intent_path: receipt.intent_path.clone(),
        completion_path: receipt.completion_path.clone(),
        destination: receipt.destination.clone(),
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        commit: receipt,
    })
}

fn commit_parts_with_hook<F: FnMut(CommitPoint) -> io::Result<()>>(
    parts: (
        crate::output_transaction::StagedOutput,
        crate::output_transaction::VerifiedStage,
        PathBuf,
        SourceSnapshot,
    ),
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    encoding_evidence: Option<EncodingEvidence>,
    hook: F,
) -> io::Result<CommitReceipt> {
    commit_parts_with_retry(
        parts,
        source,
        destination,
        cancel,
        encoding_evidence,
        None,
        hook,
    )
}

pub(crate) struct RenameRetry<'a> {
    pub base: &'a Path,
    pub checkpoint_update: &'a mut (dyn FnMut(&Path, &Path) -> io::Result<()> + Send),
}
#[cfg(windows)]
pub(crate) fn commit_png_retry(
    converted: ConvertedStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    retry: RenameRetry<'_>,
) -> io::Result<CommitReceipt> {
    commit_parts_with_retry(
        converted.into_parts(),
        source,
        destination,
        cancel,
        None,
        Some(retry),
        |_| Ok(()),
    )
}
pub(crate) fn commit_png_with_policy(
    converted: ConvertedStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    retry: Option<RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<CommitReceipt> {
    commit_converted_with_policy(
        converted,
        source,
        destination,
        cancel,
        retry,
        timestamps,
        None,
    )
}
#[derive(Debug)]
pub struct FallbackJpegReceipt {
    pub(crate) commit: Option<CommitReceipt>,
    pub retained_stage: Option<PathBuf>,
    pub destination: PathBuf,
    pub intent_path: PathBuf,
    pub completion_path: PathBuf,
    pub source_bytes: u64,
    pub output_bytes: u64,
}
#[cfg(windows)]
pub(crate) fn commit_jpeg_fallback(
    converted: ConvertedStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    retry: Option<RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
) -> io::Result<FallbackJpegReceipt> {
    commit_verified_jpeg(converted, source, destination, cancel, retry, timestamps, EncodingEvidence::JpegTranscodeFallback)
}

#[cfg(windows)]
pub(crate) fn commit_verified_jpeg(
    converted: ConvertedStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    retry: Option<RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    evidence: EncodingEvidence,
) -> io::Result<FallbackJpegReceipt> {
    let receipt = commit_converted_with_policy(
        converted,
        source,
        destination,
        cancel,
        retry,
        timestamps,
        Some(evidence),
    )?;
    Ok(FallbackJpegReceipt {
        retained_stage: None,
        source_bytes: receipt.source_identity.size,
        output_bytes: receipt.output_identity.size,
        destination: receipt.destination.clone(),
        intent_path: receipt.intent_path.clone(),
        completion_path: receipt.completion_path.clone(),
        commit: Some(receipt),
    })
}
fn commit_converted_with_policy(
    converted: ConvertedStage,
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    retry: Option<RenameRetry<'_>>,
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    evidence: Option<EncodingEvidence>,
) -> io::Result<CommitReceipt> {
    #[cfg(not(windows))]
    if retry.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Output retry requires Windows",
        ));
    }
    let parts = prepare_timestamps(converted.into_parts(), timestamps, cancel)?;
    commit_parts_with_retry(parts, source, destination, cancel, evidence, retry, |_| {
        Ok(())
    })
}

fn prepare_timestamps(
    parts: (
        crate::output_transaction::StagedOutput,
        crate::output_transaction::VerifiedStage,
        PathBuf,
        SourceSnapshot,
    ),
    timestamps: Option<crate::output_times::TimestampPolicy<'_>>,
    cancel: &AtomicBool,
) -> io::Result<(
    crate::output_transaction::StagedOutput,
    crate::output_transaction::VerifiedStage,
    PathBuf,
    SourceSnapshot,
)> {
    let (stage, verified, source_path, snapshot) = parts;
    let verified = if let Some(policy) = timestamps {
        verified.assert_unchanged(cancel)?;
        let before = verified.identity().clone();
        drop(verified);
        let after = crate::output_times::copy_times(
            &snapshot,
            stage.path(),
            &before,
            policy.helper,
            policy.creation,
            policy.modified,
            cancel,
            policy.timeout,
        )?;
        let recaptured = stage.capture_after_encoding(cancel)?;
        if !same_verified_output(recaptured.identity(), &after) {
            return Err(invalid("Output changed during timestamp preparation"));
        }
        recaptured
    } else {
        verified
    };
    Ok((stage, verified, source_path, snapshot))
}

#[derive(Debug)]
struct PublicationUncertain {
    destination: PathBuf,
    intent: PathBuf,
    detail: String,
}
impl std::fmt::Display for PublicationUncertain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Output publication requires review ({}): {}",
            self.intent.display(),
            self.detail
        )
    }
}
impl std::error::Error for PublicationUncertain {}
fn publication_uncertain(destination: &Path, intent: &Path, error: io::Error) -> io::Error {
    io::Error::other(PublicationUncertain {
        destination: destination.to_owned(),
        intent: intent.to_owned(),
        detail: error.to_string(),
    })
}
pub(crate) fn is_publication_uncertain(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.downcast_ref::<PublicationUncertain>().is_some())
}
pub(crate) fn uncertain_outcome<R>(
    name: &str,
    error: io::Error,
) -> crate::checkpointed_batch::Outcome<R, io::Error> {
    let uncertain = error
        .get_ref()
        .and_then(|e| e.downcast_ref::<PublicationUncertain>());
    let destination = uncertain.map(|e| e.destination.clone());
    let message = match uncertain {
        Some(detail) => {
            // Keep the actual failure and the journal location in the review
            // record. The batch event deliberately bounds the message to 512
            // characters, so bound both parts before constructing it.
            let shorten = |text: &str| {
                let mut chars = text.chars();
                let mut value: String = chars.by_ref().take(179)
                    .map(|ch| if ch.is_control() { ' ' } else { ch }).collect();
                if chars.next().is_some() { value.push('…'); }
                value
            };
            let reason = shorten(&detail.detail);
            let journal = shorten(&detail.intent.to_string_lossy());
            format!("Output may have been published; original kept. Reason: {reason}. Journal: {journal}. Inspect both before retrying.")
        }
        None => "Output publication needs review; original kept.".to_owned(),
    };
    crate::checkpointed_batch::Outcome::Failure {
        error,
        record: serde_json::json!({"name":name,"status":"needs-review","reviewIssue":"output-uncertain","outputPath":destination,"message":message}),
    }
}

fn commit_parts_with_retry<F: FnMut(CommitPoint) -> io::Result<()>>(
    parts: (
        crate::output_transaction::StagedOutput,
        crate::output_transaction::VerifiedStage,
        PathBuf,
        SourceSnapshot,
    ),
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
    encoding_evidence: Option<EncodingEvidence>,
    mut retry: Option<RenameRetry<'_>>,
    mut hook: F,
) -> io::Result<CommitReceipt> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Commit cancelled",
        ));
    }
    let (stage, verified, source_path, source_snapshot) = parts;
    if source_path != source {
        return Err(invalid(
            "Commit source does not match the verified conversion",
        ));
    }
    source_snapshot.assert_unchanged(cancel)?;
    verified.assert_unchanged(cancel)?;
    let identity = verified.identity().clone();
    let directory = stage
        .journal_path()
        .parent()
        .ok_or_else(|| invalid("Missing journal directory"))?;
    let journal = journal_io::LockedDirectory::open(directory)?;
    if journal.identity() != stage.journal_directory_identity() {
        return Err(invalid("Journal directory was replaced after staging"));
    }
    // Keep the creation record locked through publication. It is evidence of
    // app ownership only, never permission to act on the source original.
    let mut ownership_file = journal.read_locked(stage.journal_path())?;
    if crate::source_identity::fingerprint(&ownership_file, cancel)?
        != *stage.journal_record_identity()
    {
        return Err(invalid(
            "Stage ownership record was replaced or changed after staging",
        ));
    }
    ownership_file.rewind()?;
    let ownership: serde_json::Value = read_from_file(&mut ownership_file)?;
    let record_id = ownership
        .get("id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| invalid("Stage ownership record lacks an ID"))?;
    let expected_name = format!("{record_id}.json");
    if !valid_id(record_id)
        || stage.journal_path().file_name().and_then(|v| v.to_str()) != Some(expected_name.as_str())
        || ownership.get("version").and_then(serde_json::Value::as_u64) != Some(1)
        || ownership
            .get("path")
            .and_then(serde_json::Value::as_str)
            .map(Path::new)
            != Some(stage.path())
        || ownership.get("device").and_then(serde_json::Value::as_str)
            != Some(identity.device.as_str())
        || ownership.get("inode").and_then(serde_json::Value::as_str)
            != Some(identity.inode.as_str())
    {
        return Err(invalid(
            "Stage ownership record does not match the verified output",
        ));
    }
    // Once durable publication records can exist, only recovery may resolve
    // this candidate. Failed conversion, cancellation and timestamp preparation
    // before this boundary still allow the drained batch to clean it up.
    #[cfg(windows)]
    stage.hand_off_to_recovery();
    #[cfg(windows)]
    let mut attempt = if retry.is_some() {
        let item = crate::output_attempt_chain::Attempt {
            version: 1,
            chain_id: uuid::Uuid::new_v4().to_string(),
            sequence: 0,
            source: source.to_owned(),
            stage: stage.path().to_owned(),
            destination: destination.to_owned(),
            source_identity: source_snapshot.identity.clone(),
            stage_identity: identity.clone(),
        };
        crate::output_attempt_chain::begin(directory, &item)?;
        Some(item)
    } else {
        None
    };
    let mut destination = destination.to_owned();
    // The stage is reopened and fingerprinted by publication on every attempt.
    drop(verified);
    let (intent, intent_path, completion_path) = loop {
        let intent = CommitIntent {
            version: 1,
            id: uuid::Uuid::new_v4().to_string(),
            source: source.to_owned(),
            stage: stage.path().to_owned(),
            destination: destination.clone(),
            previous_output_backup: crate::output_collision::current()
                .and_then(|job| job.get(&destination).map(|plan| plan.backup.clone())),
            source_identity: source_snapshot.identity.clone(),
            stage_identity: identity.clone(),
            encoding_evidence,
            #[cfg(windows)]
            attempt_chain_id: attempt.as_ref().map(|a| a.chain_id.clone()),
            #[cfg(not(windows))]
            attempt_chain_id: None,
            #[cfg(windows)]
            attempt_sequence: attempt.as_ref().map(|a| a.sequence),
            #[cfg(not(windows))]
            attempt_sequence: None,
        };
        if !valid_intent(&intent) {
            return Err(invalid("Invalid commit request"));
        }
        let intent_path = record_path(directory, &intent.id, "intent");
        let completion_path = record_path(directory, &intent.id, "committed");
        let _intent_guard = write_new(&journal, &intent_path, &intent).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("Could not sync commit intent; stage retained: {e}"),
            )
        })?;
        hook(CommitPoint::IntentSynced).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "Commit interrupted before publication; review {}: {e}",
                    intent_path.display()
                ),
            )
        })?;
        source_snapshot.assert_unchanged(cancel).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("Source changed before publication; stage retained for review: {e}"),
            )
        })?;
        #[cfg(windows)]
        if let Some(config) = retry.as_mut() {
            match crate::output_publish::publish_for_retry(
                &stage,
                &intent.stage_identity,
                &destination,
                cancel,
            ) {
                Ok(()) => break (intent, intent_path, completion_path),
                Err(crate::output_publish::PublishFailure::Other(e)) => {
                    return Err(publication_uncertain(&destination, &intent_path, e))
                }
                Err(crate::output_publish::PublishFailure::Collision) => {
                    let current = attempt
                        .as_ref()
                        .ok_or_else(|| invalid("Missing retry attempt"))?;
                    crate::output_attempt_chain::mark_collision(directory, current)?;
                    let next = crate::mixed_output_plan::next_available(config.base, &destination)?;
                    (config.checkpoint_update)(&destination, &next)?;
                    let mut following = current.clone();
                    following.sequence += 1;
                    following.destination = next.clone();
                    crate::output_attempt_chain::append(directory, current, &following)?;
                    attempt = Some(following);
                    destination = next;
                    continue;
                }
            }
        }
        publish_planned(&stage, &intent.stage_identity, &destination, cancel)
            .map_err(|e| publication_uncertain(&destination, &intent_path, e))?;
        break (intent, intent_path, completion_path);
    };
    let completion = (|| -> io::Result<CommitReceipt> {
        source_snapshot.assert_unchanged(cancel).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "Output published but source changed; retain originals and review {}: {error}",
                    intent_path.display()
                ),
            )
        })?;
        hook(CommitPoint::Published).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "Output published but completion was not recorded; review {}: {e}",
                    intent_path.display()
                ),
            )
        })?;
        let published = SourceSnapshot::capture_output(&destination, cancel).map_err(|error| io::Error::new(error.kind(), format!("Output published but its identity could not be captured; retain originals and review {}: {error}", intent_path.display())))?;
        if !same_verified_output(&intent.stage_identity, &published.identity) {
            return Err(invalid(
                "Published output differs from verified stage; retain originals for review",
            ));
        }
        source_snapshot.assert_unchanged(cancel)?;
        published.assert_output_unchanged(cancel)?;
        let marker = CompletionMarker {
            version: 1,
            id: intent.id.clone(),
            source_identity: intent.source_identity.clone(),
            output_identity: published.identity.clone(),
        };
        let _completion_guard = write_new(&journal, &completion_path, &marker).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "Output published but completion was not synced; review {}: {e}",
                    intent_path.display()
                ),
            )
        })?;
        Ok(CommitReceipt {
            #[cfg(windows)]
            mutation_possible: AtomicBool::new(false),
            intent_path: intent_path.clone(),
            completion_path,
            destination: destination.clone(),
            source_path: source.to_owned(),
            source_identity: intent.source_identity,
            stage_identity: intent.stage_identity,
            output_identity: published.identity.clone(),
        })
    })();
    completion.map_err(|error| publication_uncertain(&destination, &intent_path, error))
}

fn read_from_file<T: for<'de> Deserialize<'de>>(file: &mut File) -> io::Result<T> {
    let mut bytes = Vec::new();
    file.take(MAX_RECORD_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(invalid("Journal record is too large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid("Invalid journal record"))
}
fn read_record<T: for<'de> Deserialize<'de>>(
    directory: &journal_io::LockedDirectory,
    path: &Path,
) -> io::Result<T> {
    let mut file = directory.read_locked(path)?;
    read_from_file(&mut file)
}

/// Reads one journal intent for review only. An absent, corrupt, mismatched or
/// incomplete marker is reported as missing; no filesystem action is resumed.
pub fn review_intent(path: &Path) -> io::Result<RecoveryReview> {
    let directory = path
        .parent()
        .ok_or_else(|| invalid("Missing journal directory"))?;
    let journal = journal_io::LockedDirectory::open(directory)?;
    let intent: CommitIntent = read_record(&journal, path)?;
    if !valid_intent(&intent)
        || path.file_name().and_then(|n| n.to_str())
            != Some(format!("{}.intent.json", intent.id).as_str())
    {
        return Err(invalid("Invalid commit intent"));
    }
    let marker_path = record_path(
        path.parent()
            .ok_or_else(|| invalid("Missing journal directory"))?,
        &intent.id,
        "committed",
    );
    let marker: Option<CompletionMarker> = read_record(&journal, &marker_path).ok();
    #[cfg(windows)]
    let collision_marker_present = match (&intent.attempt_chain_id, intent.attempt_sequence) {
        (Some(chain_id), Some(sequence)) => {
            let attempt = crate::output_attempt_chain::Attempt {
                version: 1,
                chain_id: chain_id.clone(),
                sequence,
                source: intent.source.clone(),
                stage: intent.stage.clone(),
                destination: intent.destination.clone(),
                source_identity: intent.source_identity.clone(),
                stage_identity: intent.stage_identity.clone(),
            };
            matches!(
                crate::output_attempt_chain::inspect(directory, &attempt),
                Ok(crate::output_attempt_chain::Outcome::Collision)
            )
        }
        _ => false,
    };
    #[cfg(not(windows))]
    let collision_marker_present = false;
    Ok(RecoveryReview {
        collision_marker_present,
        completion_marker_present: marker.is_some_and(|m| {
            m.version == 1
                && m.id == intent.id
                && m.source_identity == intent.source_identity
                && valid_identity(&m.output_identity)
                && same_verified_output(&m.output_identity, &intent.stage_identity)
        }),
        intent,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::output_transaction::StagedOutput;
    fn fixture() -> PathBuf {
        let root = std::env::temp_dir().join(format!("jxl-commit-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        root
    }
    fn converted(root: &Path) -> ConvertedStage {
        let stage = StagedOutput::create(root, &root.join("journal")).unwrap();
        fs::write(stage.path(), b"verified image fixture").unwrap();
        let verified = stage
            .capture_after_encoding(&AtomicBool::new(false))
            .unwrap();
        let source_path = root.join("original.png");
        let source_snapshot =
            crate::source_identity::SourceSnapshot::capture(&source_path, &AtomicBool::new(false))
                .unwrap();
        ConvertedStage::fixture(stage, verified, source_path, source_snapshot)
    }
    fn find_intent(root: &Path) -> PathBuf {
        fs::read_dir(root.join("journal"))
            .unwrap()
            .map(|v| v.unwrap().path())
            .find(|v| v.to_string_lossy().ends_with(".intent.json"))
            .unwrap()
    }
    #[test]
    fn retry_collision_keeps_existing_file_and_updates_checkpoint_before_publish() {
        let root = fixture();
        let source = root.join("original.png");
        let first = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        fs::write(&first, b"sentinel").unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let checkpoint_path = root.join("checkpoint.json");
        let checkpoint = crate::checkpoint::QueueCheckpoint::new(checkpoint_path.clone());
        checkpoint
            .begin(crate::checkpoint::Checkpoint {
                version: 1,
                settings: serde_json::json!({}),
                files: vec![serde_json::json!({"id":id,"path":source,"plannedOutput":first})],
                states: [(id.clone(), crate::checkpoint::QueueState::Pending)].into(),
                modified: Default::default(),
                results: Default::default(),
                identities: Default::default(),
            })
            .unwrap();
        checkpoint
            .set_state(&id, crate::checkpoint::QueueState::Active)
            .unwrap();
        let mut update = |old: &Path, new: &Path| checkpoint.revise_active_output(&id, old, new);
        let receipt = commit_png_retry(
            converted(&root),
            &source,
            &first,
            &AtomicBool::new(false),
            RenameRetry {
                base: &first,
                checkpoint_update: &mut update,
            },
        )
        .unwrap();
        assert_eq!(receipt.destination, root.join("output (1).jxl"));
        assert_eq!(fs::read(&first).unwrap(), b"sentinel");
        assert_eq!(
            fs::read(&receipt.destination).unwrap(),
            b"verified image fixture"
        );
        assert_eq!(
            crate::checkpoint::QueueCheckpoint::new(checkpoint_path)
                .read()
                .unwrap()
                .unwrap()
                .files[0]["plannedOutput"],
            receipt.destination.to_string_lossy().as_ref()
        );
        assert!(
            review_intent(&receipt.intent_path)
                .unwrap()
                .completion_marker_present
        );
        let reviews: Vec<_> = fs::read_dir(root.join("journal"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.to_string_lossy().ends_with(".intent.json"))
            .map(|p| review_intent(&p).unwrap())
            .collect();
        assert_eq!(reviews.len(), 2);
        assert_eq!(
            reviews
                .iter()
                .filter(|r| r.collision_marker_present && !r.completion_marker_present)
                .count(),
            1
        );
        assert_eq!(
            reviews
                .iter()
                .filter(|r| r.completion_marker_present && !r.collision_marker_present)
                .count(),
            1
        );
        assert_eq!(
            reviews[0].intent.stage_identity,
            reviews[1].intent.stage_identity
        );
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn retry_crash_after_publish_retains_uncertain_final_intent() {
        let root = fixture();
        let source = root.join("original.png");
        let first = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        fs::write(&first, b"sentinel").unwrap();
        let mut selected = first.clone();
        let mut update = |old: &Path, new: &Path| {
            assert_eq!(old, selected);
            selected = new.to_owned();
            Ok(())
        };
        let result = commit_parts_with_retry(
            converted(&root).into_parts(),
            &source,
            &first,
            &AtomicBool::new(false),
            None,
            Some(RenameRetry {
                base: &first,
                checkpoint_update: &mut update,
            }),
            |point| match point {
                CommitPoint::Published => Err(io::Error::other("injected crash")),
                _ => Ok(()),
            },
        );
        assert!(result.is_err());
        assert_eq!(selected, root.join("output (1).jxl"));
        assert_eq!(fs::read(&first).unwrap(), b"sentinel");
        assert_eq!(fs::read(&selected).unwrap(), b"verified image fixture");
        assert_eq!(fs::read(&source).unwrap(), b"original");
        let reviews: Vec<_> = fs::read_dir(root.join("journal"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.to_string_lossy().ends_with(".intent.json"))
            .map(|p| review_intent(&p).unwrap())
            .collect();
        assert_eq!(reviews.len(), 2);
        assert_eq!(
            reviews
                .iter()
                .filter(|r| r.collision_marker_present)
                .count(),
            1
        );
        assert!(reviews.iter().all(|r| !r.completion_marker_present));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn retry_checkpoint_failure_retains_stage_and_does_not_publish_next_name() {
        let root = fixture();
        let source = root.join("original.png");
        let first = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        fs::write(&first, b"sentinel").unwrap();
        let mut fail = |_: &Path, _: &Path| Err(io::Error::other("injected checkpoint failure"));
        assert!(commit_png_retry(
            converted(&root),
            &source,
            &first,
            &AtomicBool::new(false),
            RenameRetry {
                base: &first,
                checkpoint_update: &mut fail
            }
        )
        .is_err());
        assert_eq!(fs::read(&first).unwrap(), b"sentinel");
        assert!(!root.join("output (1).jxl").exists());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert!(fs::read_dir(&root)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().starts_with(".jxl-")));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn commit_and_review_never_touch_the_original() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let receipt = commit_png(
            converted(&root),
            &source,
            &destination,
            &AtomicBool::new(false),
        )
        .unwrap();
        let review = review_intent(&receipt.intent_path).unwrap();
        assert!(review.completion_marker_present);
        assert_eq!(review.intent.source, source);
        assert_eq!(review.intent.source_identity, receipt.source_identity);
        assert!(same_verified_output(
            &receipt.stage_identity,
            &receipt.output_identity
        ));
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&destination).unwrap(), b"verified image fixture");
        let journal = root.join("journal");
        assert!(crate::unresolved_output_gate::check(&root, &journal).is_ok());
        // Both complete and incomplete publications have unverified inventory rows.
        fs::remove_file(record_path(&journal, &review.intent.id, "committed")).unwrap();
        let rows = crate::batch_artifact_inventory::inventory(&journal, true).unwrap();
        assert!(rows.iter().any(|row| row["path"] == serde_json::json!(receipt.intent_path)
            && row["disposition"] == "artifactNeedsReview"
            && row["artifactKind"] == "Unverified journal record"
            && row["reviewIssue"] == serde_json::Value::Null));
        assert!(crate::unresolved_output_gate::check(&root, &journal).is_err());
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn timestamps_are_applied_before_commit_and_failure_never_publishes() {
        use std::time::{Duration, SystemTime};
        let root = fixture();
        let source = root.join("original.png");
        let output = root.join("dated.jxl");
        fs::write(&source, b"original").unwrap();
        let source_file = fs::OpenOptions::new().write(true).open(&source).unwrap();
        source_file
            .set_times(
                fs::FileTimes::new()
                    .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000)),
            )
            .unwrap();
        drop(source_file);
        let helper = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/remove-original.exe");
        let policy = crate::output_times::TimestampPolicy {
            helper: &helper,
            creation: true,
            modified: true,
            timeout: Duration::from_secs(30),
        };
        let receipt = commit_png_with_policy(
            converted(&root),
            &source,
            &output,
            &AtomicBool::new(false),
            None,
            Some(policy),
        )
        .unwrap();
        assert_eq!(
            fs::metadata(&source).unwrap().modified().unwrap(),
            fs::metadata(&output).unwrap().modified().unwrap()
        );
        assert_eq!(
            fs::metadata(&source).unwrap().created().unwrap(),
            fs::metadata(&output).unwrap().created().unwrap()
        );
        let review = review_intent(&receipt.intent_path).unwrap();
        assert!(review.completion_marker_present);
        assert_eq!(
            review.intent.stage_identity.modified,
            receipt.output_identity.modified
        );
        let missing = root.join("missing-helper.exe");
        let failed = root.join("failed.jxl");
        let bad = crate::output_times::TimestampPolicy {
            helper: &missing,
            ..policy
        };
        assert!(commit_png_with_policy(
            converted(&root),
            &source,
            &failed,
            &AtomicBool::new(false),
            None,
            Some(bad)
        )
        .is_err());
        assert!(!failed.exists());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn mismatched_source_is_rejected_before_publication() {
        let root = fixture();
        let source = root.join("original.png");
        let other = root.join("other.png");
        fs::write(&source, b"original").unwrap();
        fs::write(&other, b"other").unwrap();
        let destination = root.join("output.jxl");
        assert!(commit_png(
            converted(&root),
            &other,
            &destination,
            &AtomicBool::new(false)
        )
        .is_err());
        assert!(!destination.exists());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&other).unwrap(), b"other");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn source_change_after_intent_never_creates_completion_marker() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let result = commit_with_hook(
            converted(&root),
            &source,
            &destination,
            &AtomicBool::new(false),
            |point| {
                if matches!(point, CommitPoint::IntentSynced) {
                    fs::write(&source, b"changed")?;
                }
                Ok(())
            },
        );
        assert!(result.is_err());
        let review = review_intent(&find_intent(&root)).unwrap();
        assert!(!review.completion_marker_present);
        assert!(!destination.exists());
        assert_eq!(fs::read(&source).unwrap(), b"changed");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn interruption_before_publish_leaves_intent_and_stage_for_review() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let result = commit_with_hook(
            converted(&root),
            &source,
            &destination,
            &AtomicBool::new(false),
            |point| {
                if matches!(point, CommitPoint::IntentSynced) {
                    Err(io::Error::other("simulated crash"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_err());
        let review = review_intent(&find_intent(&root)).unwrap();
        assert!(!review.completion_marker_present);
        assert!(review.intent.stage.exists());
        assert!(!destination.exists());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn interruption_after_publish_retains_output_and_requires_review() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let result = commit_with_hook(
            converted(&root),
            &source,
            &destination,
            &AtomicBool::new(false),
            |point| {
                if matches!(point, CommitPoint::Published) {
                    Err(io::Error::other("simulated crash"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_err());
        let review = review_intent(&find_intent(&root)).unwrap();
        assert!(!review.completion_marker_present);
        assert_eq!(fs::read(&destination).unwrap(), b"verified image fixture");
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn uncertain_publication_reports_failure_and_journal_in_review_record() {
        let error = publication_uncertain(Path::new("output.jxl"), Path::new("journal/intent.json"),
            io::Error::other("sharing violation"));
        let outcome: crate::checkpointed_batch::Outcome<(), io::Error> =
            uncertain_outcome("source.jpg", error);
        match outcome {
            crate::checkpointed_batch::Outcome::Failure { record, .. } => {
                let message = record["message"].as_str().unwrap();
                assert!(message.contains("sharing violation"));
                assert!(message.contains("journal/intent.json"));
                assert_eq!(record["status"], "needs-review");
                assert_eq!(record["reviewIssue"], "output-uncertain");
            }
            _ => panic!("uncertain publication must require review"),
        }
    }
    #[test]
    fn cancellation_after_rename_is_typed_as_uncertain_and_keeps_both_files() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let cancel = AtomicBool::new(false);
        let error = commit_with_hook(converted(&root), &source, &destination, &cancel, |point| {
            if matches!(point, CommitPoint::Published) {
                cancel.store(true, std::sync::atomic::Ordering::Release);
            }
            Ok(())
        })
        .err()
        .unwrap();
        assert!(is_publication_uncertain(&error));
        let outcome: crate::checkpointed_batch::Outcome<(), io::Error> =
            uncertain_outcome("original.png", error);
        match outcome {
            crate::checkpointed_batch::Outcome::Failure { record, .. } => {
                assert_eq!(record["status"], "needs-review");
                assert_eq!(record["reviewIssue"], "output-uncertain");
                assert_eq!(record["outputPath"], destination.to_str().unwrap());
                let message = record["message"].as_str().unwrap();
                assert!(message.contains("Reason:"));
                assert!(message.contains("Journal:"));
                assert!(message.chars().count() <= 512);
            }
            _ => panic!("uncertain publication must require review"),
        }
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&destination).unwrap(), b"verified image fixture");
        assert!(
            !review_intent(&find_intent(&root))
                .unwrap()
                .completion_marker_present
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn output_replacement_before_receipt_is_rejected_and_original_retained() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let result = commit_with_hook(
            converted(&root),
            &source,
            &destination,
            &AtomicBool::new(false),
            |point| {
                if matches!(point, CommitPoint::Published) {
                    fs::write(&destination, b"replaced output")?;
                }
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&destination).unwrap(), b"replaced output");
        assert!(
            !review_intent(&find_intent(&root))
                .unwrap()
                .completion_marker_present
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn tampered_completion_identity_is_not_trusted_on_review() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let receipt = commit_png(
            converted(&root),
            &source,
            &destination,
            &AtomicBool::new(false),
        )
        .unwrap();
        let mut marker: serde_json::Value =
            serde_json::from_slice(&fs::read(&receipt.completion_path).unwrap()).unwrap();
        marker["outputIdentity"]["sha256"] = "0".repeat(64).into();
        fs::write(
            &receipt.completion_path,
            serde_json::to_vec(&marker).unwrap(),
        )
        .unwrap();
        assert!(
            !review_intent(&receipt.intent_path)
                .unwrap()
                .completion_marker_present
        );
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn occupied_destination_remains_unchanged_and_stage_is_retained() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        fs::write(&destination, b"existing").unwrap();
        assert!(commit_png(
            converted(&root),
            &source,
            &destination,
            &AtomicBool::new(false)
        )
        .is_err());
        let review = review_intent(&find_intent(&root)).unwrap();
        assert!(review.intent.stage.exists());
        assert!(!review.completion_marker_present);
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&destination).unwrap(), b"existing");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn journal_swap_and_record_mutation_are_blocked_during_commit() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let item = converted(&root);
        let ownership = item.stage().journal_path().to_owned();
        let journal = root.join("journal");
        let moved = root.join("journal-moved");
        let mut checked = false;
        let receipt = commit_with_hook(
            item,
            &source,
            &destination,
            &AtomicBool::new(false),
            |point| {
                if matches!(point, CommitPoint::IntentSynced) {
                    checked = true;
                    assert!(fs::rename(&journal, &moved).is_err());
                    assert!(fs::write(&ownership, b"attacker").is_err());
                    assert!(fs::write(find_intent(&root), b"attacker").is_err());
                }
                Ok(())
            },
        )
        .unwrap();
        assert!(checked);
        assert!(
            review_intent(&receipt.intent_path)
                .unwrap()
                .completion_marker_present
        );
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read(&destination).unwrap(), b"verified image fixture");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn refuses_replaced_journal_junction_before_publication() {
        use std::process::Command;
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let item = converted(&root);
        let staged_path = item.stage().path().to_owned();
        let journal = root.join("journal");
        let preserved_journal = root.join("journal-original");
        let other = root.join("other");
        fs::create_dir(&other).unwrap();
        fs::rename(&journal, &preserved_journal).unwrap();
        let output = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&journal)
            .arg(&other)
            .output()
            .unwrap();
        assert!(output.status.success(), "Could not create junction fixture");
        assert!(commit_png(item, &source, &destination, &AtomicBool::new(false)).is_err());
        assert!(!destination.exists());
        assert!(staged_path.exists());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_replaced_ownership_record_without_touching_files() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let item = converted(&root);
        let staged_path = item.stage().path().to_owned();
        let ownership = item.stage().journal_path().to_owned();
        let original_record = root.join("retained-record.json");
        fs::rename(&ownership, &original_record).unwrap();
        fs::write(&ownership, b"{\"version\":1}").unwrap();
        assert!(commit_png(item, &source, &destination, &AtomicBool::new(false)).is_err());
        assert!(!destination.exists());
        assert!(staged_path.exists());
        assert!(original_record.exists());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_byte_identical_ownership_record_replacement() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let item = converted(&root);
        let staged_path = item.stage().path().to_owned();
        let ownership = item.stage().journal_path().to_owned();
        let bytes = fs::read(&ownership).unwrap();
        fs::rename(&ownership, root.join("retained-record.json")).unwrap();
        fs::write(&ownership, &bytes).unwrap();
        assert!(commit_png(item, &source, &destination, &AtomicBool::new(false)).is_err());
        assert!(staged_path.exists());
        assert!(!destination.exists());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_replacement_journal_directory_even_with_identical_record() {
        let root = fixture();
        let source = root.join("original.png");
        let destination = root.join("output.jxl");
        fs::write(&source, b"original").unwrap();
        let item = converted(&root);
        let staged_path = item.stage().path().to_owned();
        let ownership_name = item.stage().journal_path().file_name().unwrap().to_owned();
        let ownership_bytes = fs::read(item.stage().journal_path()).unwrap();
        fs::rename(root.join("journal"), root.join("retained-journal")).unwrap();
        fs::create_dir(root.join("journal")).unwrap();
        fs::write(root.join("journal").join(ownership_name), ownership_bytes).unwrap();
        assert!(commit_png(item, &source, &destination, &AtomicBool::new(false)).is_err());
        assert!(staged_path.exists());
        assert!(!destination.exists());
        assert_eq!(fs::read(&source).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn real_png_conversion_is_published_after_verification() {
        use crate::pixel_conversion::{convert_png, Tools};
        use std::time::Duration;
        const PNG: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 1, 115, 82, 71, 66, 0, 174, 206, 28, 233, 0,
            0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1, 1, 0, 201, 254, 146,
            239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
        ];
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (encoder, decoder, inspector) = (
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
            bin.join("jxlinfo.exe"),
        );
        if !encoder.is_file() || !decoder.is_file() || !inspector.is_file() {
            return;
        }
        let root = fixture();
        let source = root.join("source.png");
        let destination = root.join("output.jxl");
        fs::write(&source, PNG).unwrap();
        let cancelled = AtomicBool::new(false);
        let converted = convert_png(
            &source,
            &root,
            &root.join("journal"),
            Tools {
                encoder: &encoder,
                decoder: &decoder,
                inspector: &inspector,
            },
            &cancelled,
            Duration::from_secs(30),
        )
        .unwrap();
        let receipt = commit_png(converted, &source, &destination, &cancelled).unwrap();
        assert!(
            review_intent(&receipt.intent_path)
                .unwrap()
                .completion_marker_present
        );
        assert!(fs::metadata(&destination).unwrap().len() > 0);
        assert_eq!(fs::read(&source).unwrap(), PNG);
        fs::remove_dir_all(root).unwrap();
    }
}
