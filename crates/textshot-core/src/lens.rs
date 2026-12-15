//! A browser-native Google Lens upload, without clipboard or window automation.

use thiserror::Error;

/// Maximum encoded PNG size accepted by the Lens handoff.
pub const MAX_PNG_BYTES: usize = 20 * 1024 * 1024;
/// Maximum HTTP request header size on the local one-shot server.
pub const MAX_HEADER_BYTES: usize = 8192;

/// Invalid input to the Lens handoff.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum LensError {
    #[error("The image is empty")]
    Empty,
    #[error("The image exceeds Google Lens's 20 MiB PNG limit. Select a smaller area")]
    TooLarge,
    #[error("Cannot prepare the Google Lens upload document")]
    InvalidDocument,
}

/// Checks the encoded image size without changing its pixels.
pub fn validate_size(bytes: usize) -> Result<(), LensError> {
    match bytes {
        0 => Err(LensError::Empty),
        n if n > MAX_PNG_BYTES => Err(LensError::TooLarge),
        _ => Ok(()),
    }
}

/// Classifies a complete local HTTP header. Only the secret page on the bound
/// loopback authority can return image data; requests with a body are refused.
pub fn request_status(header: &[u8], authority: &str, path: &str) -> u16 {
    if header.len() > MAX_HEADER_BYTES {
        return 431;
    }
    let Ok(header) = std::str::from_utf8(header) else {
        return 400;
    };
    let Some(header) = header.strip_suffix("\r\n\r\n") else {
        return 400;
    };
    let mut lines = header.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some("HTTP/1.1"), None) =
        (first.next(), first.next(), first.next(), first.next())
    else {
        return 400;
    };
    let mut host = None;
    let mut length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return 400;
        };
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
        {
            return 400;
        }
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") && host.replace(value).is_some() {
            return 400;
        }
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return 400;
        }
        if name.eq_ignore_ascii_case("content-length")
            && (length.replace(value).is_some() || value != "0")
        {
            return 400;
        }
    }
    if host != Some(authority) {
        return 400;
    }
    if method != "GET" {
        return 405;
    }
    if target != path {
        return 404;
    }
    200
}

/// Builds the local document from native Base64 output and a random hex nonce.
/// The browser performs a normal navigation POST, not a cross-origin fetch.
pub fn document(png_base64: &str, nonce: &str) -> Result<String, LensError> {
    let unpadded = png_base64.trim_end_matches('=');
    if png_base64.is_empty()
        || png_base64.len() % 4 != 0
        || png_base64.len() - unpadded.len() > 2
        || !unpadded
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
        || nonce.len() != 32
        || !nonce.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(LensError::InvalidDocument);
    }
    Ok(format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>TextShot - Google Lens</title></head>
<body>
<p id="status">Preparing the selected image for Google Lens.</p>
<p>The image is sent to Google. Complete any consent or verification prompts in your browser.</p>
<noscript>JavaScript is required for this upload. Save the image in TextShot and upload it to Google Lens manually.</noscript>
<form id="upload" method="POST" enctype="multipart/form-data" action="https://lens.google.com/v3/upload?re=df">
<input id="image" type="file" name="encoded_image" hidden>
</form>
<script nonce="{nonce}">
'use strict';
const status = document.getElementById('status');
function failed() {{
  status.textContent = 'The browser could not submit the image. Save it in TextShot and upload it to Google Lens manually. Nothing was copied to the clipboard.';
}}
document.addEventListener('securitypolicyviolation', failed);
try {{
  const bytes = Uint8Array.from(atob('{png_base64}'), c => c.charCodeAt(0));
  const transfer = new DataTransfer();
  transfer.items.add(new File([bytes], 'screenshot.png', {{type: 'image/png'}}));
  const input = document.getElementById('image');
  input.files = transfer.files;
  if (input.files.length !== 1) throw new Error('File assignment failed');
  status.textContent = 'Opening Google Lens...';
  document.getElementById('upload').submit();
}} catch (error) {{
  failed();
}}
</script>
</body></html>
"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "127.0.0.1:12345";
    const PATH: &str = "/0123456789abcdef0123456789abcdef";

    #[test]
    fn size_limit_is_on_the_encoded_png_without_lossy_fallback() {
        assert_eq!(validate_size(0), Err(LensError::Empty));
        assert_eq!(validate_size(MAX_PNG_BYTES), Ok(()));
        assert_eq!(validate_size(MAX_PNG_BYTES + 1), Err(LensError::TooLarge));
    }

    #[test]
    fn only_the_exact_local_get_can_read_the_image() {
        let request = |method, host, path, extra| {
            format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\n{extra}\r\n")
        };
        let status = |s: String| request_status(s.as_bytes(), HOST, PATH);
        assert_eq!(status(request("GET", HOST, PATH, "")), 200);
        assert_eq!(status(request("GET", "other.example", PATH, "")), 400);
        assert_eq!(status(request("GET", HOST, "/favicon.ico", "")), 404);
        assert_eq!(status(request("GET", HOST, "/wrong-token", "")), 404);
        assert_eq!(status(request("POST", HOST, PATH, "")), 405);
        for extra in [
            "Host: 127.0.0.1:12345\r\n",
            "Content-Length: 1\r\n",
            "Transfer-Encoding: chunked\r\n",
            "Bad header\r\n",
            "X-Test: bad\nvalue\r\n",
        ] {
            assert_eq!(status(request("GET", HOST, PATH, extra)), 400);
        }
        assert_eq!(request_status(b"GET / HTTP/1.1", HOST, PATH), 400);
        assert_eq!(request_status(&[0xff; 10], HOST, PATH), 400);
        let prefix = format!("GET {PATH} HTTP/1.1\r\nHost: {HOST}\r\nX-Pad: ");
        let bounded = format!(
            "{prefix}{}\r\n\r\n",
            "x".repeat(MAX_HEADER_BYTES - prefix.len() - 4)
        );
        assert_eq!(status(bounded.clone()), 200);
        assert_eq!(status(format!("X{bounded}")), 431);
    }

    #[test]
    fn image_data_and_nonce_cannot_inject_markup() {
        let nonce = &PATH[1..];
        assert!(document("AAH/", nonce).is_ok());
        for invalid in ["", "A", "====", "AA=A", "</script>", "AA\nA"] {
            assert_eq!(document(invalid, nonce), Err(LensError::InvalidDocument));
        }
        assert_eq!(
            document("AA==", "\" onload=\"x"),
            Err(LensError::InvalidDocument)
        );
    }
}
