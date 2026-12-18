//! Private bounded streaming JPEG reconstruction check. No scratch output or
//! original action is performed. Exact bytes are verified by length and SHA-256.
use crate::source_identity::{SourceIdentity, SourceSnapshot};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Write},
    path::Path,
    sync::atomic::AtomicBool,
    time::Duration,
};

struct HashSink {
    hash: Sha256,
    length: u64,
}
impl Write for HashSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.hash.update(bytes);
        self.length = self
            .length
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| io::Error::other("Reconstruction length overflow"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Decoder stdout is hard-limited to the original byte count, with no copy on
/// disk. The JXL source identity is revalidated before returning.
pub fn verify(
    jxl: &Path,
    decoder: &Path,
    expected: &SourceIdentity,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<bool> {
    if !jxl.is_absolute()
        || !decoder.is_absolute()
        || expected.size == 0
        || expected.sha256.len() != 64
        || !expected.sha256.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid JPEG verification request",
        ));
    }
    let snapshot = SourceSnapshot::capture_output(jxl, cancel)?;
    #[cfg(windows)]
    {
        let mut sink = HashSink {
            hash: Sha256::new(),
            length: 0,
        };
        crate::stage_process::run_to_sink(
            decoder,
            &[
                jxl.as_os_str().into(),
                "-".into(),
                "--output_format=jpeg".into(),
            ],
            &mut sink,
            expected.size,
            cancel,
            timeout,
        )
        .map_err(io::Error::other)?;
        snapshot.assert_output_unchanged(cancel)?;
        Ok(sink.length == expected.size
            && format!("{:x}", sink.hash.finalize()).eq_ignore_ascii_case(&expected.sha256))
    }
    #[cfg(not(windows))]
    {
        let _ = (snapshot, cancel, timeout);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Streaming decoder requires Windows",
        ))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn real_reconstruction_is_exact_and_output_is_bounded() {
        let bin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin");
        let (magick, encoder, decoder) = (
            bin.join("imagemagick/magick.exe"),
            bin.join("cjxl.exe"),
            bin.join("djxl.exe"),
        );
        if [&magick, &encoder, &decoder].iter().any(|p| !p.is_file()) {
            return;
        }
        let root = std::env::temp_dir().join(format!("jxl-jpeg-stream-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        let jxl = root.join("encoded.jxl");
        let cancel = AtomicBool::new(false);
        crate::process_runner::run_tool(
            &magick,
            &[
                "-size".into(),
                "4x4".into(),
                "xc:red".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        let identity = SourceSnapshot::capture(&source, &cancel).unwrap().identity;
        crate::process_runner::run_tool(
            &encoder,
            &[
                source.as_os_str().into(),
                jxl.as_os_str().into(),
                "--lossless_jpeg=1".into(),
            ],
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(verify(&jxl, &decoder, &identity, &cancel, Duration::from_secs(30)).unwrap());
        let mut too_small = identity.clone();
        too_small.size -= 1;
        assert!(verify(&jxl, &decoder, &too_small, &cancel, Duration::from_secs(30)).is_err());
        let mut wrong = identity.clone();
        wrong.sha256 = "0".repeat(64);
        assert!(!verify(&jxl, &decoder, &wrong, &cancel, Duration::from_secs(30)).unwrap());
        cancel.store(true, std::sync::atomic::Ordering::Release);
        assert!(verify(&jxl, &decoder, &identity, &cancel, Duration::from_secs(30)).is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        fs::remove_dir_all(root).unwrap();
    }
}
