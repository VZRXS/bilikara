// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Two measuring points. Socket counts writes below TLS. Wire counts the
//! payload actually accepted above TLS, independently of application read-ahead.
use crate::now_us;
use crate::server::Peer;
use std::future::Future;
use std::io;
use std::os::fd::AsRawFd;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::Sleep;

pub(super) struct Socket {
    inner: TcpStream,
    peer: Peer,
}

impl Socket {
    pub fn new(inner: TcpStream, peer: Peer) -> Self {
        Self { inner, peer }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        let mut log = self.peer.log.lock().unwrap();
        let row = &mut log.connections[self.peer.id - 1];
        // Linux UAPI struct tcp_info (linux/tcp.h). libc's struct can end
        // before the extended counters. Accept only a sufficiently long reply.
        let mut info = [0u64; 27];
        let mut size = std::mem::size_of_val(&info) as libc::socklen_t;
        // SAFETY: the live socket is borrowed. size bounds the output buffer.
        let rc = unsafe {
            libc::getsockopt(
                self.inner.as_raw_fd(),
                libc::IPPROTO_TCP,
                libc::TCP_INFO,
                info.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if rc == 0 && size >= 216 {
            row.tcp_sent = Some(info[200 / 8]);
            row.tcp_retrans = Some(info[208 / 8]);
        }
        if row.reset
            && let Err(e) = socket2::SockRef::from(&self.inner).set_linger(Some(Duration::ZERO))
        {
            row.reset = false;
            row.error = Some(format!("linger: {e}"));
        }
    }
}

impl AsyncRead for Socket {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Socket {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let n = ready!(Pin::new(&mut self.inner).poll_write(cx, buf))?;
        self.peer.log.lock().unwrap().connections[self.peer.id - 1].wire_bytes += n as u64;
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

// Only our own output passes here. h1 always has Content-Length. h2's
// SendStream emits unpadded DATA frames. Never inspect generated data for
// delimiters. Header bytes can be split across arbitrary short writes.
struct Framing {
    h2: bool,
    header: [u8; 9],
    used: usize,
    left: u64,
    stream: u32,
    data: bool,
}

impl Framing {
    fn header_end(&self, bytes: &[u8]) -> (usize, usize) {
        let mut matched = self.used;
        for (i, &b) in bytes.iter().enumerate() {
            matched = if b == b"\r\n\r\n"[matched] {
                matched + 1
            } else {
                usize::from(b == b'\r')
            };
            if matched == 4 {
                return (i + 1, matched);
            }
        }
        (bytes.len(), matched)
    }

    fn limit(&self, bytes: &[u8]) -> usize {
        if self.left > 0 {
            return self.left.min(bytes.len() as u64) as usize;
        }
        if self.h2 {
            bytes.len().min(9 - self.used)
        } else {
            self.header_end(bytes).0
        }
    }

    fn advance(&mut self, bytes: &[u8], peer: &Peer) {
        if self.left > 0 {
            self.left -= bytes.len() as u64;
        } else if self.h2 {
            self.header[self.used..self.used + bytes.len()].copy_from_slice(bytes);
            self.used += bytes.len();
            if self.used == 9 {
                let h = self.header;
                self.left = u32::from_be_bytes([0, h[0], h[1], h[2]]) as u64;
                self.data = h[3] == 0;
                self.stream = u32::from_be_bytes([h[5], h[6], h[7], h[8]]) & 0x7fff_ffff;
                self.used = 0;
            }
        } else {
            self.used = self.header_end(bytes).1;
            if self.used == 4 {
                self.used = 0;
                self.stream += 1;
                self.data = true;
                self.left = peer.log.lock().unwrap().length(peer.id, self.stream);
            }
        }
    }
}

struct Bucket {
    updated: Instant,
    tokens: f64,
    capacity: f64,
    slow: bool,
    stalled: bool,
    sent: u64,
    sleep: Option<Pin<Box<Sleep>>>,
}

impl Bucket {
    fn allowance(
        &mut self,
        peer: &Peer,
        cx: &mut Context<'_>,
        mut n: usize,
    ) -> Poll<io::Result<usize>> {
        if let Some(sleep) = &mut self.sleep {
            ready!(sleep.as_mut().poll(cx));
            self.sleep = None;
        }
        let c = &peer.config;
        // One outage for the whole resource, including connections opened mid-pause.
        if let Some(percent) = c.pause_percent {
            let mut log = peer.log.lock().unwrap();
            let target = c.total * percent / 100;
            if log.unique_bytes < target {
                n = n.min((target - log.unique_bytes) as usize);
            } else {
                let now = now_us();
                let until = *log.pause_us.get_or_insert(now) + c.stall_ms * 1000;
                let bytes = log.unique_bytes;
                log.pause_bytes.get_or_insert(bytes);
                if now < until {
                    log.connections[peer.id - 1].stalled = true;
                    return self.wait(cx, Duration::from_micros(until - now));
                }
            }
        }
        let start = peer.fault_start.load(std::sync::atomic::Ordering::Acquire);
        if peer.selected || start != u64::MAX {
            let offset = if peer.selected { 0 } else { start };
            let remaining = |point: u64| point.saturating_sub(offset + self.sent);
            if let Some(reset) = c.reset_after {
                if remaining(reset) == 0 {
                    peer.log.lock().unwrap().connections[peer.id - 1].reset = true;
                    return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()));
                }
                n = remaining(reset).min(n as u64) as usize;
            }
            if !self.stalled
                && let Some(stall) = c.stall_after
            {
                if remaining(stall) == 0 {
                    peer.log.lock().unwrap().connections[peer.id - 1].stalled = true;
                    if c.stall_ms == 0 {
                        return Poll::Pending;
                    }
                    self.stalled = true;
                    return self.wait(cx, Duration::from_millis(c.stall_ms));
                }
                n = remaining(stall).min(n as u64) as usize;
            }
            if c.slow_bps > 0 && !self.slow {
                let by_time = c
                    .slow_after_ms
                    .is_some_and(|ms| (now_us() - peer.accepted) / 1000 >= ms);
                let by_bytes = c.slow_after_bytes.is_some_and(|b| remaining(b) == 0);
                if by_time
                    || by_bytes
                    || (c.slow_after_bytes.is_none() && c.slow_after_ms.is_none())
                {
                    peer.log.lock().unwrap().connections[peer.id - 1].slow = true;
                    self.slow = true;
                    self.tokens = 0.0;
                    self.updated = Instant::now();
                } else if let Some(b) = c.slow_after_bytes {
                    n = remaining(b).min(n as u64) as usize;
                }
            }
        }
        let rate = if self.slow { c.slow_bps } else { c.rate_bps };
        if rate > 0 {
            let now = Instant::now();
            self.tokens =
                (self.tokens + (now - self.updated).as_secs_f64() * rate as f64).min(self.capacity);
            self.updated = now;
            // Wait for at most ~10 ms worth, instead of scheduling a timer per byte.
            let batch = (rate / 100).max(1).min(n as u64).min(self.capacity as u64) as f64;
            if self.tokens < batch {
                let delay = Duration::from_secs_f64((batch - self.tokens) / rate as f64);
                return self.wait(cx, delay);
            }
            n = n.min(self.tokens as usize);
        }
        Poll::Ready(Ok(n))
    }

    fn wait(&mut self, cx: &mut Context<'_>, delay: Duration) -> Poll<io::Result<usize>> {
        let mut timer = Box::pin(tokio::time::sleep(delay));
        if timer.as_mut().poll(cx).is_ready() {
            cx.waker().wake_by_ref();
        }
        self.sleep = Some(timer);
        Poll::Pending
    }
}

pub(super) struct Wire<T> {
    inner: T,
    peer: Peer,
    frames: Framing,
    bucket: Bucket,
}

impl<T> Wire<T> {
    pub fn new(inner: T, peer: Peer, h2: bool) -> Self {
        let burst = peer.config.burst;
        let capacity = if burst == 0 { 65536.0 } else { burst as f64 };
        Self {
            inner,
            peer,
            frames: Framing {
                h2,
                header: [0; 9],
                used: 0,
                left: 0,
                stream: 0,
                data: false,
            },
            bucket: Bucket {
                updated: Instant::now(),
                tokens: capacity,
                capacity,
                slow: false,
                stalled: false,
                sent: 0,
                sleep: None,
            },
        }
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Wire<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Wire<T> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if bytes.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let mut limit = this.frames.limit(bytes);
        let payload = this.frames.left != 0 && this.frames.data;
        if payload {
            match this.bucket.allowance(&this.peer, cx, limit) {
                Poll::Ready(n) => limit = n?,
                Poll::Pending => {
                    ready!(Pin::new(&mut this.inner).poll_flush(cx))?;
                    return Poll::Pending;
                }
            }
        }
        let n = ready!(Pin::new(&mut this.inner).poll_write(cx, &bytes[..limit]))?;
        if payload && n > 0 {
            this.bucket.sent += n as u64;
            this.bucket.tokens = (this.bucket.tokens - n as f64).max(0.0);
            this.peer.log.lock().unwrap().sent(
                this.peer.id,
                this.frames.stream,
                n as u64,
                this.peer.config.total,
            );
        }
        this.frames.advance(&bytes[..n], &this.peer);
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
