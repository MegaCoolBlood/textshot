//! HTTP downloads through WinINet. Unlike WinHTTP it follows the Internet settings of the user
//! (proxy, auto-configuration script, Windows sign-in at the proxy), so updates also arrive in
//! corporate networks where the browser works.

use crate::win::util::{from_wide, pcwstr, wide};
use anyhow::{anyhow, bail, Result};
use std::ffi::c_void;
use textshot_core::update::is_allowed_url;
use windows::core::PCWSTR;
use windows::Win32::Networking::WinInet::{
    HttpQueryInfoW, InternetCloseHandle, InternetOpenUrlW, InternetOpenW, InternetQueryOptionW,
    InternetReadFile, InternetSetOptionW, HTTP_QUERY_FLAG_NUMBER, HTTP_QUERY_STATUS_CODE,
    INTERNET_FLAG_NO_CACHE_WRITE, INTERNET_FLAG_NO_COOKIES, INTERNET_FLAG_NO_UI,
    INTERNET_FLAG_PRAGMA_NOCACHE, INTERNET_FLAG_RELOAD, INTERNET_OPEN_TYPE_PRECONFIG,
    INTERNET_OPTION_CONNECT_TIMEOUT, INTERNET_OPTION_RECEIVE_TIMEOUT, INTERNET_OPTION_SEND_TIMEOUT,
    INTERNET_OPTION_URL,
};

const TIMEOUT_MS: u32 = 30_000;

/// Result of a GET request that reached the server.
#[derive(Debug)]
pub enum Fetched {
    Body(Vec<u8>),
    /// 404: for a release manifest this means nothing has been published yet.
    NotFound,
}

/// An open WinINet handle, closed on drop.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from InternetOpenW/InternetOpenUrlW and is closed once.
        let _ = unsafe { InternetCloseHandle(self.0) };
    }
}

/// Downloads `url` with at most `limit` bytes. Redirects are followed, but the final address
/// must still be https (or this machine).
pub fn get(url: &str, limit: usize) -> Result<Fetched> {
    if !is_allowed_url(url) {
        bail!("refusing to download from {url}: only https is allowed");
    }
    let agent = wide(concat!("TextShot/", env!("CARGO_PKG_VERSION")));
    // SAFETY: `agent` outlives the call; null proxy arguments select the user's settings.
    let session = unsafe {
        InternetOpenW(
            pcwstr(&agent),
            INTERNET_OPEN_TYPE_PRECONFIG.0,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(failure("cannot open an Internet session"));
    }
    let session = Handle(session);
    for option in [
        INTERNET_OPTION_CONNECT_TIMEOUT,
        INTERNET_OPTION_RECEIVE_TIMEOUT,
        INTERNET_OPTION_SEND_TIMEOUT,
    ] {
        let ms = TIMEOUT_MS;
        // SAFETY: the option reads a u32 from the pointer, which lives for the call.
        let _ = unsafe {
            InternetSetOptionW(Some(session.0), option, Some((&ms as *const u32).cast()), 4)
        };
    }

    let address = wide(url);
    let flags = INTERNET_FLAG_RELOAD
        | INTERNET_FLAG_NO_CACHE_WRITE
        | INTERNET_FLAG_PRAGMA_NOCACHE
        | INTERNET_FLAG_NO_UI
        | INTERNET_FLAG_NO_COOKIES;
    // SAFETY: `address` outlives the call and the session handle is open.
    let request = unsafe { InternetOpenUrlW(session.0, pcwstr(&address), None, flags, None) };
    if request.is_null() {
        return Err(failure(&format!("cannot download {url}")));
    }
    let request = Handle(request);

    let final_url = final_url(&request).unwrap_or_else(|| url.to_string());
    if !is_allowed_url(&final_url) {
        bail!("{url} was redirected to the insecure address {final_url}");
    }

    let mut status = 0u32;
    let mut size = 4u32;
    // SAFETY: with HTTP_QUERY_FLAG_NUMBER the status is written as a u32 into `status`.
    unsafe {
        HttpQueryInfoW(
            request.0,
            HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER,
            Some((&mut status as *mut u32).cast()),
            &mut size,
            None,
        )
    }
    .map_err(|e| anyhow!("no HTTP status from {final_url}: {}", describe(&e)))?;
    match status {
        200..=299 => {}
        404 => return Ok(Fetched::NotFound),
        407 => bail!("the proxy server requires a sign-in (HTTP 407)"),
        _ => bail!("{final_url} answered with HTTP {status}"),
    }

    let mut body = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0u32;
        // SAFETY: `chunk` is writable for its full length, which is passed as the limit.
        unsafe {
            InternetReadFile(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
        }
        .map_err(|e| anyhow!("download of {final_url} failed: {}", describe(&e)))?;
        if read == 0 {
            break;
        }
        if body.len() + read as usize > limit {
            bail!("{final_url} is larger than {limit} bytes");
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    Ok(Fetched::Body(body))
}

/// The address after all redirects.
fn final_url(request: &Handle) -> Option<String> {
    let mut buf = vec![0u16; 2048];
    for _ in 0..2 {
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: `bytes` is the writable size of `buf` in bytes; on a too small buffer the call
        // fails and reports the size it needs.
        let result = unsafe {
            InternetQueryOptionW(
                Some(request.0),
                INTERNET_OPTION_URL,
                Some(buf.as_mut_ptr().cast()),
                &mut bytes,
            )
        };
        if result.is_ok() {
            return Some(from_wide(&buf));
        }
        buf = vec![0u16; bytes as usize / 2 + 1];
    }
    None
}

/// The last WinINet error with `context`.
fn failure(context: &str) -> anyhow::Error {
    anyhow!(
        "{context}: {}",
        describe(&windows::core::Error::from_win32())
    )
}

/// Readable text for WinINet errors, which the system message table does not contain.
fn describe(error: &windows::core::Error) -> String {
    let hresult = error.code().0 as u32;
    let code = if hresult >> 16 == 0x8007 {
        hresult & 0xFFFF
    } else {
        hresult
    };
    let text = match code {
        12002 => "the server did not answer in time",
        12005 | 12006 => "the address is invalid",
        12007 => "the server name could not be resolved (offline or proxy?)",
        12029 => "cannot connect to the server",
        12030 | 12031 => "the connection was interrupted",
        12037 | 12038 | 12044 | 12045 | 12057 | 12157 | 12169 => {
            "the secure connection could not be established"
        }
        12152 => "the server sent an invalid response",
        12156 => "the server redirected to an insecure address",
        _ => {
            let message = error.message();
            return if message.trim().is_empty() {
                format!("error {code}")
            } else {
                format!("{} (error {code})", message.trim())
            };
        }
    };
    format!("{text} (error {code})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Answers `responses.len()` requests on this machine, one canned response each.
    fn serve(responses: Vec<&'static str>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut request = [0u8; 4096];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(response.as_bytes());
            }
        });
        address
    }

    #[test]
    fn downloads_reports_missing_files_and_enforces_the_limit() {
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
        let missing = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let failing = "HTTP/1.1 500 Oops\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let base = serve(vec![ok, missing, ok, failing]);

        match get(&format!("{base}/a"), 5).unwrap() {
            Fetched::Body(body) => assert_eq!(body, b"hello"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            get(&format!("{base}/b"), 5).unwrap(),
            Fetched::NotFound
        ));
        let err = get(&format!("{base}/c"), 4).unwrap_err();
        assert!(err.to_string().contains("larger than 4 bytes"), "{err}");
        let err = get(&format!("{base}/d"), 4).unwrap_err();
        assert!(err.to_string().contains("HTTP 500"), "{err}");
    }

    #[test]
    fn refuses_plain_http_to_other_machines() {
        let err = get("http://example.com/update.toml", 10).unwrap_err();
        assert!(err.to_string().contains("only https"), "{err}");
    }

    #[test]
    fn names_wininet_errors() {
        let timeout = windows::core::Error::from_hresult(windows::core::HRESULT(
            (0x8007_0000u32 | 12002) as i32,
        ));
        assert_eq!(
            describe(&timeout),
            "the server did not answer in time (error 12002)"
        );
    }
}
