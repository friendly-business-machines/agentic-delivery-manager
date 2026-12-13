use super::*;
use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags};
use std::{
    fs::File,
    io::{Read, Write},
    os::fd::{AsFd, OwnedFd},
};
pub(super) struct Anchor {
    fd: OwnedFd,
    device: u64,
    inode: u64,
}
fn io(error: impl std::fmt::Display) -> String {
    format!("private frozen-resource I/O failed: {error}")
}
fn directory_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}
fn identity(fd: impl AsFd) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let file = File::from(fd.as_fd().try_clone_to_owned().map_err(io)?);
    let metadata = file.metadata().map_err(io)?;
    Ok((metadata.dev(), metadata.ino()))
}
fn private_directory(fd: impl AsFd) -> Result<()> {
    let stat = fs::fstat(fd).map_err(io)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory || stat.st_mode & 0o077 != 0 {
        return Err("resource directory is not private (0700 required)".into());
    }
    Ok(())
}
fn child(parent: impl AsFd, name: &str) -> Result<OwnedFd> {
    let fd = fs::openat(parent, name, directory_flags(), Mode::empty()).map_err(io)?;
    private_directory(&fd)?;
    Ok(fd)
}
fn create_child(parent: impl AsFd, name: &str) -> Result<OwnedFd> {
    match fs::mkdirat(&parent, name, Mode::RUSR | Mode::WUSR | Mode::XUSR) {
        Ok(()) => {
            fs::fsync(&parent).map_err(io)?;
        }
        Err(rustix::io::Errno::EXIST) => {}
        Err(error) => return Err(io(error)),
    }
    child(parent, name)
}
fn open_anchor(path: &Path) -> Result<(PathBuf, Anchor)> {
    use std::os::unix::fs::MetadataExt;
    let before = std::fs::symlink_metadata(path).map_err(io)?;
    if !before.is_dir() || before.mode() & 0o077 != 0 {
        return Err("resource anchor must be a real private directory".into());
    }
    let canonical = std::fs::canonicalize(path).map_err(io)?;
    if canonical.to_str().is_none() {
        return Err("canonical resource root is not UTF-8".into());
    }
    let mut fd = fs::open("/", directory_flags(), Mode::empty()).map_err(io)?;
    for part in canonical.components() {
        if let std::path::Component::Normal(name) = part {
            fd = fs::openat(&fd, name, directory_flags(), Mode::empty()).map_err(io)?;
        }
    }
    private_directory(&fd)?;
    let (device, inode) = identity(&fd)?;
    if device != before.dev() || inode != before.ino() {
        return Err("resource anchor identity changed".into());
    }
    Ok((canonical, Anchor { fd, device, inode }))
}
impl Anchor {
    pub(super) fn verify_path(&self, path: &Path) -> Result<()> {
        let (canonical, current) = open_anchor(path)?;
        if canonical != path || current.device != self.device || current.inode != self.inode {
            return Err("materialized resource directory was replaced".into());
        }
        Ok(())
    }
}
fn open_file(parent: impl AsFd, name: &str) -> Result<File> {
    let fd = fs::openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map_err(io)?;
    let stat = fs::fstat(&fd).map_err(io)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
        || stat.st_nlink != 1
        || stat.st_mode & 0o177 != 0
    {
        return Err("resource must be a private non-executable regular file with one link".into());
    }
    Ok(File::from(fd))
}
fn write_file(parent: impl AsFd, name: &str, bytes: &[u8]) -> Result<()> {
    let fd = fs::openat(
        &parent,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )
    .map_err(io)?;
    let mut file = File::from(fd);
    file.write_all(bytes).map_err(io)?;
    file.sync_all().map_err(io)?;
    fs::fsync(parent).map_err(io)
}
fn compare_file(parent: impl AsFd, name: &str, expected: &[u8]) -> Result<()> {
    let mut file = open_file(parent, name)?;
    let mut offset = 0usize;
    let mut buffer = [0u8; 8192];
    loop {
        let read = file.read(&mut buffer).map_err(io)?;
        if read == 0 {
            break;
        }
        let end = offset
            .checked_add(read)
            .ok_or("resource byte offset overflow")?;
        if expected.get(offset..end) != Some(&buffer[..read]) {
            return Err("materialized frozen resource bytes changed".into());
        }
        offset = end;
    }
    if offset != expected.len() {
        return Err("materialized frozen resource was truncated".into());
    }
    Ok(())
}
fn nested_parent(root: impl AsFd, parts: &[String], create: bool) -> Result<OwnedFd> {
    let mut fd = fs::openat(root, ".", directory_flags(), Mode::empty()).map_err(io)?;
    for part in parts {
        fd = if create {
            create_child(&fd, part)?
        } else {
            child(&fd, part)?
        };
    }
    Ok(fd)
}
fn expected_tree(
    skills: &BTreeMap<String, Arc<Skill>>,
    manifest: &Manifest,
) -> BTreeMap<String, bool> {
    let mut expected = BTreeMap::from([("manifest.json".into(), false)]);
    for (name, skill) in skills {
        let digest = manifest.bundles[name].as_str();
        expected.insert(digest.into(), true);
        for path in skill.files.keys() {
            let parts: Vec<_> = path.split('/').collect();
            for depth in 1..parts.len() {
                expected.insert(format!("{digest}/{}", parts[..depth].join("/")), true);
            }
            expected.insert(format!("{digest}/{path}"), false);
        }
    }
    expected
}
fn inventory(
    root: impl AsFd,
    prefix: &str,
    expected: &BTreeMap<String, bool>,
    seen: &mut usize,
) -> Result<()> {
    let directory = Dir::read_from(&root).map_err(io)?;
    for entry in directory {
        let entry = entry.map_err(io)?;
        let name = entry
            .file_name()
            .to_str()
            .map_err(|_| "unrepresentable existing resource path")?;
        if name == "." || name == ".." {
            continue;
        }
        *seen = seen.checked_add(1).ok_or("resource inventory overflow")?;
        if *seen > expected.len() {
            return Err("unexpected materialized resource entries".into());
        }
        let path = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        let is_directory = *expected
            .get(&path)
            .ok_or("unexpected materialized resource path")?;
        let stat = fs::statat(&root, name, AtFlags::SYMLINK_NOFOLLOW).map_err(io)?;
        if is_directory {
            if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
                return Err("materialized directory was replaced by non-directory".into());
            }
            let fd = child(&root, name)?;
            inventory(fd, &path, expected, seen)?;
        } else if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err("materialized file is a symlink or special file".into());
        }
    }
    Ok(())
}
pub(super) fn verify(
    anchor: &Anchor,
    skills: &BTreeMap<String, Arc<Skill>>,
    manifest: &Manifest,
    limits: &MaterializationLimits,
) -> Result<()> {
    private_directory(&anchor.fd)?;
    let mut bytes = Vec::new();
    open_file(&anchor.fd, "manifest.json")?
        .take(limits.manifest_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() > limits.manifest_bytes {
        return Err("existing resource manifest exceeds bound".into());
    }
    let found: Manifest = crate::run_store::decode(&bytes)?;
    if &found != manifest {
        return Err("existing resources do not match frozen selection/host/digest".into());
    }
    let expected = expected_tree(skills, manifest);
    if expected.len() != manifest.entries {
        return Err("resource entry accounting mismatch".into());
    }
    let mut seen = 0usize;
    inventory(&anchor.fd, "", &expected, &mut seen)?;
    if seen != expected.len() {
        return Err("materialized resource inventory is incomplete".into());
    }
    for (name, skill) in skills {
        let bundle = child(&anchor.fd, manifest.bundles[name].as_str())?;
        for (path, expected) in &skill.files {
            let parts = resource_path(path, manifest.host, limits)?;
            let parent = nested_parent(&bundle, &parts[..parts.len() - 1], false)?;
            compare_file(parent, parts.last().unwrap(), expected)?;
        }
    }
    Ok(())
}
pub(super) fn prepare(
    root: &Path,
    skills: &BTreeMap<String, Arc<Skill>>,
    manifest: &Manifest,
    limits: &MaterializationLimits,
    encoded: &[u8],
) -> Result<(PathBuf, Anchor)> {
    let (canonical, run) = open_anchor(root)?;
    let prefix = canonical
        .to_str()
        .unwrap()
        .len()
        .checked_add(RESOURCE_DIRECTORY.len() + 66)
        .ok_or("resource path size overflow")?;
    if skills
        .values()
        .flat_map(|skill| skill.files.keys())
        .any(|path| {
            prefix
                .checked_add(path.len())
                .is_none_or(|len| len > limits.path_bytes)
        })
    {
        return Err("canonical materialized path bound exceeded".into());
    }
    let created = match fs::mkdirat(
        &run.fd,
        RESOURCE_DIRECTORY,
        Mode::RUSR | Mode::WUSR | Mode::XUSR,
    ) {
        Ok(()) => {
            fs::fsync(&run.fd).map_err(io)?;
            true
        }
        Err(rustix::io::Errno::EXIST) => false,
        Err(error) => return Err(io(error)),
    };
    let fd = child(&run.fd, RESOURCE_DIRECTORY)?;
    let (device, inode) = identity(&fd)?;
    let anchor = Anchor { fd, device, inode };
    let path = canonical.join(RESOURCE_DIRECTORY);
    if !created {
        verify(&anchor, skills, manifest, limits)?;
        anchor.verify_path(&path)?;
        return Ok((path, anchor));
    }
    for (name, skill) in skills {
        let bundle = create_child(&anchor.fd, manifest.bundles[name].as_str())?;
        for (path, bytes) in &skill.files {
            let parts = resource_path(path, manifest.host, limits)?;
            let parent = nested_parent(&bundle, &parts[..parts.len() - 1], true)?;
            write_file(parent, parts.last().unwrap(), bytes)?;
        }
        fs::fsync(&bundle).map_err(io)?;
    }
    write_file(&anchor.fd, "manifest.json", encoded)?;
    fs::fsync(&anchor.fd).map_err(io)?;
    run.verify_path(&canonical)?;
    anchor.verify_path(&path)?;
    Ok((path, anchor))
}
