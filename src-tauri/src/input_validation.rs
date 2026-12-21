//! Read-only input classification and generated-output exclusion.
//!
//! These checks are advisory discovery checks, not authorization to convert or
//! mutate a file. Paths and identities can change after a check; consumers must
//! independently validate held handles before accessing or modifying files.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io,
    path::{Component, Path, PathBuf},
};

const EXTENSIONS: &[&str] = &[
    "iff", "exr", "avif", "jxr", "wdp", "hdp", "jxl", "jpg", "jpeg", "jpe", "jfif", "png", "apng",
    "gif", "ppm", "pnm", "pfm", "pam", "pgx", "webp", "tif", "tiff", "bmp", "dib", "heic", "heif",
    "jp2", "j2k", "j2c", "jpc", "psd", "psb", "tga", "icb", "vda", "vst", "ico", "cur", "dds",
    "pcx", "qoi", "pbm", "pgm", "xbm", "xpm", "sgi", "rgb", "rgba", "bw", "ras", "sun", "ff",
    "farbfeld", "dcx", "pict", "pct", "six", "sixel", "wbmp", "otb", "mtv", "palm", "pdb", "cal",
    "cals", "mng",
];

pub const GENERATED_DIRECTORY_NAMES: &[&str] = &[
    "_JXLBC_Originals",
    "_JXLBC_Out",
    "_JXLBC_Output",
    "_Originals",
    "_JXL_Output",
    "Originals [preserved]",
    "jxl_output",
    "Originals",
];

pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

/// Rejects relative paths, traversal, symlinks and Windows junctions in any
/// existing path component. This is not race-free: a component may be replaced
/// after the check, so it must not guard a destructive operation.
pub fn check_path_components(path: &Path) -> io::Result<()> {
    check_components(path, false)
}

/// Discovery may list a supported online-only input without reading its data.
pub(crate) fn check_catalog_components(path: &Path) -> io::Result<()> {
    check_components(path, is_supported(path))
}

fn check_components(path: &Path, _allow_online_leaf: bool) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Path must be absolute",
        ));
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Parent traversal is not allowed",
            ));
        }
        current.push(component.as_os_str());
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        let metadata = fs::symlink_metadata(&current)?;
        if metadata.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Symbolic links are not accepted",
            ));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if _allow_online_leaf && current == path && metadata.is_file() {
                crate::windows_cloud::check_catalog_file(&current, metadata.file_attributes())?;
            } else {
                crate::windows_cloud::check_component(&current, metadata.file_attributes())?;
            }
        }
    }
    Ok(())
}

/// Identity used for advisory exclusion; all fields must match. Missing or
/// uncertain identity leaves a file eligible for review rather than hiding it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedIdentity {
    pub device: u64,
    pub inode: u64,
    pub size: u64,
    pub modified: i128,
    pub changed: i128,
}

#[cfg(windows)]
fn opened_identity(file: &File) -> io::Result<GeneratedIdentity> {
    use std::{
        mem::{size_of, zeroed},
        os::windows::io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_BASIC_INFO,
    };
    let handle = file.as_raw_handle() as _;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut basic: FILE_BASIC_INFO = unsafe { zeroed() };
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            &mut basic as *mut _ as _,
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let inode = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    crate::windows_cloud::validate(file, info.dwFileAttributes)?;
    if inode == 0 || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "File identity unavailable",
        ));
    }
    const EPOCH: i128 = 116_444_736_000_000_000;
    Ok(GeneratedIdentity {
        device: u64::from(info.dwVolumeSerialNumber),
        inode,
        size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        modified: (i128::from(basic.LastWriteTime) - EPOCH) * 100,
        changed: (i128::from(basic.ChangeTime) - EPOCH) * 100,
    })
}

#[cfg(unix)]
fn opened_identity(file: &File) -> io::Result<GeneratedIdentity> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.ino() == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "File identity unavailable",
        ));
    }
    Ok(GeneratedIdentity {
        device: meta.dev(),
        inode: meta.ino(),
        size: meta.size(),
        modified: i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()),
        changed: i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec()),
    })
}

pub fn generated_identity(path: &Path) -> io::Result<GeneratedIdentity> {
    check_path_components(path)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    opened_identity(&options.open(path)?)
}

fn path_key(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.into_owned()
    }
}

pub struct InputPolicy {
    excluded_names: Vec<String>,
    excluded_directories: Vec<PathBuf>,
    generated: HashMap<String, GeneratedIdentity>,
}
impl InputPolicy {
    pub fn new(excluded_names: &[String], canonical_directories: &[PathBuf]) -> io::Result<Self> {
        if canonical_directories
            .iter()
            .any(|p| !p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Excluded directories must be absolute canonical paths",
            ));
        }
        let mut names = GENERATED_DIRECTORY_NAMES
            .iter()
            .map(|v| v.to_lowercase())
            .collect::<Vec<_>>();
        for name in excluded_names {
            if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid excluded directory name",
                ));
            }
            names.push(name.to_lowercase());
        }
        Ok(Self {
            excluded_names: names,
            excluded_directories: canonical_directories.to_vec(),
            generated: HashMap::new(),
        })
    }
    pub fn record_generated(
        &mut self,
        canonical_path: &Path,
        identity: GeneratedIdentity,
    ) -> io::Result<()> {
        if !canonical_path.is_absolute() || identity.inode == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid generated-file identity",
            ));
        }
        self.generated.insert(path_key(canonical_path), identity);
        Ok(())
    }
    /// The explicitly selected root is always eligible, matching Electron's
    /// behavior; exclusions apply only to descendants encountered by scanning.
    pub fn exclude_directory(&self, canonical_path: &Path, is_root: bool) -> bool {
        if is_root {
            return false;
        }
        if canonical_path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| self.excluded_names.iter().any(|n| *n == s.to_lowercase()))
        {
            return true;
        }
        self.excluded_directories
            .iter()
            .any(|dir| path_has_prefix(canonical_path, dir))
    }
    pub fn exclude_generated(&self, canonical_path: &Path, is_root: bool) -> bool {
        if is_root {
            return false;
        }
        let Some(saved) = self.generated.get(&path_key(canonical_path)) else {
            return false;
        };
        generated_identity(canonical_path).is_ok_and(|current| &current == saved)
    }
}

fn path_has_prefix(path: &Path, prefix: &Path) -> bool {
    let mut components = path.components();
    prefix.components().all(|expected| {
        components.next().is_some_and(|actual| {
            if cfg!(windows) {
                actual.as_os_str().to_string_lossy().to_lowercase()
                    == expected.as_os_str().to_string_lossy().to_lowercase()
            } else {
                actual == expected
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "jxlbc-input-validation-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn recognizes_supported_names_case_insensitively() {
        for ext in EXTENSIONS {
            assert!(is_supported(Path::new(&format!(
                "file.{}",
                ext.to_uppercase()
            ))));
        }
        assert!(!is_supported(Path::new("file.jpg.exe")));
        assert!(!is_supported(Path::new("file")));
    }
    #[test]
    fn generated_folder_exclusions_do_not_hide_root_or_similar_names() {
        let f = Fixture::new();
        let folder = f.0.join("excluded");
        let p = InputPolicy::new(&["custom".into()], &[folder.clone()]).unwrap();
        assert!(!p.exclude_directory(&folder, true));
        assert!(p.exclude_directory(&folder.join("nested"), false));
        assert!(!p.exclude_directory(&f.0.join("excluded-other"), false));
        assert!(p.exclude_directory(&f.0.join("_jxlbc_output"), false));
        assert!(p.exclude_directory(&f.0.join("CUSTOM"), false));
        assert!(InputPolicy::new(&["../escape".into()], &[]).is_err());
    }
    #[test]
    fn generated_exclusion_requires_matching_identity_and_respects_explicit_selection() {
        let f = Fixture::new();
        let path = f.0.join("generated.jxl");
        fs::write(&path, b"first").unwrap();
        let identity = generated_identity(&path).unwrap();
        let mut p = InputPolicy::new(&[], &[]).unwrap();
        p.record_generated(&path, identity).unwrap();
        assert!(p.exclude_generated(&path, false));
        assert!(!p.exclude_generated(&path, true));
        fs::write(&path, b"changed content").unwrap();
        assert!(!p.exclude_generated(&path, false));
    }
    #[test]
    fn requires_absolute_existing_non_traversal_path() {
        let f = Fixture::new();
        let file = f.0.join("a.jpg");
        fs::write(&file, b"a").unwrap();
        assert!(check_path_components(&file).is_ok());
        assert!(check_path_components(Path::new("relative.jpg")).is_err());
        assert!(check_path_components(&f.0.join("..").join("other.jpg")).is_err());
        assert!(check_path_components(&f.0.join("missing")).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn rejects_windows_junction_ancestors() {
        let f = Fixture::new();
        let actual = f.0.join("actual");
        let link = f.0.join("junction");
        fs::create_dir(&actual).unwrap();
        fs::write(actual.join("a.jpg"), b"a").unwrap();
        let status = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&actual)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
        assert!(check_path_components(&link.join("a.jpg")).is_err());
        fs::remove_dir(&link).unwrap();
    }
}
