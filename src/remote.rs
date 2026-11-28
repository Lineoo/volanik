//! Remote control for the running app.
//!
//! The app exposes a small HTTP/JSON server. Remote clients can ask the
//! renderer to write the current frame to a PNG file.
//!
//! The server listens on `127.0.0.1:27182` by default. Set
//! `VOLANIK_REMOTE_ADDR` to listen elsewhere, e.g. `0.0.0.0:27182`.

mod http;

use std::{
    net::{TcpListener, ToSocketAddrs},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use winit::event_loop::EventLoopProxy;

pub const DEFAULT_ADDR: &str = "127.0.0.1:27182";
/// How long an HTTP request waits for a frame to be rendered and written.
pub const EXPORT_REPLY_TIMEOUT: Duration = Duration::from_secs(30);

/// A cheap, cloneable handle to the remote-control server.
#[derive(Clone)]
pub struct Remote {
    shared: Arc<Shared>,
    export_rx: Arc<Mutex<Receiver<ExportRequest>>>,
}

pub(crate) struct Shared {
    pub(crate) state: Mutex<RemoteState>,
    pub(crate) export_tx: Sender<ExportRequest>,
    pub(crate) proxy: Option<EventLoopProxy>,
    pub(crate) started: Instant,
}

#[derive(Default)]
pub(crate) struct RemoteState {
    /// The first remote confirmation (`GET /health`) happened.
    confirmed: bool,
    /// The app is in on-demand remote mode. F7 clears this.
    active: bool,
}

impl Remote {
    /// Bind the HTTP server and start accepting connections.
    pub fn start(proxy: EventLoopProxy) -> std::io::Result<Self> {
        let configured = std::env::var("VOLANIK_REMOTE_ADDR")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_ADDR.to_owned());
        let address = configured
            .to_socket_addrs()
            .map_err(|error| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("invalid VOLANIK_REMOTE_ADDR {configured:?}: {error}"),
                )
            })?
            .next()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("VOLANIK_REMOTE_ADDR {configured:?} resolved to no address"),
                )
            })?;

        let listener = TcpListener::bind(address)?;
        let local_addr = listener.local_addr()?;

        let (export_tx, export_rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(RemoteState::default()),
            export_tx,
            proxy: Some(proxy),
            started: Instant::now(),
        });

        let server = Arc::clone(&shared);
        thread::Builder::new()
            .name("volanik-remote".to_owned())
            .spawn(move || http::serve(listener, server))?;

        log::info!("remote control listening on http://{local_addr}");

        Ok(Self {
            shared,
            export_rx: Arc::new(Mutex::new(export_rx)),
        })
    }

    /// A handle with no server attached, used when binding fails.
    pub fn disabled() -> Self {
        let (export_tx, export_rx) = mpsc::channel();
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(RemoteState::default()),
                export_tx,
                proxy: None,
                started: Instant::now(),
            }),
            export_rx: Arc::new(Mutex::new(export_rx)),
        }
    }

    /// Take all queued frame-export requests, rejecting ones that waited too long.
    pub fn take_export_requests(&self) -> Vec<ExportRequest> {
        let rx = self
            .export_rx
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut out = Vec::new();
        while let Ok(request) = rx.try_recv() {
            if request.created.elapsed() > EXPORT_REPLY_TIMEOUT {
                request.fail("request expired before a frame could be exported");
            } else {
                out.push(request);
            }
        }
        out
    }

    /// Is the app currently in on-demand remote mode?
    pub fn active(&self) -> bool {
        self.shared.shared_state().active
    }

    /// Leave remote mode (F7). The next remote request enters it again.
    pub fn deactivate(&self) {
        self.shared.shared_state().active = false;
    }
}

impl Shared {
    pub(crate) fn wake(&self) {
        if let Some(proxy) = &self.proxy {
            proxy.wake_up();
        }
    }

    pub(crate) fn enqueue_export(&self, request: ExportRequest) -> Result<(), String> {
        self.export_tx
            .send(request)
            .map_err(|_| "remote control is shutting down".to_owned())?;
        self.wake();
        Ok(())
    }

    /// First contact (`GET /health`): confirm remote control and turn on
    /// on-demand rendering.
    pub(crate) fn confirm(&self) {
        let mut state = self.shared_state();
        let changed = !state.confirmed || !state.active;
        state.confirmed = true;
        state.active = true;
        drop(state);
        if changed {
            self.wake();
        }
    }

    /// Every non-health remote request enters (or stays in) remote mode.
    pub(crate) fn ensure_active(&self) -> bool {
        let mut state = self.shared_state();
        if !state.confirmed {
            return false;
        }
        let changed = !state.active;
        state.active = true;
        drop(state);
        if changed {
            self.wake();
        }
        true
    }

    pub(crate) fn is_confirmed(&self) -> bool {
        self.shared_state().confirmed
    }

    pub(crate) fn is_active(&self) -> bool {
        self.shared_state().active
    }

    pub(crate) fn uptime(&self) -> Duration {
        self.started.elapsed()
    }

    fn shared_state(&self) -> std::sync::MutexGuard<'_, RemoteState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

/// A queued frame-export request.
pub struct ExportRequest {
    pub path: PathBuf,
    pub(crate) created: Instant,
    reply: Option<Sender<Result<ExportReply, String>>>,
}

#[derive(Debug, Clone)]
pub struct ExportReply {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

impl ExportRequest {
    pub(crate) fn new(path: PathBuf, reply: Sender<Result<ExportReply, String>>) -> Self {
        Self {
            path,
            created: Instant::now(),
            reply: Some(reply),
        }
    }

    pub fn succeed(self, width: u32, height: u32) {
        if let Some(reply) = self.reply {
            let _ = reply.send(Ok(ExportReply {
                path: self.path,
                width,
                height,
            }));
        }
    }

    pub fn fail(self, message: impl Into<String>) {
        if let Some(reply) = self.reply {
            let _ = reply.send(Err(message.into()));
        }
    }
}
