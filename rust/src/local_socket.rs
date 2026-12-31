use interprocess::local_socket::{Stream, prelude::*};
use std::{io, time::Duration};

#[cfg(not(windows))]
pub type Local = Stream;

#[cfg(not(windows))]
pub fn bounded(stream: Stream, read: Duration, write: Duration) -> io::Result<Local> {
    stream.set_recv_timeout(Some(read))?;
    stream.set_send_timeout(Some(write))?;
    Ok(stream)
}

// Windows named pipes have no SO_RCVTIMEO or SO_SNDTIMEO.
#[cfg(windows)]
pub struct Local {
    stream: Stream,
    read: Duration,
    write: Duration,
}

#[cfg(windows)]
pub fn bounded(stream: Stream, read: Duration, write: Duration) -> io::Result<Local> {
    stream.set_nonblocking(true)?;
    Ok(Local {
        stream,
        read,
        write,
    })
}

pub fn read_interval(stream: &mut Local, interval: Duration) -> io::Result<()> {
    #[cfg(windows)]
    {
        stream.read = interval;
        Ok(())
    }
    #[cfg(not(windows))]
    stream.set_recv_timeout(Some(interval))
}

#[cfg(windows)]
fn retry(
    limit: Duration,
    writing: bool,
    mut work: impl FnMut() -> io::Result<usize>,
) -> io::Result<usize> {
    use windows_sys::Win32::Foundation::ERROR_NO_DATA;
    let start = std::time::Instant::now();
    loop {
        match work() {
            Ok(0) if writing => (),
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    || e.raw_os_error() == Some(ERROR_NO_DATA as i32) => {}
            other => return other,
        }
        let left = limit.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(left.min(Duration::from_millis(3)));
    }
}

#[cfg(windows)]
impl io::Read for Local {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        use std::{
            os::windows::io::{AsHandle, AsRawHandle},
            ptr::null_mut,
        };
        use windows_sys::Win32::{
            Foundation::{ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED},
            System::Pipes::PeekNamedPipe,
        };
        if data.is_empty() {
            return Ok(0);
        }
        let Stream::NamedPipe(pipe) = &self.stream;
        let handle = pipe.as_handle().as_raw_handle();
        retry(self.read, false, || {
            let mut available = 0;
            // SAFETY: the stream owns the handle throughout the call. Only available is written.
            if unsafe {
                PeekNamedPipe(
                    handle,
                    null_mut(),
                    0,
                    null_mut(),
                    &mut available,
                    null_mut(),
                )
            } == 0
            {
                let e = io::Error::last_os_error();
                if matches!(
                    e.raw_os_error().map(|v| v as u32),
                    Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED)
                ) {
                    return Ok(0);
                }
                return Err(e);
            }
            if available == 0 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.stream.read(data)
        })
    }
}
#[cfg(windows)]
impl io::Write for Local {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        // PIPE_NOWAIT accepts zero bytes when a write exceeds the pipe buffer.
        let chunk = &data[..data.len().min(512)];
        retry(self.write, true, || self.stream.write(chunk))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

#[test]
fn silent_peer_cannot_block_the_worker() {
    use std::io::Read;
    let (addr, _dir) =
        crate::control::bridge::endpoint(&crate::control::bridge::nonce().unwrap()).unwrap();
    let server = interprocess::local_socket::ListenerOptions::new()
        .name(crate::control::bridge::name(&addr).unwrap())
        .create_sync()
        .unwrap();
    let _client = Stream::connect(crate::control::bridge::name(&addr).unwrap()).unwrap();
    let deadline = Duration::from_millis(40);
    let mut socket = bounded(server.accept().unwrap(), deadline, deadline).unwrap();
    let start = std::time::Instant::now();
    let err = socket.read(&mut [0u8; 4]).unwrap_err();
    assert!(matches!(
        err.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ));
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn large_reply_and_eof_cross_the_pipe_without_losing_a_partial_write() {
    use std::io::{Read, Write};
    let (addr, _dir) =
        crate::control::bridge::endpoint(&crate::control::bridge::nonce().unwrap()).unwrap();
    let server = interprocess::local_socket::ListenerOptions::new()
        .name(crate::control::bridge::name(&addr).unwrap())
        .create_sync()
        .unwrap();
    let t = Duration::from_secs(6);
    let client = Stream::connect(crate::control::bridge::name(&addr).unwrap()).unwrap();
    let mut reader = bounded(client, t, t).unwrap();
    let writer = std::thread::spawn(move || {
        let mut out = bounded(server.accept().unwrap(), t, t).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        out.write_all(&vec![b'x'; 65_537]).unwrap();
        out.flush().unwrap();
    });
    let mut data = Vec::new();
    reader.read_to_end(&mut data).unwrap();
    writer.join().unwrap();
    assert_eq!(data.len(), 65_537);
    assert!(data.iter().all(|c| *c == b'x'));
}
