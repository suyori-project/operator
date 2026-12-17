//! `suyori-operator` binary entrypoint.
//!
//! Supports two subcommands:
//! - `suyori-operator crds`: prints all four `suyori.io/v1alpha1` Kubernetes CRD YAML manifests
//!   to stdout for offline inspection or GitOps installation.
//! - `suyori-operator run [--namespace <ns>]`: connects to Kubernetes using in-cluster config or
//!   kubeconfig and runs the Server-Side Apply controller loop with graceful shutdown.

#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use suyori_operator::{OperatorError, render_crds_yaml, run_controller};

#[derive(Debug, Parser)]
#[command(
    name = "suyori-operator",
    version,
    about = "Declarative Kubernetes operator for Suyori deployments"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print all generated `suyori.io/v1alpha1` Kubernetes CRD YAML manifests to stdout.
    Crds,
    /// Connect to Kubernetes and run the Suyori operator controller loop.
    Run {
        /// Restrict watches to a single namespace (defaults to all namespaces).
        #[arg(long, env = "SUYORI_OPERATOR_NAMESPACE")]
        namespace: Option<String>,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Command::Crds => match run_crds() {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                let _ = writeln!(io::stderr(), "error: {err}");
                ExitCode::FAILURE
            }
        },
        Command::Run { namespace } => {
            init_tracing();
            match run_operator(namespace.as_deref()).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    tracing::error!(error = %err, "suyori-operator exited with error");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

fn run_crds() -> Result<(), OperatorError> {
    let yaml = render_crds_yaml()?;
    let mut stdout = io::stdout().lock();
    if let Err(err) = stdout.write_all(yaml.as_bytes()) {
        return Err(OperatorError::InvalidInstance(format!(
            "failed writing CRD manifests to stdout: {err}"
        )));
    }
    Ok(())
}

async fn run_operator(namespace: Option<&str>) -> Result<(), OperatorError> {
    let client = kube::Client::try_default().await?;
    tracing::info!(
        namespace = namespace.unwrap_or("*"),
        "starting suyori-operator controller loop"
    );
    run_controller(client, namespace, wait_for_shutdown_signal()).await;
    tracing::info!("suyori-operator stopped cleanly");
    Ok(())
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .json()
        .init();
}

async fn wait_for_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
