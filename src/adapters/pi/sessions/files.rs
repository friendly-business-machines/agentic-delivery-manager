//! Descriptor-relative Unix backend; no symlink following, repair or execution.
use super::*;
use crate::adapters::pi::profile::managed_settings;
use rustix::fs::{self, Dir, FileType, Mode, OFlags};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Write},
    os::fd::{AsFd, OwnedFd},
    time::UNIX_EPOCH,
};
fn io(_: impl std::fmt::Display) -> String {
    "private Pi session filesystem I/O failed".into()
}
fn flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}
fn identity(file: &File) -> Result<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().map_err(io)?;
    Ok(FileIdentity {
        device: m.dev(),
        inode: m.ino(),
        birth_nanos: m
            .created()
            .map_err(|_| "filesystem has no Pi session birth-time identity proof")?
            .duration_since(UNIX_EPOCH)
            .map_err(io)?
            .as_nanos(),
    })
}
struct Directory {
    fd: OwnedFd,
    path: PathBuf,
    id: FileIdentity,
}
impl Directory {
    fn from(fd: OwnedFd, path: PathBuf) -> Result<Self> {
        let stat = fs::fstat(&fd).map_err(io)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::Directory || stat.st_mode & 0o077 != 0
        {
            return Err("Pi session directory must be private (0700)".into());
        }
        let id = identity(&File::from(fd.as_fd().try_clone_to_owned().map_err(io)?))?;
        Ok(Self { fd, path, id })
    }
    fn open(path: &Path) -> Result<Self> {
        let meta = std::fs::symlink_metadata(path).map_err(io)?;
        if !meta.is_dir() || std::fs::canonicalize(path).map_err(io)? != path {
            return Err("Pi session directory is not a canonical real directory".into());
        }
        let mut fd = fs::open("/", flags(), Mode::empty()).map_err(io)?;
        for part in path.components() {
            if let std::path::Component::Normal(name) = part {
                fd = fs::openat(fd, name, flags(), Mode::empty()).map_err(io)?;
            }
        }
        Self::from(fd, path.to_owned())
    }
    fn child(&self, name: &str) -> Result<Self> {
        Self::from(
            fs::openat(&self.fd, name, flags(), Mode::empty()).map_err(io)?,
            self.path.join(name),
        )
    }
    fn create(&self, name: &str) -> Result<Self> {
        fs::mkdirat(&self.fd, name, Mode::RUSR | Mode::WUSR | Mode::XUSR).map_err(io)?;
        fs::fsync(&self.fd).map_err(io)?;
        self.child(name)
    }
    fn verify_path(&self) -> Result<()> {
        if Directory::open(&self.path)?.id != self.id {
            return Err("owned Pi session directory was replaced".into());
        }
        Ok(())
    }
    fn inventory(&self, expected: &[&str]) -> Result<()> {
        let mut seen = BTreeSet::new();
        for entry in Dir::read_from(&self.fd).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name().to_str().map_err(io)?;
            if name == "." || name == ".." {
                continue;
            }
            if !expected.contains(&name) || !seen.insert(name.to_owned()) {
                return Err("unexpected owned Pi session resource".into());
            }
        }
        if seen.len() != expected.len() {
            return Err("incomplete owned Pi session resources".into());
        }
        Ok(())
    }
    fn file(&self, name: &str) -> Result<File> {
        let fd = fs::openat(
            &self.fd,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(io)?;
        let s = fs::fstat(&fd).map_err(io)?;
        if FileType::from_raw_mode(s.st_mode) != FileType::RegularFile
            || s.st_nlink != 1
            || s.st_mode & 0o177 != 0
        {
            return Err(
                "Pi session resource must be private, non-executable and single-link".into(),
            );
        }
        Ok(File::from(fd))
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let fd = fs::openat(
            &self.fd,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(io)?;
        let mut file = File::from(fd);
        file.write_all(bytes).map_err(io)?;
        file.sync_all().map_err(io)?;
        fs::fsync(&self.fd).map_err(io)
    }
    fn replace_private(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let expected = identity(&self.file(name)?)?;
        let fd = fs::openat(
            &self.fd,
            name,
            OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(io)?;
        let mut file = File::from(fd);
        let stat = file.metadata().map_err(io)?;
        use std::os::unix::fs::MetadataExt;
        if identity(&file)? != expected
            || !stat.is_file()
            || stat.nlink() != 1
            || stat.mode() & 0o177 != 0
        {
            return Err("private credential file identity changed".into());
        }
        file.set_len(0).map_err(io)?;
        file.write_all(bytes).map_err(io)?;
        file.sync_all().map_err(io)?;
        self.verify_path()
    }
    fn json(&self, name: &str, expected: &serde_json::Value) -> Result<()> {
        let mut data = Vec::new();
        self.file(name)?
            .take(64 * 1024 + 1)
            .read_to_end(&mut data)
            .map_err(io)?;
        if data.len() > 64 * 1024 {
            return Err("Pi session metadata exceeds bound".into());
        }
        let value: serde_json::Value =
            run_store::decode(&data).map_err(|_| "invalid private Pi session metadata")?;
        if &value != expected {
            return Err("owned Pi session configuration/manifest changed".into());
        }
        Ok(())
    }
}
pub(super) fn create(plan: &SessionPlan, launch: &LaunchBinding) -> Result<SessionWitness> {
    let owner = run_store::encode(plan)?;
    let mut header = run_store::encode(&plan.header(launch))?;
    header.push(b'\n');
    if owner.len() > 64 * 1024 || header.len() > 64 * 1024 {
        return Err("Pi session metadata exceeds bound before materialization".into());
    }
    let parent = plan.root.parent().ok_or("missing Pi session root")?;
    let run = Directory::open(parent.parent().ok_or("missing owned run root")?)?;
    match fs::mkdirat(
        &run.fd,
        SESSION_DIRECTORY,
        Mode::RUSR | Mode::WUSR | Mode::XUSR,
    ) {
        Ok(()) => fs::fsync(&run.fd).map_err(io)?,
        Err(rustix::io::Errno::EXIST) => {}
        Err(error) => return Err(io(error)),
    }
    let parent = run.child(SESSION_DIRECTORY)?;
    let name = plan
        .root
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid owned Pi session name")?;
    // EXCL directory creation: even an apparently valid orphan is not repaired or
    // adopted when its ready witness was never committed.
    let root = parent.create(name)?;
    let agent = root.create("agent")?;
    let home = root.create("home")?;
    home.create("config")?;
    let sessions = root.create("sessions")?;
    root.write("owner.json", &owner)?;
    agent.write("settings.json", &run_store::encode(&managed_settings())?)?;
    agent.write("auth.json", b"{}")?;
    if let Some(models) = super::super::profile::managed_models(launch) {
        agent.write("models.json", &run_store::encode(&models)?)?;
        agent.write("models-store.json", b"{}")?;
    }
    sessions.write("session.jsonl", &header)?;
    let witness = SessionWitness {
        root: root.id.clone(),
        agent: agent.id.clone(),
        home: home.id.clone(),
        sessions: sessions.id.clone(),
        file: identity(&sessions.file("session.jsonl")?)?,
    };
    run.verify_path()?;
    parent.verify_path()?;
    verify(plan, launch, &witness, None, &HistoryLimits::default())?;
    Ok(witness)
}
pub(super) fn verify(
    plan: &SessionPlan,
    launch: &LaunchBinding,
    witness: &SessionWitness,
    baseline: Option<&HistorySeal>,
    limits: &HistoryLimits,
) -> Result<HistorySeal> {
    verify_with_input(plan, launch, witness, baseline, limits, None)
}
pub(super) fn verify_with_input(
    plan: &SessionPlan,
    launch: &LaunchBinding,
    witness: &SessionWitness,
    baseline: Option<&HistorySeal>,
    limits: &HistoryLimits,
    input: Option<&crate::adapters::inputs::NativeInput>,
) -> Result<HistorySeal> {
    limits.validate()?;
    let root = Directory::open(&plan.root)?;
    let agent = root.child("agent")?;
    let home = root.child("home")?;
    let sessions = root.child("sessions")?;
    if root.id != witness.root
        || agent.id != witness.agent
        || home.id != witness.home
        || sessions.id != witness.sessions
    {
        return Err("owned Pi session directory identity changed".into());
    }
    root.inventory(&["owner.json", "agent", "home", "sessions"])?;
    // Pinned Pi initializes an EMPTY catalog store even in offline mode.
    // Recognize only that inert native artifact; populated/escaped caches remain
    // forbidden and can never supply models, endpoints or authority.
    let catalog = match fs::statat(
        &agent.fd,
        "models-store.json",
        fs::AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(_) => true,
        Err(rustix::io::Errno::NOENT) => false,
        Err(error) => return Err(io(error)),
    };
    let mut expected = vec!["settings.json", "auth.json"];
    if let Some(models) = super::super::profile::managed_models(launch) {
        expected.push("models.json");
        agent.json("models.json", &models)?;
    }
    if catalog {
        expected.push("models-store.json");
        agent.json("models-store.json", &serde_json::json!({}))?;
    }
    agent.inventory(&expected)?;
    home.inventory(&["config"])?;
    home.child("config")?.inventory(&[])?;
    sessions.inventory(&["session.jsonl"])?;
    root.json("owner.json", &serde_json::to_value(plan).map_err(io)?)?;
    agent.json("settings.json", &managed_settings())?;
    if launch.profile == super::super::profile::OAUTH_LOW_PROFILE {
        let mut bytes = Vec::new();
        agent
            .file("auth.json")?
            .take(128 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(io)?;
        super::super::oauth::validate_native(&bytes)?;
    } else {
        agent.json("auth.json", &serde_json::json!({}))?;
    }
    let file = sessions.file("session.jsonl")?;
    if identity(&file)? != witness.file {
        return Err("owned Pi session file was copied or replaced".into());
    }
    let seal = history(file, plan, launch, baseline, limits, input)?;
    root.verify_path()?;
    agent.verify_path()?;
    home.verify_path()?;
    sessions.verify_path()?;
    if identity(&sessions.file("session.jsonl")?)? != witness.file {
        return Err("Pi session file replaced during inspection".into());
    }
    Ok(seal)
}
pub(super) fn install_access(
    record: &OperationRecord,
    lease: super::super::oauth::AccessLease,
) -> Result<()> {
    if record.launch.profile != super::super::profile::OAUTH_LOW_PROFILE {
        return Err("subscription auth requires its explicit low profile".into());
    }
    let session = record
        .pi_session
        .as_ref()
        .ok_or("subscription auth lacks owned session")?;
    let witness = session
        .witness
        .as_ref()
        .ok_or("subscription auth lacks ready witness")?;
    verify(
        &session.plan,
        &record.launch,
        witness,
        record.history_baseline(),
        &HistoryLimits::default(),
    )?;
    lease.fresh()?;
    let root = Directory::open(&session.plan.root)?;
    let agent = root.child("agent")?;
    if agent.id != witness.agent {
        return Err("subscription auth directory changed".into());
    }
    agent.replace_private("auth.json", &lease.native()?)?;
    root.verify_path()
}
pub(super) fn scrub_access(record: &OperationRecord) -> Result<()> {
    let session = record
        .pi_session
        .as_ref()
        .ok_or("subscription cleanup lacks owned session")?;
    let witness = session
        .witness
        .as_ref()
        .ok_or("subscription cleanup lacks ready witness")?;
    let root = Directory::open(&session.plan.root)?;
    let agent = root.child("agent")?;
    if root.id != witness.root || agent.id != witness.agent {
        return Err("subscription cleanup directory changed".into());
    }
    agent.replace_private("auth.json", b"{}")
}
fn digest(hasher: Sha256) -> Result<Sha256Digest> {
    Sha256Digest::try_from(
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>(),
    )
}
fn history(
    mut file: File,
    plan: &SessionPlan,
    launch: &LaunchBinding,
    baseline: Option<&HistorySeal>,
    limits: &HistoryLimits,
    input: Option<&crate::adapters::inputs::NativeInput>,
) -> Result<HistorySeal> {
    let before = file.metadata().map_err(io)?;
    if before.len() > limits.bytes as u64 {
        return Err("Pi session history byte bound exceeded".into());
    }
    let mut full = Sha256::new();
    let mut prefix = Sha256::new();
    let mut bytes = 0u64;
    let mut line = Vec::new();
    let mut ids = BTreeMap::<String, (Option<String>, bool)>::new();
    let mut matched = None;
    let mut id_bytes = 0usize;
    let mut entries = 0u64;
    let mut leaf = None;
    let mut header = false;
    let mut chunk = [0; 8192];
    loop {
        let n = file.read(&mut chunk).map_err(io)?;
        if n == 0 {
            break;
        }
        let old_bytes = bytes;
        bytes = bytes
            .checked_add(n as u64)
            .ok_or("Pi history size overflow")?;
        if bytes > limits.bytes as u64 {
            return Err("Pi session history byte bound exceeded".into());
        }
        full.update(&chunk[..n]);
        if let Some(base) = baseline {
            let take = base.bytes.saturating_sub(old_bytes).min(n as u64) as usize;
            prefix.update(&chunk[..take]);
        }
        for byte in &chunk[..n] {
            if *byte != b'\n' {
                if line.len() >= limits.record_bytes {
                    return Err("Pi history record exceeds bound".into());
                }
                line.push(*byte);
                continue;
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let value: serde_json::Value = run_store::decode(&line)
                .map_err(|_| "invalid/duplicate-key Pi session history record")?;
            line.clear();
            if !header {
                if value != plan.header(launch) {
                    return Err("Pi session header version/identity/cwd changed".into());
                }
                header = true;
                continue;
            }
            entries += 1;
            if entries > limits.entries as u64 {
                return Err("Pi session history entry bound exceeded".into());
            }
            let kind = value
                .get("type")
                .and_then(serde_json::Value::as_str)
                .ok_or("Pi history entry lacks type")?;
            if ![
                "message",
                "model_change",
                "thinking_level_change",
                "usage",
                "compaction",
                "context_edit",
                "branch_summary",
                "custom",
                "custom_message",
                "label",
                "session_info",
            ]
            .contains(&kind)
            {
                return Err("unsupported Pi session history entry type".into());
            }
            let id = value
                .get("id")
                .and_then(serde_json::Value::as_str)
                .filter(|id| !id.is_empty() && id.len() <= 1024 && !id.contains('\0'))
                .ok_or("invalid Pi history entry identity")?;
            let parent = value
                .get("parentId")
                .ok_or("Pi history entry lacks parent")?;
            if !parent.is_null() && !parent.as_str().is_some_and(|p| ids.contains_key(p)) {
                return Err("Pi history parent is missing or forward referenced".into());
            }
            if !value
                .get("timestamp")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|time| !time.is_empty() && time.len() <= 128)
            {
                return Err("invalid Pi history entry timestamp".into());
            }
            let parent = parent.as_str().map(str::to_owned);
            let user = kind == "message"
                && value
                    .get("message")
                    .and_then(|message| message.get("role"))
                    .and_then(serde_json::Value::as_str)
                    == Some("user");
            if user && let Some(input) = input {
                let content = &value["message"]["content"];
                let text = if let Some(text) = content.as_str() {
                    Some(text.to_owned())
                } else {
                    content.as_array().and_then(|parts| {
                        parts
                            .iter()
                            .map(|part| {
                                if part.get("type").and_then(serde_json::Value::as_str)
                                    == Some("text")
                                {
                                    part.get("text").and_then(serde_json::Value::as_str)
                                } else {
                                    None
                                }
                            })
                            .collect::<Option<Vec<_>>>()
                            .map(|parts| parts.concat())
                    })
                };
                if let Some(text) = text {
                    let mut frame = run_store::encode(
                        &serde_json::json!({"id":input.reference,"type":"prompt","message":text,"streamingBehavior":"followUp"}),
                    )?;
                    frame.push(b'\n');
                    if Sha256Digest::bytes(&frame) == input.payload
                        && matched.replace(id.to_owned()).is_some()
                    {
                        return Err("duplicate retained Pi input anchor".into());
                    }
                }
            }
            id_bytes = id_bytes
                .checked_add(id.len() + parent.as_ref().map_or(0, String::len))
                .ok_or("Pi history identity size overflow")?;
            if id_bytes > limits.id_bytes || ids.insert(id.to_owned(), (parent, user)).is_some() {
                return Err("Pi history identity bound/uniqueness violated".into());
            }
            leaf = Some(id.to_owned());
        }
    }
    let after = file.metadata().map_err(io)?;
    if !header
        || !line.is_empty()
        || before.len() != bytes
        || after.len() != bytes
        || before.modified().map_err(io)? != after.modified().map_err(io)?
    {
        return Err("Pi history empty, truncated or changed during inspection".into());
    }
    if let Some(base) = baseline {
        let digest = digest(prefix)?;
        if bytes < base.bytes || digest != base.digest {
            return Err("previously sealed Pi session history was changed".into());
        }
    }
    if input.is_some() {
        let matched = matched.ok_or("original Pi input is not retained in owned history")?;
        let mut cursor = leaf.as_ref();
        let mut found = false;
        while let Some(id) = cursor {
            if *id == matched {
                found = true;
                break;
            }
            let (parent, user) = ids.get(id).ok_or("Pi retained branch is incomplete")?;
            if *user {
                return Err("unattributed user input follows original Pi input".into());
            }
            cursor = parent.as_ref();
        }
        if !found {
            return Err("original Pi input is outside the restored branch".into());
        }
    }
    Ok(HistorySeal {
        bytes,
        digest: digest(full)?,
        entries,
        leaf,
    })
}
