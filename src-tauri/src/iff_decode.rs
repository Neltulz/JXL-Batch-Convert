//! Experimental Maya IFF inspection and private OIIO decoding. Source files are
//! not modified; generated scratch files are retained for review. The legacy
//! preparation entry point remains disabled pending further verification. OIIO
//! writes its scratch image by pathname and compares its own decoder output;
//! these checks do not prove an independently decoded, identity-bound result.
//! Windows read pins do not exclude pre-existing writable memory mappings.
use crate::{process_runner::run_tool, source_identity::SourceSnapshot};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IffColor {
    Srgb,
    LinearSrgb,
    AcesCg,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IffInfo {
    pub width: u32,
    pub height: u32,
    pub channels: u8,
    pub depth: u8,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Inspect using the trusted OIIO executable while checking that the exact
/// source stays unchanged. Unsupported depths/channels fail closed.
pub fn inspect(
    source: &Path,
    tool: &Path,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> io::Result<IffInfo> {
    if !source.is_absolute()
        || !tool.is_absolute()
        || source
            .extension()
            .and_then(|s| s.to_str())
            .is_none_or(|s| !s.eq_ignore_ascii_case("iff"))
    {
        return Err(invalid("Expected absolute IFF source and decoder paths"));
    }
    let snapshot = SourceSnapshot::capture(source, cancelled)?;
    let args: Vec<OsString> = vec![
        "--info".into(),
        "-v".into(),
        "-a".into(),
        source.as_os_str().into(),
    ];
    let report = run_tool(tool, &args, cancelled, timeout).map_err(io::Error::other)?;
    snapshot.assert_unchanged(cancelled)?;
    parse_info(&report.stdout)
}

fn parse_info(text: &str) -> io::Result<IffInfo> {
    let mut parsed = Vec::new();
    for line in text.lines() {
        let Some((_, rest)) = line.rsplit_once(": ") else {
            continue;
        };
        let fields: Vec<_> = rest.split(',').map(str::trim).collect();
        if fields.len() < 3 {
            continue;
        }
        let dims: Vec<_> = fields[0].split('x').map(str::trim).collect();
        let channel = fields[1]
            .strip_suffix(" channel")
            .and_then(|v| v.trim().parse::<u8>().ok());
        let mut format = fields[2].split_whitespace();
        let depth = match format.next() {
            Some("uint8") => 8,
            Some("uint16") => 16,
            _ => continue,
        };
        if format.next().is_none_or(|v| !v.eq_ignore_ascii_case("iff")) || dims.len() != 2 {
            continue;
        }
        if let (Ok(width), Ok(height), Some(channels)) =
            (dims[0].parse::<u32>(), dims[1].parse::<u32>(), channel)
        {
            if width > 0 && height > 0 && matches!(channels, 3 | 4) {
                parsed.push(IffInfo {
                    width,
                    height,
                    channels,
                    depth,
                });
            }
        }
    }
    if parsed.len() != 1 {
        return Err(invalid(
            "Unsupported or ambiguous Maya IFF dimensions, depth, or channels",
        ));
    }
    Ok(parsed[0])
}

/// Explicitly refuses preparation rather than silently losing alpha, precision,
/// or the selected color interpretation. No scratch file is created.
pub fn prepare(_info: IffInfo, _color: IffColor) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "IFF decode preparation is not yet verified; original retained",
    ))
}

pub struct PreparedIff {
    pub path: PathBuf,
    pub scratch: PathBuf,
    pub info: IffInfo,
    pub color: IffColor,
    source: SourceSnapshot,
    intermediate: SourceSnapshot,
    _scratch_guard: crate::output_commit::journal_io::LockedDirectory,
    #[cfg(windows)]
    _source_pin: crate::source_identity::ReadPin,
    #[cfg(windows)]
    _intermediate_pin: crate::source_identity::ReadPin,
}
impl PreparedIff {
    pub fn assert_unchanged(&self, cancel: &AtomicBool) -> io::Result<()> {
        self.source.assert_unchanged(cancel)?;
        self.intermediate.assert_unchanged(cancel)
    }
}

/// Private experimental path. Scratch is retained on failure and success.
pub fn decode(
    source: &Path,
    scratch_root: &Path,
    tool: &Path,
    color: IffColor,
    threads: u32,
    cancel: &AtomicBool,
    timeout: Duration,
) -> io::Result<PreparedIff> {
    if !scratch_root.is_absolute() || !(1..=64).contains(&threads) || timeout.is_zero() {
        return Err(invalid("Invalid IFF decode request"));
    }
    let _root_guard = crate::output_commit::journal_io::LockedDirectory::open(scratch_root)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| invalid("Invalid deadline"))?;
    let snapshot = SourceSnapshot::capture(source, cancel)?;
    #[cfg(windows)]
    let source_pin = snapshot.pin_read_only(cancel)?;
    let remaining = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "IFF deadline expired"))
    };
    let info = inspect(source, tool, cancel, remaining()?)?;
    snapshot.assert_unchanged(cancel)?;
    let scratch = scratch_root.join(format!("jxl-iff-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&scratch)?;
    let scratch_guard = crate::output_commit::journal_io::LockedDirectory::open(&scratch)?;
    let raw_output = scratch.join("decoded.png");
    let invoke =
        |args: Vec<OsString>| run_tool(tool, &args, cancel, remaining()?).map_err(io::Error::other);
    invoke(vec![
        "--threads".into(),
        threads.to_string().into(),
        "--noautocc".into(),
        "--no-autopremult".into(),
        source.as_os_str().into(),
        "--attrib".into(),
        "oiio:ColorSpace".into(),
        if color == IffColor::Srgb {
            "sRGB".into()
        } else {
            "Linear".into()
        },
        "--attrib:type=int".into(),
        "oiio:UnassociatedAlpha".into(),
        "1".into(),
        "-d".into(),
        format!("uint{}", info.depth).into(),
        "-o".into(),
        raw_output.as_os_str().into(),
    ])?;
    let output = if color == IffColor::AcesCg {
        #[cfg(windows)]
        let _raw_pin = SourceSnapshot::capture(&raw_output, cancel)?.pin_read_only(cancel)?;
        let tagged = scratch.join("decoded-aces.png");
        tag_aces(&raw_output, &tagged)?;
        tagged
    } else {
        raw_output
    };
    let intermediate = SourceSnapshot::capture(&output, cancel)?;
    #[cfg(windows)]
    let intermediate_pin = intermediate.pin_read_only(cancel)?;
    validate_png(&output, info, color)?;
    invoke(vec![
        "--threads".into(),
        "1".into(),
        "--noautocc".into(),
        "--no-autopremult".into(),
        source.as_os_str().into(),
        output.as_os_str().into(),
        "--fail".into(),
        "0".into(),
        "--failpercent".into(),
        "0".into(),
        "--diff".into(),
    ])?;
    intermediate.assert_unchanged(cancel)?;
    snapshot.assert_unchanged(cancel)?;
    Ok(PreparedIff {
        path: output,
        scratch,
        info,
        color,
        source: snapshot,
        intermediate,
        _scratch_guard: scratch_guard,
        #[cfg(windows)]
        _source_pin: source_pin,
        #[cfg(windows)]
        _intermediate_pin: intermediate_pin,
    })
}

const ACES_CHROMA: [u32; 8] = [32168, 33767, 71300, 29300, 16500, 83000, 12800, 4400];
fn png_chunk(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(body);
    let mut crc = !0u32;
    for byte in &out[4..] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
    out
}
pub(crate) fn tag_aces(source: &Path, destination: &Path) -> io::Result<()> {
    use std::io::Write;
    let mut data = Vec::new();
    fs::File::open(source)?
        .take(256 * 1024 * 1024 + 1)
        .read_to_end(&mut data)?;
    if data.len() < 33
        || data.len() > 256 * 1024 * 1024
        || !data.starts_with(b"\x89PNG\r\n\x1a\n")
        || &data[12..16] != b"IHDR"
        || u32::from_be_bytes(data[8..12].try_into().unwrap()) != 13
    {
        return Err(invalid("Invalid IFF PNG for color tagging"));
    }
    let mut result = data[..33].to_vec();
    let mut chroma = Vec::new();
    for value in ACES_CHROMA {
        chroma.extend_from_slice(&value.to_be_bytes());
    }
    result.extend_from_slice(&png_chunk(b"cHRM", &chroma));
    result.extend_from_slice(&png_chunk(b"gAMA", &100000u32.to_be_bytes()));
    let mut offset = 33usize;
    let mut image = false;
    while offset < data.len() {
        if data.len() - offset < 12 {
            return Err(invalid("Truncated PNG"));
        }
        let len = u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        let next = offset
            .checked_add(12)
            .and_then(|n| n.checked_add(len))
            .filter(|n| *n <= data.len())
            .ok_or_else(|| invalid("Invalid PNG length"))?;
        let kind = &data[offset + 4..offset + 8];
        if kind == b"IDAT" {
            image = true;
        }
        if image
            || ![b"cHRM", b"gAMA", b"sRGB", b"iCCP", b"cICP"]
                .iter()
                .any(|v| *v == kind)
        {
            result.extend_from_slice(&data[offset..next]);
        }
        offset = next;
    }
    if !image {
        return Err(invalid("PNG has no image data"));
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    file.write_all(&result)?;
    file.sync_all()
}

fn validate_png(path: &Path, info: IffInfo, color: IffColor) -> io::Result<()> {
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(256 * 1024 * 1024 + 1)
        .read_to_end(&mut data)?;
    if data.len() > 256 * 1024 * 1024 || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(invalid("Invalid PNG intermediate"));
    }
    let mut offset = 8usize;
    let (mut ihdr, mut srgb, mut linear, mut idat, mut end, mut aces, mut conflict) =
        (false, false, false, false, false, false, false);
    let (mut chroma_count, mut gamma_count) = (0u8, 0u8);
    while offset < data.len() {
        if data.len() - offset < 12 {
            return Err(invalid("Truncated PNG"));
        }
        let size = u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        let next = offset
            .checked_add(12)
            .and_then(|n| n.checked_add(size))
            .filter(|n| *n <= data.len())
            .ok_or_else(|| invalid("Bad PNG chunk"))?;
        let name = &data[offset + 4..offset + 8];
        let body = &data[offset + 8..next - 4];
        let mut crc = !0u32;
        for byte in &data[offset + 4..next - 4] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(crc & 1)));
            }
        }
        crc = !crc;
        if crc != u32::from_be_bytes(data[next - 4..next].try_into().unwrap()) {
            return Err(invalid("PNG checksum mismatch"));
        }
        match name {
            b"IHDR" if offset == 8 && size == 13 => {
                if u32::from_be_bytes(body[0..4].try_into().unwrap()) != info.width
                    || u32::from_be_bytes(body[4..8].try_into().unwrap()) != info.height
                    || body[8] != info.depth
                    || body[9] != if info.channels == 4 { 6 } else { 2 }
                {
                    return Err(invalid("PNG dimensions, depth or alpha mismatch"));
                }
                ihdr = true;
            }
            b"sRGB" if !idat => srgb = true,
            b"gAMA" if !idat && size == 4 => {
                gamma_count = gamma_count.saturating_add(1);
                linear = body == [0, 1, 134, 160];
            }
            b"cHRM" if !idat && size == 32 => {
                chroma_count = chroma_count.saturating_add(1);
                aces = body
                    .chunks_exact(4)
                    .map(|v| u32::from_be_bytes(v.try_into().unwrap()))
                    .eq(ACES_CHROMA);
            }
            b"iCCP" | b"cICP" => conflict = true,
            b"gAMA" | b"cHRM" | b"sRGB" => conflict = true,
            b"IDAT" => idat = true,
            b"IEND" if size == 0 && next == data.len() => end = true,
            _ => (),
        }
        offset = next;
    }
    if !ihdr
        || !idat
        || !end
        || match color {
            IffColor::Srgb => !srgb,
            IffColor::LinearSrgb => !linear || srgb,
            IffColor::AcesCg => {
                !aces || !linear || srgb || conflict || chroma_count != 1 || gamma_count != 1
            }
        }
    {
        return Err(invalid("PNG color interpretation cannot be verified"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_rgb_and_alpha_precision() {
        assert_eq!(
            parse_info("x.iff : 100 x 200, 4 channel, uint16 iff").unwrap(),
            IffInfo {
                width: 100,
                height: 200,
                channels: 4,
                depth: 16
            }
        );
    }
    #[test]
    fn rejects_unsupported_and_ambiguous() {
        assert!(parse_info("x: 1 x 2, 5 channel, uint8 iff").is_err());
        assert!(parse_info("x: 1 x 2, 3 channel, float iff").is_err());
        assert!(
            parse_info("x: 1 x 2, 3 channel, uint8 iff\ny: 1 x 2, 3 channel, uint8 iff").is_err()
        );
    }
    #[test]
    fn all_color_modes_fail_closed_until_decode_verification_exists() {
        for c in [IffColor::Srgb, IffColor::LinearSrgb, IffColor::AcesCg] {
            assert_eq!(
                prepare(
                    IffInfo {
                        width: 1,
                        height: 1,
                        channels: 4,
                        depth: 16
                    },
                    c
                )
                .unwrap_err()
                .kind(),
                io::ErrorKind::Unsupported
            );
        }
    }
    #[test]
    fn real_oiio_16bit_rgba_fixture_preserves_source_and_values() {
        use crate::process_runner::run_tool;
        let root = std::env::temp_dir().join(format!("jxl-iff-fixture-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let tool = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bin/oiiotool.exe");
        if !tool.is_file() {
            fs::remove_dir_all(root).unwrap();
            return;
        }
        let source = root.join("sample.iff");
        let cancel = AtomicBool::new(false);
        run_tool(
            &tool,
            &[
                "--create".into(),
                "2x2".into(),
                "4".into(),
                "--fill:color=0.1,0.3,0.7,0.5".into(),
                "2x2+0+0".into(),
                "-d".into(),
                "uint16".into(),
                "-o".into(),
                source.as_os_str().into(),
            ],
            &cancel,
            Duration::from_secs(20),
        )
        .unwrap();
        let original = fs::read(&source).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            };
            let writer = fs::OpenOptions::new()
                .write(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
                .open(&source)
                .unwrap();
            assert!(decode(
                &source,
                &root,
                &tool,
                IffColor::Srgb,
                1,
                &cancel,
                Duration::from_secs(30)
            )
            .is_err());
            drop(writer);
        }
        let prepared = decode(
            &source,
            &root,
            &tool,
            IffColor::Srgb,
            1,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(
            prepared.info,
            IffInfo {
                width: 2,
                height: 2,
                channels: 4,
                depth: 16
            }
        );
        prepared.assert_unchanged(&cancel).unwrap();
        #[cfg(windows)]
        {
            assert!(fs::write(&source, b"changed").is_err());
            assert!(fs::write(&prepared.path, b"changed").is_err());
        }
        #[cfg(windows)]
        assert!(fs::rename(&prepared.scratch, root.join("replaced-scratch")).is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        drop(prepared);
        let linear = decode(
            &source,
            &root,
            &tool,
            IffColor::LinearSrgb,
            1,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(linear.info.depth, 16);
        linear.assert_unchanged(&cancel).unwrap();
        assert_eq!(fs::read(&source).unwrap(), original);
        drop(linear);
        let aces = decode(
            &source,
            &root,
            &tool,
            IffColor::AcesCg,
            1,
            &cancel,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(aces.info.channels, 4);
        aces.assert_unchanged(&cancel).unwrap();
        assert_eq!(fs::read(&source).unwrap(), original);
        drop(aces);
        fs::remove_dir_all(root).unwrap();
    }
}
