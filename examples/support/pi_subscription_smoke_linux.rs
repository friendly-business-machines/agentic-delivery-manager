//! Explicit opt-in deployment experiment, NOT an ADM frontend/default scope.
//! One logical/model admission per invocation; no fallback/retry or repository mount.
#[path = "docker_smoke_scope.rs"]
mod docker_scope;
#[path = "../explicit_live_preparation.rs"]
#[allow(dead_code)]
mod recipe;
use agentic_delivery_manager::{
    adapters::{
        authority::AuthorityProfile,
        contracts::*,
        environment::*,
        host::*,
        journal::*,
        pi::{driver::*, oauth::FileAccessProvider, profile::*},
        preflight::*,
        profiles::AdapterRegistry,
        scope::*,
    },
    load_factory,
    run_store::RunStore,
    runner::{
        fakes::{FakeContexts, ManualClock},
        records::*,
        *,
    },
};
use docker_scope::DockerScope;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
struct Environment;
impl EnvironmentProvider for Environment {
    fn resolve(&self, reference: String) -> ports::PortFuture<'_, SecretEnvironment> {
        Box::pin(async move {
            if reference != "subscription-smoke-env" {
                return Err("unknown smoke environment".into());
            }
            SecretEnvironment::new(BTreeMap::from([(
                "PATH".into(),
                "/usr/local/bin:/usr/bin:/bin".into(),
            )]))
        })
    }
}
fn argument(key: &str) -> Result<String> {
    std::env::args()
        .collect::<Vec<_>>()
        .windows(2)
        .find(|pair| pair[0] == key)
        .map(|pair| pair[1].clone())
        .ok_or_else(|| format!("explicit smoke argument {key} required"))
}
fn put(root: &std::path::Path, name: &str, text: &str) -> Result<()> {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|_| "private smoke setup failed")?;
    std::fs::write(path, text).map_err(|_| "private smoke setup failed".into())
}
#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
pub async fn run() -> Result<()> {
    if std::env::args().any(|arg| arg == "--export-approved-access-lease") {
        use std::io::Write;
        let source =
            PathBuf::from(std::env::var_os("HOME").ok_or("approved login home unavailable")?)
                .join(".pi/agent/auth.json");
        let provider = FileAccessProvider::new("existing-openai-subscription".into(), source)?;
        let values = provider
            .resolve("existing-openai-subscription".into(), "openai-codex".into())
            .await?
            .into_values();
        let lease: serde_json::Value =
            serde_json::from_str(&values[agentic_delivery_manager::adapters::pi::oauth::CARRIER])
                .map_err(|_| "private lease encoding failed")?;
        let mut file = tempfile::Builder::new()
            .prefix("adm-access-lease-")
            .tempfile()
            .map_err(|_| "private lease file unavailable")?;
        file.write_all(
            &serde_json::to_vec(&serde_json::json!({"openai-codex":lease}))
                .map_err(|_| "private lease encoding failed")?,
        )
        .map_err(|_| "private lease write failed")?;
        file.as_file()
            .sync_all()
            .map_err(|_| "private lease sync failed")?;
        let (_, path) = file.keep().map_err(|_| "private lease retention failed")?;
        println!("{}", path.display());
        return Ok(());
    }
    if !std::env::args().any(|arg| arg == "--authorize-openai-subscription-smoke") {
        println!(
            "Inert: requires explicit --authorize-openai-subscription-smoke; see docs/pi-profile-smoke.md"
        );
        return Ok(());
    }
    let cancel = std::env::args().any(|arg| arg == "--cancel");
    let root = tempfile::Builder::new()
        .prefix("adm-subscription-smoke-")
        .tempdir_in("/evidence/owned")
        .map_err(|_| "private smoke directory unavailable")?
        .keep();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))
        .map_err(|_| "private smoke permissions unavailable")?;
    println!("Private evidence directory: {}", root.display());
    let factory_dir = root.join("definition");
    put(
        &factory_dir,
        ".adm/project.toml",
        "schema_version = 1\nname = 'subscription-smoke'\n",
    )?;
    put(
        &factory_dir,
        ".adm/agents/probe.yaml",
        "id: probe\nharness: pi\ninstructions_file: ../prompts/probe.md\n",
    )?;
    put(
        &factory_dir,
        ".adm/prompts/probe.md",
        "This is a finite protocol smoke check. Do not perform repository work. Return exactly the supplied ADM outcome JSON envelope with outcome done and no other text.",
    )?;
    put(
        &factory_dir,
        ".adm/workflows/probe.py",
        "from adm import workflow, agent, terminal, route\nworkflow('probe','work',[agent('work','probe',['done']),terminal('done','Done','succeeded')],[route('work','done','done')])",
    )?;
    let factory = load_factory(&factory_dir).map_err(|_| "private smoke factory invalid")?;
    let header = FrozenRun::new(
        factory,
        "probe",
        RunId::new(format!(
            "subscription-{}",
            root.file_name()
                .ok_or("missing private run name")?
                .to_string_lossy()
        ))?,
        ProposalId::new("protocol-only")?,
        "isolated-smoke",
        "subscription",
    )?;
    let cwd = root.join("workspace");
    std::fs::create_dir(&cwd).map_err(|_| "private workspace unavailable")?;
    std::fs::set_permissions(&cwd, std::fs::Permissions::from_mode(0o700))
        .map_err(|_| "private workspace permissions unavailable")?;
    let store = RunStore::create(&root, header.clone()).await?;
    let local_release = store.closed();
    let journal = Arc::new(
        AdapterJournal::create(
            &root,
            &header.run,
            "isolated-smoke",
            "subscription",
            JournalLimits::default(),
        )
        .await?,
    );
    let directory = DirectoryWitness::capture(&cwd)?;
    let executable = capture_executable(
        std::path::Path::new("/usr/local/bin/pi"),
        NATIVE_VERSION,
        128 * 1024 * 1024,
    )?;
    let model = ModelBinding {
        provider: "openai-codex".into(),
        model: "gpt-6-luna".into(),
    };
    let scope = Arc::new(DockerScope::new(
        root.clone(),
        std::fs::read_to_string(argument("--container-id-file")?)
            .map_err(|_| "explicit container identity unavailable")?
            .trim()
            .to_owned(),
    )?);
    let authority = AuthorityProfile {
        version: 1,
        name: "operator-approved access-only low-thinking Docker smoke".into(),
        executables: [(executable.path.clone(), executable.content.clone())].into(),
        directories: [(
            directory.binding().path.clone(),
            directory.binding().identity.clone(),
        )]
        .into(),
        tools: Default::default(),
        models: [model.clone()].into(),
        anonymous_models: Default::default(),
        command_execution: false,
        credential_references: [("existing-openai-subscription".into(), "openai-codex".into())]
            .into(),
        environment_reference: "subscription-smoke-env".into(),
        environment_keys: ["PATH".into()].into(),
        credential_keys: [agentic_delivery_manager::adapters::pi::oauth::CARRIER.into()].into(),
        scope_profile: DockerScope::name(),
    };
    let launch = LaunchBinding {
        version: 1,
        project: header.project.clone(),
        environment: header.environment.clone(),
        factory_fingerprint: header.fingerprint.clone().try_into()?,
        directory: directory.binding().clone(),
        adapter: "pi".into(),
        profile: OAUTH_LOW_PROFILE.into(),
        executable: executable.clone(),
        model: Some(model),
        tools: Default::default(),
        authority: authority.reference()?,
        scope_profile: DockerScope::name(),
        credential_reference: Some("existing-openai-subscription".into()),
        environment_reference: authority.environment_reference.clone(),
    };
    let auth_source = PathBuf::from(argument("--credential-source")?);
    let environments = Arc::new(EnvironmentPreparation::new(
        vec![authority],
        Arc::new(Environment),
        Some(Arc::new(FileAccessProvider::new(
            "existing-openai-subscription".into(),
            auth_source,
        )?)),
        EnvironmentLimits::default(),
    )?);
    let retained: Arc<Mutex<Option<PiDriver>>> = Arc::new(Mutex::new(None));
    let capture = retained.clone();
    let prepared = recipe::prepare(
        &store,
        recipe::Inputs {
            journal: journal.clone(),
            configuration: LiveConfiguration {
                host: "linux".into(),
                launches: [("work".into(), launch)].into(),
                preparation_deadline: Duration::from_secs(30),
                max_records: 16,
            },
            environments,
            identities: Arc::new(LocalIdentityVerifier::new(
                vec![directory],
                vec![executable],
                128 * 1024 * 1024,
            )?),
            scope: scope.clone(),
            register: Box::new(move |context, journal, scope| {
                let driver = PiDriver::new(
                    journal,
                    scope,
                    context,
                    "linux".into(),
                    PiOptions {
                        operations: 1,
                        records: 16,
                        setup: Duration::from_secs(15),
                        poll: Duration::from_millis(100),
                        ..PiOptions::default()
                    },
                )?;
                let mut registry = AdapterRegistry::default();
                registry.register(
                    PiRpcProfile::oauth_low().adapter_profile()?,
                    Arc::new(driver.clone()),
                )?;
                *capture.lock().map_err(|_| "native owner unavailable")? = Some(driver);
                Ok(registry)
            }),
        },
    )
    .await?;
    let native = retained
        .lock()
        .map_err(|_| "native owner unavailable")?
        .take()
        .ok_or("native owner missing")?;
    let (handle, task) = Runner::spawn(
        store,
        Arc::new(prepared.port.clone()),
        Arc::new(FakeContexts::default()),
        Arc::new(ManualClock::default()),
        Options {
            max_in_flight: 1,
            cancellation_grace: Duration::from_secs(5),
            ..Options::default()
        },
    )?;
    let mut handle = handle;
    let outcome = tokio::time::timeout(Duration::from_secs(90), async {
        loop {
            let status = handle.status();
            if let Some(problem) = status.problem {
                return Err(problem);
            }
            if cancel && status.view.state.visits.values().any(|visit| visit.started) {
                return tokio::time::timeout(
                    Duration::from_secs(15),
                    handle.control(ports::Control::Pause),
                )
                .await
                .map_err(|_| "pause unconfirmed; remote cancellation is not assumed")?
                .map(|_| "paused");
            }
            if status.ready && matches!(status.view.state.phase, Phase::Completed { .. }) {
                return Ok("completed");
            }
            if matches!(
                status.view.state.phase,
                Phase::ReconciliationRequired | Phase::Paused
            ) {
                return Err("native/scope evidence requires reconciliation".into());
            }
            handle.changed().await?;
        }
    })
    .await
    .unwrap_or_else(|_| Err("bounded smoke deadline".into()));
    let observed = handle.status();
    // Never return early between controller failure and independent cleanup.
    let runner = tokio::time::timeout(Duration::from_secs(15), handle.shutdown()).await;
    let actor = tokio::time::timeout(Duration::from_secs(15), task).await;
    let service = prepared.owner.close().await;
    let driver = native.close().await;
    let docker = scope.cleanup().await;
    let released = tokio::time::timeout(Duration::from_secs(15), local_release.wait()).await;
    let snapshot = journal.snapshot().await?;
    let admissions = snapshot
        .operations
        .values()
        .filter(|record| record.initial_input.is_some())
        .count();
    if admissions > 1 {
        return Err("smoke exceeded its single original prompt bound".into());
    }
    let records=snapshot.operations.values().map(|record|serde_json::json!({"operation":record.binding.key().operation,"stage":record.stage,"native":record.native,"original_input":record.initial_input.as_ref().map(|input|serde_json::json!({"reference":input.reference,"payload":input.payload,"observed":input.observed,"state":input.state}))})).collect::<Vec<_>>();
    let report = serde_json::json!({"profile":OAUTH_LOW_PROFILE,"provider":"openai-codex","model":"gpt-6-luna","thinking":"low","max_output_tokens":512,"image":docker_scope::IMAGE,"cancel_requested":cancel,"result":outcome,"original_admissions":admissions,"controller_clean":matches!(runner,Ok(Ok(_))),"actor_clean":matches!(actor,Ok(Ok(Ok(())))),"service_clean":service.as_ref().is_ok_and(|report|report.uncertain.is_empty()),"driver_clean":driver.as_ref().is_ok_and(|keys|keys.is_empty()),"local_processes_stopped":docker.is_ok(),"policy_verified_before_prompt":admissions==1,"local_store_released":matches!(released,Ok(Ok(()))),"records":records,"deployment_certified":false,"observed_pause_reason":observed.view.state.pause_reason,"observed_uncertainty":observed.view.state.uncertain});
    put(
        &root,
        "report.json",
        &serde_json::to_string_pretty(&report).map_err(|_| "report encoding failed")?,
    )?;
    println!(
        "Smoke result: {}; original model admissions: {admissions}; contained processes stopped: {}",
        if outcome.is_ok() {
            "observed"
        } else {
            "inconclusive"
        },
        docker.is_ok()
    );
    drop(handle);
    drop(prepared.port);
    drop(prepared.workflow);
    drop(prepared.journal);
    drop(native);
    drop(retained);
    drop(scope);
    Arc::try_unwrap(journal)
        .ok()
        .ok_or("journal still owned; retain evidence")?
        .close()
        .await?;
    if docker.is_err() {
        return Err("contained process cleanup unconfirmed".into());
    }
    Ok(())
}
