mod psu;
mod service;

use crate::device_service::v1::device_service_server::DeviceServiceServer;
use crate::service::PsuService;
use anyhow::Result;
use log::{LevelFilter, error, info};
use std::str::FromStr;
use systemd_journal_logger::{JournalLog, connected_to_journal};
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio_util::sync::CancellationToken;
use tonic::codegen::tokio_stream::wrappers::UnixListenerStream;
use tonic::transport::Server;

pub const SERVICE_ID: &str = env!("CARGO_PKG_NAME");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const ENV_CC_LOG: &str = "CC_LOG";

pub mod models {
    pub mod v1 {
        tonic::include_proto!("coolercontrol.models.v1");
    }
}
pub mod device_service {
    pub mod v1 {
        tonic::include_proto!("coolercontrol.device_service.v1");
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let run_token = setup_termination_signals();
    setup_logging()?;
    info!("Starting {SERVICE_ID} v{VERSION}");

    let context = rusb::Context::new()?;
    let psus = psu::Psu::discover_all(&context);

    if psus.is_empty() {
        error!("No Corsair iSeries PSU devices found (vendor=0x1b1c, product=0x1c11)");
        return Err(anyhow::anyhow!("No PSU devices found"));
    }

    info!("Found {} PSU(s). Initializing...", psus.len());

    for psu in &psus {
        psu.setup_dongle();
    }

    let service = PsuService::new(psus.clone());

    let uds_path = format!("/tmp/{SERVICE_ID}.sock");
    cleanup_uds(&uds_path).await;
    let uds = match UnixListener::bind(&uds_path) {
        Ok(listener) => listener,
        Err(err) => {
            error!(
                "Failed to bind to socket: {uds_path}. If using privileged access, \
                 make sure the service is running as root."
            );
            return Err(err.into());
        }
    };
    let uds_stream = UnixListenerStream::new(uds);
    let (health_reporter, health_service) = tonic_health::server::health_reporter();
    health_reporter
        .set_serving::<DeviceServiceServer<PsuService>>()
        .await;

    // Release PSUs on shutdown
    let psus_for_release = psus;
    let shutdown_token = run_token.clone();
    tokio::spawn(async move {
        shutdown_token.cancelled().await;
        for psu in psus_for_release {
            psu.release();
        }
        info!("Released all PSU devices");
    });

    Server::builder()
        .add_service(DeviceServiceServer::new(service))
        .add_service(health_service)
        .serve_with_incoming_shutdown(uds_stream, run_token.cancelled())
        .await?;

    cleanup_uds(&uds_path).await;

    Ok(())
}

fn setup_logging() -> Result<()> {
    let log_level = std::env::var(ENV_CC_LOG).unwrap_or_else(|_| "info".to_string());
    let filter = LevelFilter::from_str(&log_level).unwrap_or(LevelFilter::Info);
    if connected_to_journal() {
        if let Ok(logger) = JournalLog::new() {
            let _ = logger.install();
        }
    } else {
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(log_level))
            .format_target(false)
            .init();
    }
    log::set_max_level(filter);
    Ok(())
}

fn setup_termination_signals() -> CancellationToken {
    let run_token = CancellationToken::new();

    tokio::spawn({
        let run_token = run_token.clone();
        async move {
            let mut term = signal(SignalKind::terminate()).unwrap();
            let mut interrupt = signal(SignalKind::interrupt()).unwrap();
            tokio::select! {
                _ = term.recv() => {
                    info!("Received SIGTERM");
                }
                _ = interrupt.recv() => {
                    info!("Received SIGINT");
                }
            }
            run_token.cancel();
        }
    });

    run_token
}

async fn cleanup_uds(uds_path: &str) {
    let _ = tokio::fs::remove_file(uds_path).await;
}