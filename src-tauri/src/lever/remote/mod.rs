//! The lever control plane's LOCAL event path.
//!
//! This module is the desktop side of lever's control plane (ADR 0012's push
//! channel carries control sessions, not settings). It has TWO halves, and they
//! are deliberately separate:
//!
//! * [`RemoteEventFrame`] — one frame of the remote event stream, the wire shape
//!   lever's control stream carries.
//! * [`RemoteEventBus`] — a tokio `broadcast` channel of those frames, so a
//!   later controller bridge can SUBSCRIBE without blocking the event path.
//! * [`TeeEventSink`] — an [`EventSink`] decorator that forwards every event to
//!   the inner sink (the Tauri emitter) AND to the bus, non-blocking.
//!
//! # WHY A TEE AND NOT A REPLACE
//!
//! The session router emits every `RpcEvent` through one [`EventSink`]. Replacing
//! that sink with a bus-only sink would silence the webview — every session
//! update the UI renders would stop arriving. The tee keeps the existing path
//! byte-identical and adds the bus as a SECOND destination, so the control plane
//! observes what the UI already sees without changing a single render path.
//!
//! # WHY NON-BLOCKING
//!
//! [`EventSink::emit`] is `&self` and synchronous, and it sits on the session
//! router's hot path. A bus send that could block (a full channel, a slow
//! subscriber) would stall every session event in the app. tokio's `broadcast`
//! send is non-blocking by construction — it never waits for a receiver — so the
//! tee's bus half can never slow the UI down. A subscriber that is too slow simply
//! misses frames (`broadcast::error::RecvError::Lagged`), which is the correct
//! behaviour for a observability channel: it is a best-effort tap, not a queue.
//!
//! # THE LOCAL-ONLY RULE
//!
//! Everything in here is LOCAL to this process. No frame is ever sent to lever
//! from this module — the control routes that WOULD send live in
//! [`crate::lever::client::control`], and they are gated behind
//! `LeverSettings::control_enabled`. A frame that arrives here from the bus is
//! this device's own event, echoed back to a local subscriber; it is not a remote
//! echo and it never leaves the process.

pub mod events;

pub use events::{RemoteEventBus, RemoteEventFrame, TeeEventSink};
