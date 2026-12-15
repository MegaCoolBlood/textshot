//! One-shot loopback handoff to a normal browser form upload.

use anyhow::{bail, Context, Result};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::time::{Duration, Instant};
use textshot_core::lens::{self, MAX_HEADER_BYTES};
use textshot_core::update::to_hex;
use windows::core::PSTR;
use windows::Win32::Networking::WinSock::{
    WSAGetLastError, WSAPoll, POLLRDNORM, POLLWRNORM, SOCKET, WSAPOLLFD, WSAPOLL_EVENT_FLAGS,
};
use windows::Win32::Security::Cryptography::{
    BCryptGenRandom, CryptBinaryToStringA, BCRYPT_USE_SYSTEM_PREFERRED_RNG, CRYPT_STRING,
    CRYPT_STRING_BASE64, CRYPT_STRING_NOCRLF,
};

const LIFETIME: Duration = Duration::from_secs(120);
const HEADER_TIMEOUT: Duration = Duration::from_secs(5);

/// Owns the listener and image until a browser receives them or the deadline expires.
/// Dropping this value also cancels an unstarted handoff (e.g. a browser launch failure).
pub struct Handoff {
    listener: TcpListener,
    authority: String,
    path: String,
    response: Vec<u8>,
    expires: Instant,
}

impl Handoff {
    /// Prepares a loopback-only listener and self-contained document. No files are written.
    pub fn new(png: &[u8]) -> Result<Self> {
        lens::validate_size(png.len())?;
        let mut random = [0u8; 16];
        // SAFETY: the system RNG writes only to the supplied buffer; no handle is needed.
        unsafe { BCryptGenRandom(None, &mut random, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
            .ok()
            .context("cannot secure the Lens handoff")?;
        let nonce = to_hex(&random);
        let body = lens::document(&base64(png)?, &nonce)?;
        let listener =
            TcpListener::bind(("127.0.0.1", 0)).context("cannot prepare the local Lens handoff")?;
        listener.set_nonblocking(true)?;
        let authority = listener.local_addr()?.to_string();
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\
             Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
             Content-Security-Policy: default-src 'none'; script-src 'nonce-{nonce}'; \
             form-action https://lens.google.com https://www.google.com \
             https://consent.google.com https://accounts.google.com; \
             base-uri 'none'; frame-ancestors 'none'\r\n\r\n",
            body.len()
        );
        let mut response = Vec::with_capacity(headers.len() + body.len());
        response.extend_from_slice(headers.as_bytes());
        response.extend_from_slice(body.as_bytes());
        Ok(Self {
            listener,
            authority,
            path: format!("/{nonce}"),
            response,
            expires: Instant::now() + LIFETIME,
        })
    }

    /// Secret capability URL. Never log it or include it in an error message.
    pub fn url(&self) -> String {
        format!("http://{}{}", self.authority, self.path)
    }

    /// Waits without periodic polling, serves the page once, then releases all resources.
    pub fn serve(self) -> Result<()> {
        loop {
            wait(&self.listener, POLLRDNORM, self.expires)
                .context("The browser did not receive the Lens image before the handoff expired")?;
            let (mut stream, _) = match self.listener.accept() {
                Ok(accepted) => accepted,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) => return Err(e).context("cannot accept the local browser connection"),
            };
            stream.set_nonblocking(true)?;
            let deadline = self.expires.min(Instant::now() + HEADER_TIMEOUT);
            let header = match read_header(&mut stream, deadline) {
                Ok(header) => header,
                Err(e) => {
                    log::debug!("Lens handoff discarded an incomplete request: {e}");
                    continue;
                }
            };
            let status = lens::request_status(&header, &self.authority, &self.path);
            if status == 200 {
                write_until(&mut stream, &self.response, self.expires)
                    .context("The browser connection closed before the Lens image was delivered")?;
                return Ok(());
            }
            log::debug!("Lens handoff rejected a request (HTTP {status})");
            let response = format!(
                "HTTP/1.1 {status} Rejected\r\nContent-Length: 0\r\nConnection: close\r\n\
                 Cache-Control: no-store\r\nAllow: GET\r\n\r\n"
            );
            if let Err(e) = write_until(&mut stream, response.as_bytes(), deadline) {
                log::debug!("Lens handoff could not send a rejection: {e}");
            }
        }
    }
}

fn base64(data: &[u8]) -> Result<String> {
    let flags = CRYPT_STRING(CRYPT_STRING_BASE64.0 | CRYPT_STRING_NOCRLF);
    let mut length = 0;
    // SAFETY: first queries the required buffer length; the second call writes that many
    // bytes including the terminator. The input is bounded by validate_size before encoding.
    unsafe {
        CryptBinaryToStringA(data, flags, None, &mut length)
            .ok()
            .context("cannot size the Lens image encoding")?;
        let mut encoded = vec![0u8; length as usize];
        CryptBinaryToStringA(data, flags, Some(PSTR(encoded.as_mut_ptr())), &mut length)
            .ok()
            .context("cannot encode the Lens image")?;
        if encoded.last() == Some(&0) {
            encoded.pop();
        }
        String::from_utf8(encoded).context("the Lens image encoding is not UTF-8")
    }
}

/// WSAPoll blocks until readiness or the absolute deadline; it does not sample on a timer.
fn wait(socket: &impl AsRawSocket, events: WSAPOLL_EVENT_FLAGS, until: Instant) -> io::Result<()> {
    let remaining = until
        .checked_duration_since(Instant::now())
        .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))?;
    let mut fd = WSAPOLLFD {
        fd: SOCKET(socket.as_raw_socket() as usize),
        events,
        ..Default::default()
    };
    let timeout = remaining.as_millis().clamp(1, i32::MAX as u128) as i32;
    // SAFETY: fd describes one live socket; its owner outlives this blocking wait.
    let ready = unsafe { WSAPoll(&mut fd, 1, timeout) };
    if ready < 0 {
        // SAFETY: retrieving the socket error on the thread where WSAPoll failed.
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }.0));
    }
    if ready == 0 {
        return Err(io::ErrorKind::TimedOut.into());
    }
    if fd.revents & events == events {
        Ok(())
    } else {
        Err(io::ErrorKind::ConnectionAborted.into())
    }
}

fn read_header(stream: &mut TcpStream, until: Instant) -> Result<Vec<u8>> {
    let mut header = Vec::with_capacity(1024);
    let mut buffer = [0; 1024];
    while header.len() <= MAX_HEADER_BYTES {
        wait(stream, POLLRDNORM, until)?;
        let count = buffer.len().min(MAX_HEADER_BYTES + 1 - header.len());
        match stream.read(&mut buffer[..count]) {
            Ok(0) => bail!("the browser closed its connection"),
            Ok(n) => header.extend_from_slice(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(e) => return Err(e.into()),
        }
        if let Some(end) = header.windows(4).position(|b| b == b"\r\n\r\n") {
            header.truncate(end + 4);
            break;
        }
    }
    Ok(header)
}

fn write_until(stream: &mut TcpStream, mut bytes: &[u8], until: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        wait(stream, POLLWRNORM, until)?;
        match stream.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn get(authority: &str, path: &str) -> Vec<u8> {
        let mut stream = TcpStream::connect(authority).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {authority}\r\n\r\n").unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn lens_handoff_serves_only_its_capability_once() {
        let mut handoff = Handoff::new(b"\0\x01\xff").unwrap();
        handoff.expires = Instant::now() + Duration::from_secs(3);
        let authority = handoff.authority.clone();
        let path = handoff.path.clone();
        let expected = handoff.response.clone();
        let worker = thread::spawn(move || handoff.serve());
        assert!(get(&authority, "/favicon.ico").starts_with(b"HTTP/1.1 404"));
        assert!(get(&authority, "/wrong").starts_with(b"HTTP/1.1 404"));
        assert_eq!(get(&authority, &path), expected);
        worker.join().unwrap().unwrap();
        assert!(TcpStream::connect(&authority).is_err());
        let text = String::from_utf8(expected).unwrap();
        assert!(text.contains("atob('AAH/')"));
        assert!(!text.contains("AAH/\r\n"));
    }

    #[test]
    fn lens_handoff_expires_without_a_browser_or_after_a_partial_request() {
        for connect in [false, true] {
            let mut handoff = Handoff::new(b"image").unwrap();
            let authority = handoff.authority.clone();
            handoff.expires = Instant::now() + Duration::from_millis(100);
            let client = connect.then(|| {
                let mut stream = TcpStream::connect(&authority).unwrap();
                stream.write_all(b"GET /").unwrap();
                stream
            });
            let began = Instant::now();
            assert!(handoff.serve().is_err());
            assert!(began.elapsed() < Duration::from_secs(2));
            drop(client);
            assert!(TcpStream::connect(&authority).is_err());
        }
    }

    #[test]
    fn lens_handoff_sessions_do_not_share_images_or_tokens() {
        let a = Handoff::new(b"first").unwrap();
        let b = Handoff::new(b"second").unwrap();
        assert_ne!(a.path, b.path);
        let (host_a, path_a) = (a.authority.clone(), a.path.clone());
        let (host_b, path_b) = (b.authority.clone(), b.path.clone());
        let expected_a = a.response.clone();
        let expected_b = b.response.clone();
        let worker_a = thread::spawn(move || a.serve());
        let worker_b = thread::spawn(move || b.serve());
        assert!(get(&host_b, &path_a).starts_with(b"HTTP/1.1 404"));
        assert_eq!(get(&host_b, &path_b), expected_b);
        assert_eq!(get(&host_a, &path_a), expected_a);
        worker_a.join().unwrap().unwrap();
        worker_b.join().unwrap().unwrap();
    }

    #[test]
    fn dropping_an_unstarted_lens_handoff_closes_the_listener() {
        let handoff = Handoff::new(b"image").unwrap();
        let authority = handoff.authority.clone();
        drop(handoff);
        assert!(TcpStream::connect(&authority).is_err());
    }

    #[test]
    fn lens_handoff_rejects_large_headers_and_still_serves_the_browser() {
        let mut handoff = Handoff::new(b"image").unwrap();
        handoff.expires = Instant::now() + Duration::from_secs(3);
        let (host, path) = (handoff.authority.clone(), handoff.path.clone());
        let worker = thread::spawn(move || handoff.serve());
        let mut stream = TcpStream::connect(&host).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream.write_all(&vec![b'x'; MAX_HEADER_BYTES + 1]).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 431"));
        assert!(get(&host, &path).starts_with(b"HTTP/1.1 200"));
        worker.join().unwrap().unwrap();
    }

    #[test]
    fn lens_handoff_does_not_deliver_image_bytes_after_its_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_nonblocking(true).unwrap();
        let error = write_until(&mut stream, b"private image", Instant::now()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        drop(stream);
        let mut received = Vec::new();
        client.read_to_end(&mut received).unwrap();
        assert!(received.is_empty());
    }
}
