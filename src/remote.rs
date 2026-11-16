//! Remote control for the running app.
//!
//! The app exposes a small HTTP/JSON server. Every frame the debug overlay
//! publishes a snapshot of egui's accessibility tree; remote clients can read
//! that tree, invoke widget actions on it, and ask the renderer to write the
//! current frame to a PNG file.
//!
//! The server listens on `127.0.0.1:27182` by default. Set
//! `VOLANIK_REMOTE_ADDR` to listen elsewhere, e.g. `0.0.0.0:27182`.

mod http;
mod tree;

pub use tree::{NodeQuery, UiNode, UiTree};

use std::{
    net::{TcpListener, ToSocketAddrs},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use egui::accesskit;
use winit::event_loop::EventLoopProxy;

pub const DEFAULT_ADDR: &str = "127.0.0.1:27182";
/// How long an HTTP request waits for the UI thread to handle a widget action.
pub const UI_REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// How long an HTTP request waits for a frame to be rendered and written.
pub const EXPORT_REPLY_TIMEOUT: Duration = Duration::from_secs(30);

/// A cheap, cloneable handle to the remote-control server.
#[derive(Clone)]
pub struct Remote {
    shared: Arc<Shared>,
    ui_rx: Arc<Mutex<Receiver<UiRequest>>>,
    export_rx: Arc<Mutex<Receiver<ExportRequest>>>,
}

pub(crate) struct Shared {
    pub(crate) state: Mutex<RemoteState>,
    pub(crate) ready: Condvar,
    pub(crate) ui_tx: Sender<UiRequest>,
    pub(crate) export_tx: Sender<ExportRequest>,
    pub(crate) proxy: Option<EventLoopProxy>,
    pub(crate) started: Instant,
}

#[derive(Default)]
pub(crate) struct RemoteState {
    pub(crate) tree: Option<Arc<UiTree>>,
    /// The first remote confirmation (`GET /health`) happened.
    pub(crate) confirmed: bool,
    /// The app is in on-demand remote mode. F7 clears this.
    pub(crate) active: bool,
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

        let (ui_tx, ui_rx) = mpsc::channel();
        let (export_tx, export_rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(RemoteState::default()),
            ready: Condvar::new(),
            ui_tx,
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
            ui_rx: Arc::new(Mutex::new(ui_rx)),
            export_rx: Arc::new(Mutex::new(export_rx)),
        })
    }

    /// A handle with no server attached, used when binding fails.
    pub fn disabled() -> Self {
        let (ui_tx, ui_rx) = mpsc::channel();
        let (export_tx, export_rx) = mpsc::channel();
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(RemoteState::default()),
                ready: Condvar::new(),
                ui_tx,
                export_tx,
                proxy: None,
                started: Instant::now(),
            }),
            ui_rx: Arc::new(Mutex::new(ui_rx)),
            export_rx: Arc::new(Mutex::new(export_rx)),
        }
    }

    /// Publish the tree snapshot for the current frame.
    pub fn set_tree(&self, tree: UiTree) {
        {
            let mut state = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            state.tree = Some(Arc::new(tree));
        }
        self.shared.ready.notify_all();
    }

    /// Take all queued UI actions, rejecting ones that waited too long.
    pub fn take_ui_requests(&self) -> Vec<UiRequest> {
        let mut rx = self.ui_rx.lock().unwrap_or_else(|error| error.into_inner());
        take_requests(&mut rx, UiRequest::is_expired, UiRequest::expire)
    }

    /// Take all queued frame-export requests, rejecting ones that waited too long.
    pub fn take_export_requests(&self) -> Vec<ExportRequest> {
        let mut rx = self
            .export_rx
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        take_requests(&mut rx, ExportRequest::is_expired, ExportRequest::expire)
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

fn take_requests<T>(
    rx: &mut Receiver<T>,
    is_expired: impl Fn(&T) -> bool,
    expire: impl Fn(T),
) -> Vec<T> {
    let mut out = Vec::new();
    while let Ok(request) = rx.try_recv() {
        if is_expired(&request) {
            expire(request);
        } else {
            out.push(request);
        }
    }
    out
}

impl Shared {
    pub(crate) fn wake(&self) {
        if let Some(proxy) = &self.proxy {
            proxy.wake_up();
        }
    }

    pub(crate) fn enqueue_ui(&self, request: UiRequest) -> Result<(), String> {
        self.ui_tx
            .send(request)
            .map_err(|_| "remote control is shutting down".to_owned())?;
        self.wake();
        Ok(())
    }

    pub(crate) fn enqueue_export(&self, request: ExportRequest) -> Result<(), String> {
        self.export_tx
            .send(request)
            .map_err(|_| "remote control is shutting down".to_owned())?;
        self.wake();
        Ok(())
    }

    pub(crate) fn wait_tree(&self, timeout: Duration) -> Option<Arc<UiTree>> {
        let state = self.shared_state();
        let (state, _) = self
            .ready
            .wait_timeout_while(state, timeout, |state| state.tree.is_none())
            .unwrap_or_else(|error| error.into_inner());
        state.tree.clone()
    }

    pub(crate) fn tree(&self) -> Option<Arc<UiTree>> {
        self.shared_state().tree.clone()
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

/// Actions that can be requested from a remote client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAction {
    Click,
    Focus,
    Blur,
    SetValue,
    Increment,
    Decrement,
    /// Show the debug overlay.
    Show,
    /// Hide the debug overlay.
    Hide,
    /// Toggle the visibility of the debug overlay.
    Toggle,
}

impl UiAction {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "click" => Self::Click,
            "focus" => Self::Focus,
            "blur" => Self::Blur,
            "set_value" | "setValue" | "set" => Self::SetValue,
            "increment" | "inc" => Self::Increment,
            "decrement" | "dec" => Self::Decrement,
            "show" | "show_overlay" => Self::Show,
            "hide" | "hide_overlay" => Self::Hide,
            "toggle" | "toggle_overlay" => Self::Toggle,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Focus => "focus",
            Self::Blur => "blur",
            Self::SetValue => "set_value",
            Self::Increment => "increment",
            Self::Decrement => "decrement",
            Self::Show => "show",
            Self::Hide => "hide",
            Self::Toggle => "toggle",
        }
    }

    pub fn accesskit(self) -> Option<accesskit::Action> {
        Some(match self {
            Self::Click => accesskit::Action::Click,
            Self::Focus => accesskit::Action::Focus,
            Self::Blur => accesskit::Action::Blur,
            Self::SetValue => accesskit::Action::SetValue,
            Self::Increment => accesskit::Action::Increment,
            Self::Decrement => accesskit::Action::Decrement,
            Self::Show | Self::Hide | Self::Toggle => return None,
        })
    }

    /// The capability advertised by a node that can handle this action.
    pub fn capability(self) -> Option<&'static str> {
        Some(match self {
            Self::Click => "click",
            Self::Focus => "focus",
            // egui does not advertise or consume a Blur action; it is handled
            // directly through egui's focus memory instead.
            Self::Blur => return None,
            Self::SetValue => "set_value",
            Self::Increment => "increment",
            Self::Decrement => "decrement",
            Self::Show | Self::Hide | Self::Toggle => return None,
        })
    }

    pub fn is_visibility(self) -> bool {
        matches!(self, Self::Show | Self::Hide | Self::Toggle)
    }
}

/// A value sent with [`UiAction::SetValue`].
#[derive(Debug, Clone)]
pub enum UiValue {
    Number(f64),
    Text(String),
}

/// A queued widget action, plus the channel used to answer the HTTP request.
pub struct UiRequest {
    pub action: UiAction,
    pub target: Option<u64>,
    pub value: Option<UiValue>,
    pub(crate) created: Instant,
    reply: Option<Sender<Result<UiReply, String>>>,
}

#[derive(Debug, Clone)]
pub struct UiReply {
    pub frame: u64,
    pub node: Option<UiNode>,
}

impl UiRequest {
    pub(crate) fn new(
        action: UiAction,
        target: Option<u64>,
        value: Option<UiValue>,
        reply: Sender<Result<UiReply, String>>,
    ) -> Self {
        Self {
            action,
            target,
            value,
            created: Instant::now(),
            reply: Some(reply),
        }
    }

    pub fn target(&self) -> Option<u64> {
        self.target
    }

    /// Convert this request into an egui/accesskit action request.
    pub fn to_event(&self) -> Option<accesskit::ActionRequest> {
        let action = self.action.accesskit()?;
        let target_node = self.target?;
        let data = match (action, &self.value) {
            (accesskit::Action::SetValue, Some(UiValue::Number(value))) => {
                Some(accesskit::ActionData::NumericValue(*value))
            }
            (accesskit::Action::SetValue, Some(UiValue::Text(value))) => {
                Some(accesskit::ActionData::Value(Box::from(value.as_str())))
            }
            _ => None,
        };

        Some(accesskit::ActionRequest {
            action,
            target_tree: accesskit::TreeId::ROOT,
            target_node: accesskit::NodeId(target_node),
            data,
        })
    }

    pub fn respond(self, frame: u64, node: Option<UiNode>) {
        if let Some(reply) = self.reply {
            let _ = reply.send(Ok(UiReply { frame, node }));
        }
    }

    pub fn fail(self, message: impl Into<String>) {
        if let Some(reply) = self.reply {
            let _ = reply.send(Err(message.into()));
        }
    }

    fn is_expired(&self) -> bool {
        self.created.elapsed() > UI_REPLY_TIMEOUT
    }

    fn expire(self) {
        self.fail("request expired before the UI could handle it");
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

    fn is_expired(&self) -> bool {
        self.created.elapsed() > UI_REPLY_TIMEOUT
    }

    fn expire(self) {
        self.fail("request expired before a frame could be exported");
    }
}
