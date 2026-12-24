//! TLS listener adapter for the existing axum Target router.
//!
//! The adapter owns only transport: it accepts TCP, completes a rustls
//! handshake, and yields the resulting TLS stream to axum. Routing, bearer
//! verification, SSE re-verification, R2 tracking, and graceful shutdown remain
//! in [`super::server`]. Handshake failures are connection-local and never become
//! an HTTP request or an authorization event.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::serve::Listener;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{timeout, Timeout};
use tokio_rustls::server::{Accept, TlsStream};
use tokio_rustls::TlsAcceptor;

/// Maximum time one unauthenticated peer may occupy a connection with a
/// partial TLS handshake.
pub const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// An axum listener that accepts TCP immediately and performs TLS during each
/// connection's own I/O. Doing the handshake in `accept` would let one stalled
/// peer block axum from accepting every later connection.
pub struct TlsListener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
}

impl TlsListener {
    /// Wrap an existing dual-stack TCP listener with a rustls acceptor.
    pub fn new(listener: TcpListener, config: Arc<rustls::ServerConfig>) -> Self {
        Self {
            listener,
            acceptor: TlsAcceptor::from(config),
        }
    }

    /// The underlying bound socket address.
    pub fn local_addr(&self) -> io::Result<std::net::SocketAddr> {
        self.listener.local_addr()
    }
}

impl Listener for TlsListener {
    type Io = TlsAcceptStream;
    type Addr = std::net::SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (stream, addr) = match self.listener.accept().await {
                Ok(accepted) => accepted,
                Err(error) if is_connection_error(&error) => continue,
                Err(error) => {
                    // Match axum's own TCP accept-error behavior: transient
                    // listener failures must not terminate the Target server.
                    eprintln!("TLS accept error: {error}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            return (TlsAcceptStream::new(stream, self.acceptor.clone()), addr);
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

type Handshake = Pin<Box<Timeout<Accept<TcpStream>>>>;

enum TlsState {
    Handshaking(Handshake),
    Established(Box<TlsStream<TcpStream>>),
    Failed,
}

/// One accepted connection. The handshake future is polled by hyper's read/write
/// calls, not by the listener's accept loop, so a silent TCP peer cannot stall
/// other connections. The timeout is per connection, including partial reads.
pub struct TlsAcceptStream {
    state: TlsState,
}

impl TlsAcceptStream {
    fn new(stream: TcpStream, acceptor: TlsAcceptor) -> Self {
        Self {
            state: TlsState::Handshaking(Box::pin(timeout(
                TLS_HANDSHAKE_TIMEOUT,
                acceptor.accept(stream),
            ))),
        }
    }

    fn poll_handshake(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if matches!(self.state, TlsState::Failed) {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "TLS handshake failed",
            )));
        }
        let result = {
            let TlsState::Handshaking(handshake) = &mut self.state else {
                return Poll::Ready(Ok(()));
            };
            handshake.as_mut().poll(cx)
        };
        match result {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(Ok(stream))) => {
                self.state = TlsState::Established(Box::new(stream));
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Ok(Err(error))) => {
                self.state = TlsState::Failed;
                Poll::Ready(Err(error))
            }
            Poll::Ready(Err(_)) => {
                self.state = TlsState::Failed;
                Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "TLS handshake timed out",
                )))
            }
        }
    }
}

impl AsyncRead for TlsAcceptStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        match this.poll_handshake(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Ready(Ok(())) => {
                let TlsState::Established(stream) = &mut this.state else {
                    unreachable!("handshake state transitioned to established")
                };
                Pin::new(stream).poll_read(cx, buf)
            }
        }
    }
}

impl AsyncWrite for TlsAcceptStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        match this.poll_handshake(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Ready(Ok(())) => {
                let TlsState::Established(stream) = &mut this.state else {
                    unreachable!("handshake state transitioned to established")
                };
                Pin::new(stream).poll_write(cx, buf)
            }
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        match this.poll_handshake(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Ready(Ok(())) => {
                let TlsState::Established(stream) = &mut this.state else {
                    unreachable!("handshake state transitioned to established")
                };
                Pin::new(stream).poll_write_vectored(cx, bufs)
            }
        }
    }

    fn is_write_vectored(&self) -> bool {
        match &self.state {
            TlsState::Established(stream) => stream.is_write_vectored(),
            TlsState::Handshaking(_) | TlsState::Failed => false,
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        match this.poll_handshake(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Ready(Ok(())) => {
                let TlsState::Established(stream) = &mut this.state else {
                    unreachable!("handshake state transitioned to established")
                };
                Pin::new(stream).poll_flush(cx)
            }
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        match this.poll_handshake(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Ready(Ok(())) => {
                let TlsState::Established(stream) = &mut this.state else {
                    unreachable!("handshake state transitioned to established")
                };
                Pin::new(stream).poll_shutdown(cx)
            }
        }
    }
}

fn is_connection_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    )
}
