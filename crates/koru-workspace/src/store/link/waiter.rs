// SPDX-License-Identifier: MPL-2.0

//! Event-driven waiting on a sync socket and a cross-thread wake signal.
//!
//! Replaces the 5 ms read-timeout polling loop in [`super::thread`]: while a
//! workspace window is idle its `koru-store-sync` threads sleep in the OS
//! kernel at zero CPU and wake immediately when either a WebSocket frame
//! arrives from the Store or the UI thread queues an outbound command or
//! shutdown.

#[cfg(windows)]
mod imp {
    use std::os::windows::io::AsRawSocket;
    use std::sync::Arc;
    use std::time::Duration;

    use koru_api_client::Connection;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Networking::WinSock::{
        FD_CLOSE, FD_READ, SOCKET, WSAEVENT, WSAEnumNetworkEvents, WSAEventSelect, WSANETWORKEVENTS,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
    };

    struct EventHandle(HANDLE);

    // Win32 Event HANDLEs are thread-safe kernel objects; closing happens once
    // when the final Arc drops.
    unsafe impl Send for EventHandle {}
    unsafe impl Sync for EventHandle {}

    impl EventHandle {
        fn new_manual_reset() -> Option<Self> {
            let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if handle.is_null() {
                None
            } else {
                Some(Self(handle))
            }
        }

        fn raw(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for EventHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    #[derive(Clone)]
    pub struct WakeSignal {
        wake_event: Arc<EventHandle>,
    }

    impl WakeSignal {
        pub fn signal(&self) {
            unsafe {
                SetEvent(self.wake_event.raw());
            }
        }
    }

    pub struct SocketWaiter {
        sock_event: EventHandle,
        wake_event: Arc<EventHandle>,
    }

    impl SocketWaiter {
        pub fn new() -> Option<(Self, WakeSignal)> {
            let sock_event = EventHandle::new_manual_reset()?;
            let wake_event = Arc::new(EventHandle::new_manual_reset()?);
            let signal = WakeSignal {
                wake_event: Arc::clone(&wake_event),
            };
            Some((
                Self {
                    sock_event,
                    wake_event,
                },
                signal,
            ))
        }

        /// Associate the socket with `sock_event` for read/close notifications.
        /// `WSAEventSelect` automatically places the socket in non-blocking
        /// mode and signals `sock_event` immediately if bytes are already ready.
        pub fn attach(&mut self, conn: &mut Connection) -> bool {
            let Some(stream) = conn.tcp_stream() else {
                return false;
            };
            let sock = stream.as_raw_socket() as SOCKET;
            let rc = unsafe {
                WSAEventSelect(
                    sock,
                    self.sock_event.raw() as WSAEVENT,
                    (FD_READ | FD_CLOSE) as i32,
                )
            };
            rc == 0
        }

        /// Disassociate `WSAEventSelect` and restore blocking mode so outbound
        /// writes and polite Close handshakes never hit `WSAEINVAL`/`WouldBlock`.
        pub fn detach_for_write(&mut self, conn: &mut Connection) {
            if let Some(stream) = conn.tcp_stream() {
                let sock = stream.as_raw_socket() as SOCKET;
                unsafe {
                    WSAEventSelect(sock, 0 as WSAEVENT, 0);
                }
            }
            let _ = conn.set_nonblocking(false);
        }

        /// Clear the wake event before inspecting `stopping` and `commands`.
        /// Any `signal()` called after this will keep `wake_event` set so the
        /// subsequent `wait()` returns immediately without sleeping.
        pub fn clear_wake(&mut self) {
            unsafe {
                ResetEvent(self.wake_event.raw());
            }
        }

        /// Atomically reset `sock_event` before draining the socket to
        /// `WouldBlock`. Any byte arriving during or after the drain re-arms
        /// `sock_event`.
        pub fn before_socket_drain(&mut self, conn: &Connection) {
            if let Some(stream) = conn.tcp_stream() {
                let sock = stream.as_raw_socket() as SOCKET;
                let mut events: WSANETWORKEVENTS = unsafe { std::mem::zeroed() };
                unsafe {
                    WSAEnumNetworkEvents(sock, self.sock_event.raw() as WSAEVENT, &mut events);
                }
            }
        }

        pub fn wait(&mut self, conn: Option<&Connection>, timeout: Option<Duration>) {
            let ms = match timeout {
                Some(d) => u32::try_from(d.as_millis()).unwrap_or(u32::MAX - 1),
                None => INFINITE,
            };
            if conn.is_some() {
                let handles = [self.sock_event.raw(), self.wake_event.raw()];
                unsafe {
                    WaitForMultipleObjects(2, handles.as_ptr(), 0, ms);
                }
            } else {
                unsafe {
                    WaitForSingleObject(self.wake_event.raw(), ms);
                }
            }
        }
    }
}

#[cfg(unix)]
mod imp {
    use std::os::fd::{AsRawFd, RawFd};
    use std::sync::Arc;
    use std::time::Duration;

    use koru_api_client::Connection;

    struct WakePipe {
        read_fd: RawFd,
        write_fd: RawFd,
    }

    impl WakePipe {
        fn new() -> Option<Self> {
            let mut fds = [0 as libc::c_int; 2];
            if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
                return None;
            }
            for fd in fds {
                unsafe {
                    let flags = libc::fcntl(fd, libc::F_GETFL);
                    if flags >= 0 {
                        let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
                    }
                    let fd_flags = libc::fcntl(fd, libc::F_GETFD);
                    if fd_flags >= 0 {
                        let _ = libc::fcntl(fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC);
                    }
                }
            }
            Some(Self {
                read_fd: fds[0],
                write_fd: fds[1],
            })
        }

        fn signal(&self) {
            // Non-blocking write: if the pipe is already full (EAGAIN), unread
            // wake bytes are already queued so the waiter will wake regardless.
            let byte = [1u8; 1];
            unsafe {
                let _ = libc::write(self.write_fd, byte.as_ptr().cast(), 1);
            }
        }

        fn drain(&self) {
            let mut buf = [0u8; 64];
            loop {
                let n = unsafe { libc::read(self.read_fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    break;
                }
            }
        }
    }

    impl Drop for WakePipe {
        fn drop(&mut self) {
            unsafe {
                libc::close(self.read_fd);
                libc::close(self.write_fd);
            }
        }
    }

    #[derive(Clone)]
    pub struct WakeSignal {
        pipe: Arc<WakePipe>,
    }

    impl WakeSignal {
        pub fn signal(&self) {
            self.pipe.signal();
        }
    }

    pub struct SocketWaiter {
        pipe: Arc<WakePipe>,
    }

    impl SocketWaiter {
        pub fn new() -> Option<(Self, WakeSignal)> {
            let pipe = Arc::new(WakePipe::new()?);
            let signal = WakeSignal {
                pipe: Arc::clone(&pipe),
            };
            Some((Self { pipe }, signal))
        }

        pub fn attach(&mut self, conn: &mut Connection) -> bool {
            conn.set_nonblocking(true).unwrap_or(false)
        }

        pub fn detach_for_write(&mut self, conn: &mut Connection) {
            let _ = conn.set_nonblocking(false);
        }

        pub fn clear_wake(&mut self) {
            self.pipe.drain();
        }

        pub fn before_socket_drain(&mut self, _conn: &Connection) {}

        pub fn wait(&mut self, conn: Option<&Connection>, timeout: Option<Duration>) {
            let ms = match timeout {
                Some(d) => i32::try_from(d.as_millis()).unwrap_or(i32::MAX),
                None => -1,
            };
            if let Some(stream) = conn.and_then(Connection::tcp_stream) {
                let mut fds = [
                    libc::pollfd {
                        fd: stream.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    },
                    libc::pollfd {
                        fd: self.pipe.read_fd,
                        events: libc::POLLIN,
                        revents: 0,
                    },
                ];
                unsafe {
                    let _ = libc::poll(fds.as_mut_ptr(), 2, ms);
                }
            } else {
                let mut fds = [libc::pollfd {
                    fd: self.pipe.read_fd,
                    events: libc::POLLIN,
                    revents: 0,
                }];
                unsafe {
                    let _ = libc::poll(fds.as_mut_ptr(), 1, ms);
                }
            }
        }
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use std::time::Duration;

    use koru_api_client::Connection;

    #[derive(Clone)]
    pub struct WakeSignal;

    impl WakeSignal {
        pub fn signal(&self) {}
    }

    pub struct SocketWaiter;

    impl SocketWaiter {
        pub fn new() -> Option<(Self, WakeSignal)> {
            None
        }

        pub fn attach(&mut self, _conn: &mut Connection) -> bool {
            false
        }

        pub fn detach_for_write(&mut self, _conn: &mut Connection) {}

        pub fn clear_wake(&mut self) {}

        pub fn before_socket_drain(&mut self, _conn: &Connection) {}

        pub fn wait(&mut self, _conn: Option<&Connection>, timeout: Option<Duration>) {
            if let Some(d) = timeout {
                std::thread::sleep(d);
            }
        }
    }
}

pub(super) use imp::{SocketWaiter, WakeSignal};

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn wake_signal_interrupts_wait_immediately() {
        let Some((mut waiter, signal)) = SocketWaiter::new() else {
            return;
        };
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(25));
            signal.signal();
        });
        let started = Instant::now();
        waiter.wait(None, Some(Duration::from_secs(5)));
        let elapsed = started.elapsed();
        handle.join().unwrap();
        assert!(
            elapsed < Duration::from_millis(500),
            "wake signal took {elapsed:?} to wake waiter"
        );
    }

    #[test]
    fn signal_before_wait_is_not_lost_until_clear_wake() {
        let Some((mut waiter, signal)) = SocketWaiter::new() else {
            return;
        };
        waiter.clear_wake();
        signal.signal();
        let started = Instant::now();
        waiter.wait(None, Some(Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_millis(200));

        // Once cleared, a bounded wait actually sleeps instead of spinning.
        waiter.clear_wake();
        let started = Instant::now();
        waiter.wait(None, Some(Duration::from_millis(40)));
        assert!(started.elapsed() >= Duration::from_millis(25));
    }
}
