use std::{path::PathBuf, process::ExitCode};

use clap::{Parser, Subcommand};
use serde_json::json;

mod build;
mod check;
mod compare;
mod new;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(
    name = "kyorux-plugin",
    version,
    about = "Create, build, check and compare WebAssembly plugins for Kyorux"
)]
struct Cli {
    #[command(subcommand)]
    command: Operation,
}

#[derive(Subcommand)]
enum Operation {
    /// Compare Lua and WebAssembly plugins using Docker and recorded requests.
    Compare(compare::Args),
    /// Create a plugin project in a new directory.
    New {
        name: String,
        /// Generate Config from GET /schemas/plugins/<name>.
        #[arg(long)]
        from_schema: Option<PathBuf>,
        /// Use a local SDK checkout instead of the release tag.
        #[arg(long)]
        sdk_path: Option<PathBuf>,
    },
    /// Build and check the plugin in this directory.
    Build {
        /// Require an up-to-date Cargo.lock.
        #[arg(long)]
        locked: bool,
    },
    /// Check a component against the gateway contract and default limits.
    Check {
        file: PathBuf,
        /// Print a machine-readable report.
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    let command = Cli::parse().command;
    let json = matches!(command, Operation::Check { json: true, .. });
    let result = match command {
        Operation::New {
            name,
            from_schema,
            sdk_path,
        } => new::create(&name, from_schema.as_deref(), sdk_path.as_deref()),
        Operation::Compare(args) => return compare::run(args),
        Operation::Build { locked } => build::build(locked),
        Operation::Check { file, json } => check::file(&file, json),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if json {
                println!("{}", json!({"ok":false, "error":error.to_string()}));
            } else {
                eprintln!("error: {error}");
            }
            ExitCode::FAILURE
        }
    }
}
