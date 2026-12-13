//! Read-only local identity checks. They do not execute `--version`, discover
//! credentials or certify a harness protocol. Version labels are pinned approval
//! facts; concrete native adapters must still verify their protocol before prompts.
use super::contracts::*;
use crate::runner::{ports::PortFuture, records::Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
pub const DEFAULT_EXECUTABLE_BYTES: usize = 128 * 1024 * 1024;
pub trait HostIdentityVerifier: Send + Sync {
    fn verify(&self, launch: LaunchBinding) -> PortFuture<'_, ()>;
}
#[derive(Clone)]
pub struct DirectoryWitness {
    binding: DirectoryBinding,
    #[cfg(unix)]
    handle: Arc<File>,
}
impl DirectoryWitness {
    pub fn binding(&self) -> &DirectoryBinding {
        &self.binding
    }
    pub fn capture(path: &Path) -> Result<Self> {
        #[cfg(unix)]
        {
            let canonical =
                std::fs::canonicalize(path).map_err(|_| "working directory unavailable")?;
            if canonical.to_str().is_none() {
                return Err("working directory is not UTF-8".into());
            }
            let fd = rustix::fs::open(
                &canonical,
                rustix::fs::OFlags::RDONLY
                    | rustix::fs::OFlags::DIRECTORY
                    | rustix::fs::OFlags::NOFOLLOW
                    | rustix::fs::OFlags::CLOEXEC,
                rustix::fs::Mode::empty(),
            )
            .map_err(|_| "cannot retain working-directory identity")?;
            let handle = File::from(fd);
            let identity = directory_identity(&handle)?;
            let binding = DirectoryBinding {
                path: canonical,
                identity,
            };
            binding.validate()?;
            Ok(Self {
                binding,
                handle: Arc::new(handle),
            })
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            Err("local directory identity backend unavailable; provide conformant host identity checks".into())
        }
    }
    fn verify(&self, binding: &DirectoryBinding) -> Result<()> {
        if binding != &self.binding {
            return Err("working-directory binding changed".into());
        }
        #[cfg(unix)]
        {
            if directory_identity(&self.handle)? != binding.identity {
                return Err("retained working-directory identity changed".into());
            }
            let current = Self::capture(&binding.path)?;
            if current.binding != self.binding {
                return Err("working directory was replaced or redirected".into());
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            Err("local directory identity backend unavailable".into())
        }
    }
}
#[cfg(unix)]
fn directory_identity(file: &File) -> Result<String> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file
        .metadata()
        .map_err(|_| "working-directory identity unavailable")?;
    if !metadata.is_dir() {
        return Err("working-directory handle is not a directory".into());
    }
    // A held descriptor prevents inode reuse while alive; birth time distinguishes
    // replacement/reuse across downtime. No ctime: ordinary repository edits change it.
    let birth = metadata.created().map_err(
        |_| "filesystem has no directory birth-time proof; supply host-specific identity verifier",
    )?;
    let stamp = match birth.duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => format!("+{}:{}", duration.as_secs(), duration.subsec_nanos()),
        Err(error) => format!(
            "-{}:{}",
            error.duration().as_secs(),
            error.duration().subsec_nanos()
        ),
    };
    Ok(format!(
        "unix:{}:{}:{stamp}",
        metadata.dev(),
        metadata.ino()
    ))
}
/// Read and hash the explicitly supplied executable only. Preserve its final
/// basename/alias (e.g. cargo -> rustup); canonicalizing it would change argv[0].
pub fn capture_executable(
    path: &Path,
    version: &str,
    max_bytes: usize,
) -> Result<ExecutableBinding> {
    if !path.is_absolute()
        || version.trim().is_empty()
        || version.contains('\0')
        || max_bytes == 0
        || max_bytes > i32::MAX as usize
    {
        return Err("invalid executable identity request".into());
    }
    let parent = std::fs::canonicalize(path.parent().ok_or("executable parent missing")?)
        .map_err(|_| "executable directory unavailable")?;
    let path = parent.join(path.file_name().ok_or("executable name missing")?);
    if path.to_str().is_none_or(|p| p.contains('\0')) {
        return Err("executable path is not representable".into());
    }
    if !std::fs::metadata(&path)
        .map_err(|_| "executable unavailable")?
        .is_file()
    {
        return Err("executable must be a regular file".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    let mut file = options
        .open(&path)
        .map_err(|_| "executable cannot be opened")?;
    let before = file
        .metadata()
        .map_err(|_| "executable metadata unavailable")?;
    if !before.is_file() || before.len() > max_bytes as u64 {
        return Err("executable type/size unsupported".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if before.permissions().mode() & 0o111 == 0 {
            return Err("configured executable has no execute permission".into());
        }
    }
    let mut hash = Sha256::new();
    let mut total = 0usize;
    let mut buffer = [0u8; 8192];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|_| "executable read failed")?;
        if read == 0 {
            break;
        }
        total = total.checked_add(read).ok_or("executable size overflow")?;
        if total > max_bytes {
            return Err("executable byte bound exceeded".into());
        }
        hash.update(&buffer[..read]);
    }
    let after = file
        .metadata()
        .map_err(|_| "executable metadata unavailable")?;
    if before.len() != after.len() || before.modified().ok() != after.modified().ok() {
        return Err("executable changed while inspected".into());
    }
    Ok(ExecutableBinding {
        path,
        content: hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
            .try_into()?,
        version: version.into(),
    })
}
pub struct LocalIdentityVerifier {
    directories: BTreeMap<PathBuf, DirectoryWitness>,
    executables: BTreeMap<PathBuf, ExecutableBinding>,
    max_bytes: usize,
}
impl LocalIdentityVerifier {
    pub fn new(
        directories: Vec<DirectoryWitness>,
        executables: Vec<ExecutableBinding>,
        max_bytes: usize,
    ) -> Result<Self> {
        if max_bytes == 0
            || max_bytes > i32::MAX as usize
            || directories.is_empty()
            || executables.is_empty()
        {
            return Err("explicit identity approvals and representable bounds required".into());
        }
        let mut approved_directories = BTreeMap::new();
        for directory in directories {
            if approved_directories
                .insert(directory.binding.path.clone(), directory)
                .is_some()
            {
                return Err("duplicate approved directory".into());
            }
        }
        let mut approved_executables = BTreeMap::new();
        for executable in executables {
            if approved_executables
                .insert(executable.path.clone(), executable)
                .is_some()
            {
                return Err("duplicate approved executable".into());
            }
        }
        Ok(Self {
            directories: approved_directories,
            executables: approved_executables,
            max_bytes,
        })
    }
}
impl HostIdentityVerifier for LocalIdentityVerifier {
    fn verify(&self, launch: LaunchBinding) -> PortFuture<'_, ()> {
        Box::pin(async move {
            launch.validate()?;
            let directory = self
                .directories
                .get(&launch.directory.path)
                .ok_or("unapproved working directory")?
                .clone();
            let approved = self
                .executables
                .get(&launch.executable.path)
                .ok_or("unapproved executable")?
                .clone();
            if approved != launch.executable {
                return Err("executable/version approval changed".into());
            }
            let max_bytes = self.max_bytes;
            tokio::task::spawn_blocking(move || {
                directory.verify(&launch.directory)?;
                let current = capture_executable(&approved.path, &approved.version, max_bytes)?;
                if current != approved {
                    return Err("configured executable identity changed".into());
                }
                Ok(())
            })
            .await
            .map_err(|_| "host identity worker failed")?
        })
    }
}
