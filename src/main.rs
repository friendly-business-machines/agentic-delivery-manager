use agentic_delivery_manager::load_factory;
use std::{ffi::OsString, path::PathBuf, process::ExitCode};

const USAGE: &str = "Usage: adm factory validate [--project <directory>]\n\nValidate a repository-defined factory without starting delivery.";
fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.iter().any(|s| s == "--help" || s == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.as_slice() == [OsString::from("--version")] {
        println!("adm {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let project = match args.as_slice() {
        [a, b] if a == "factory" && b == "validate" => PathBuf::from("."),
        [a, b, c, path]
            if a == "factory" && b == "validate" && c == "--project" && !path.is_empty() =>
        {
            PathBuf::from(path)
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match load_factory(&project) {
        Ok(factory) => match factory.fingerprint() {
            Ok(fingerprint) => {
                println!(
                    "Factory {:?} is valid ({} agents, {} workflows, {} selected skills).\nFingerprint: {fingerprint}",
                    factory.name,
                    factory.agents.len(),
                    factory.workflows.len(),
                    factory.skills.len()
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("adm: cannot fingerprint factory: {error}");
                ExitCode::FAILURE
            }
        },
        Err(errors) => {
            eprintln!("{errors}");
            ExitCode::FAILURE
        }
    }
}
