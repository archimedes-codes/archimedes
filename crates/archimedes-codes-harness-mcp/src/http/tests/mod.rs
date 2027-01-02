mod response_shape;
mod retry_and_bytes;
mod round_trip;
mod scripted;
mod session_and_auth;
pub(crate) mod support;
mod timeout_and_cancel;
mod transport;

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

/// Poll a call future exactly once and prove it has reached a controlled
/// pending state before the test cancels or releases it.
pub(crate) fn assert_poll_pending<F>(future: &mut Pin<Box<F>>)
where
    F: Future,
{
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    assert!(
        matches!(future.as_mut().poll(&mut cx), Poll::Pending),
        "the call must be pending before cancellation or release"
    );
}
