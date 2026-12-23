//! `suyori-operator` binary entrypoint.
//!
//! Supports two subcommands:
//! - `suyori-operator crds`: prints all five `suyori.io/v1alpha1` Kubernetes CRD YAML manifests
//!   to stdout for offline inspection or GitOps installation.
//! - `suyori-operator run [--namespace <ns>]`: connects to Kubernetes using in-cluster config or
//!   kubeconfig and runs the Server-Side Apply controller loop with graceful shutdown.

#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use std::{net::SocketAddr, sync::Arc};
use suyori_operator::{OperatorError, monitoring, render_crds_yaml, supervise};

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
        /// Watch only this namespace, defaulting to the client namespace.
        #[arg(long, env = "SUYORI_OPERATOR_NAMESPACE")]
        namespace: Option<String>,
        /// Management listener for health, readiness and metrics.
        #[arg(long, env = "SUYORI_OPERATOR_LISTEN", default_value = "0.0.0.0:8081")]
        listen: SocketAddr,
        /// Pod name used as a prefix for the per-process election identity.
        #[arg(long, env = "SUYORI_OPERATOR_POD", default_value = "operator")]
        pod: String,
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
        Command::Run {
            namespace,
            listen,
            pod,
        } => {
            init_tracing();
            match run_operator(namespace.as_deref(), listen, &pod).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    tracing::error!(kind=?std::mem::discriminant(&err),"operator startup or runtime error");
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

async fn run_operator(
    namespace: Option<&str>,
    listen: SocketAddr,
    pod: &str,
) -> Result<(), OperatorError> {
    let client = kube::Client::try_default().await?;
    let namespace = namespace
        .unwrap_or_else(|| client.default_namespace())
        .to_owned();
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .map_err(|_| OperatorError::Runtime)?;
    let monitor = Arc::new(monitoring::Monitor::default());
    let server = axum::serve(listener, monitoring::router(monitor.clone()));
    tracing::info!(namespace, %listen, "starting Suyori operator");
    tokio::select! {
        _=server=>Err(OperatorError::Runtime),
        result=supervise(client,&namespace,pod,monitor,wait_for_shutdown_signal())=>result
    }
}

fn init_tracing() {
    // Do not enable HTTP body, authentication, or kube client traces.
    let filter = tracing_subscriber::EnvFilter::new("off,suyori_operator=info");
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
