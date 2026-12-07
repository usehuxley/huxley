//! Running as a Windows service (§6.10.4.1): `huxley-agent core --service`
//! as `HuxleyAgentCore` (`LocalSystem`), `huxley-agent net --service` as
//! `HuxleyAgentNet` (its own virtual account, `NT SERVICE\HuxleyAgentNet`).
//! The service entry ignores the raw argument pointers Windows passes, so
//! no `unsafe` code is needed: everything it needs is set beforehand.

use std::ffi::OsString;
use std::sync::OnceLock;
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_dispatcher;

/// What the service runs, set before the dispatcher starts.
type Body = Box<dyn Fn(CancellationToken) -> anyhow::Result<()> + Send + Sync>;

static SERVICE: OnceLock<(String, Body)> = OnceLock::new();

/// Runs `body` as the service `name` until Windows stops it.
pub fn run(name: &str, body: Body) -> anyhow::Result<()> {
    SERVICE
        .set((name.to_owned(), body))
        .map_err(|_| anyhow::anyhow!("the service was already started"))?;
    service_dispatcher::start(name, service_entry)?;
    Ok(())
}

extern "system" fn service_entry(_argc: u32, _argv: *mut *mut u16) {
    if let Err(e) = service_main() {
        tracing::error!(error = %e, "the service failed");
    }
}

fn status(state: ServiceState, exit: u32) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running {
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
        } else {
            ServiceControlAccept::empty()
        },
        exit_code: ServiceExitCode::Win32(exit),
        checkpoint: 0,
        wait_hint: Duration::from_secs(10),
        process_id: None,
    }
}

fn service_main() -> anyhow::Result<()> {
    let (name, body) = SERVICE
        .get()
        .ok_or_else(|| anyhow::anyhow!("no service body"))?;
    let stop = CancellationToken::new();
    let on_stop = stop.clone();
    let handle =
        service_control_handler::register(OsString::from(name), move |control| match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                on_stop.cancel();
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        })?;
    handle.set_service_status(status(ServiceState::Running, 0))?;
    let result = body(stop);
    let exit = u32::from(result.is_err());
    handle.set_service_status(status(ServiceState::Stopped, exit))?;
    result
}
