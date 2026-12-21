//! A blocking HTTP client over `wasi:http`. The host resolves names, connects, and negotiates TLS.

use std::{
    error,
    fmt::{self, Write},
    time::Duration,
};

pub use wasip2::http::types::Method;
use wasip2::http::{
    outgoing_handler,
    types::{
        ErrorCode, Fields, HeaderError, IncomingResponse, OutgoingBody, OutgoingRequest,
        RequestOptions, Scheme,
    },
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const FIRST_BYTE_TIMEOUT: Duration = Duration::from_secs(100);
const BETWEEN_BYTES_TIMEOUT: Duration = Duration::from_secs(30);

/// The most that a single `blocking-write-and-flush` call accepts.
const WRITE_CHUNK_SIZE: usize = 4096;

#[derive(Debug)]
pub enum Error {
    InvalidUrl,
    InvalidHeader(HeaderError),
    Failed(ErrorCode),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::InvalidUrl => {
                f.write_str("the URL is not a valid absolute `http` or `https` URL")
            }
            Error::InvalidHeader(error) => write!(f, "a header is not valid: {error}"),
            Error::Failed(error) => write!(f, "{error}"),
        }
    }
}

impl error::Error for Error {}

/// Request headers that the host has accepted.
pub struct Headers(Vec<(String, Vec<u8>)>);

impl Headers {
    pub fn new(headers: impl IntoIterator<Item = (String, String)>) -> Result<Self, Error> {
        let headers = Headers(
            headers
                .into_iter()
                .map(|(name, value)| (name, value.into_bytes()))
                .collect(),
        );
        headers.to_fields()?;
        Ok(headers)
    }

    fn to_fields(&self) -> Result<Fields, Error> {
        Fields::from_list(&self.0).map_err(Error::InvalidHeader)
    }
}

pub fn send(
    method: &Method,
    url: &str,
    headers: &Headers,
    body: Option<&[u8]>,
) -> Result<Response, Error> {
    let (scheme, authority, path_with_query) = parse_url(url).ok_or(Error::InvalidUrl)?;

    // Without a length, the host sends bodies chunked, and omits the header from requests that servers expect
    // a body in.
    let content_length = match (body, method) {
        (Some(body), _) => Some(body.len()),
        (None, Method::Post | Method::Put) => Some(0),
        (None, _) => None,
    };

    let fields = headers.to_fields()?;
    if let Some(content_length) = content_length {
        fields
            .append("Content-Length", content_length.to_string().as_bytes())
            .map_err(Error::InvalidHeader)?;
    }

    let request = OutgoingRequest::new(fields);
    request
        .set_method(method)
        .expect("standard methods are accepted");
    request
        .set_scheme(Some(&scheme))
        .expect("standard schemes are accepted");
    request
        .set_authority(Some(authority))
        .map_err(|_| Error::InvalidUrl)?;
    request
        .set_path_with_query(Some(&path_with_query))
        .map_err(|_| Error::InvalidUrl)?;

    let options = RequestOptions::new();
    let _ = options.set_connect_timeout(Some(CONNECT_TIMEOUT.as_nanos() as u64));
    let _ = options.set_first_byte_timeout(Some(FIRST_BYTE_TIMEOUT.as_nanos() as u64));
    let _ = options.set_between_bytes_timeout(Some(BETWEEN_BYTES_TIMEOUT.as_nanos() as u64));

    // The body is taken before the request is handed over, and written after, once the host is reading it.
    let outgoing = body.map(|_| request.body().expect("the request body is taken once"));
    let response = outgoing_handler::handle(request, Some(options)).map_err(Error::Failed)?;

    if let (Some(outgoing), Some(body)) = (outgoing, body) {
        // When the body can't be written, the response carries the reason.
        if write(&outgoing, body) {
            OutgoingBody::finish(outgoing, None).map_err(Error::Failed)?;
        }
    }

    response.subscribe().block();
    match response.get() {
        Some(Ok(Ok(response))) => Ok(Response(response)),
        Some(Ok(Err(error))) => Err(Error::Failed(error)),
        _ => unreachable!("the response is ready and is taken once"),
    }
}

fn write(outgoing: &OutgoingBody, body: &[u8]) -> bool {
    let stream = outgoing.write().expect("the body stream is taken once");
    body.chunks(WRITE_CHUNK_SIZE)
        .all(|chunk| stream.blocking_write_and_flush(chunk).is_ok())
}

pub struct Response(IncomingResponse);

impl Response {
    pub fn status(&self) -> u16 {
        self.0.status()
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status())
    }

    /// Read the body as text, up to `limit` bytes.
    pub fn into_text(self, limit: usize) -> String {
        let mut content = Vec::new();

        // The stream is closed before the body, and the body before the response
        if let Ok(body) = self.0.consume()
            && let Ok(stream) = body.stream()
        {
            while content.len() < limit
                && let Ok(chunk) = stream.blocking_read((limit - content.len()) as u64)
            {
                content.extend(chunk);
            }
        }

        String::from_utf8_lossy(&content).into_owned()
    }
}

/// Split an absolute URL into the parts that `wasi:http` accepts.
fn parse_url(url: &str) -> Option<(Scheme, &str, String)> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = if scheme.eq_ignore_ascii_case("https") {
        Scheme::Https
    } else if scheme.eq_ignore_ascii_case("http") {
        Scheme::Http
    } else {
        return None;
    };

    // Fragments aren't sent
    let rest = rest.split_once('#').map_or(rest, |(rest, _)| rest);
    let (authority, target) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));

    // Neither are credentials
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if authority.is_empty() {
        return None;
    }

    let mut path_with_query = String::with_capacity(target.len() + 1);
    if !target.starts_with('/') {
        path_with_query.push('/');
    }
    for byte in target.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~:/?[]@!$&'()*+,;=%".contains(&byte) {
            path_with_query.push(byte as char);
        } else {
            let _ = write!(path_with_query, "%{byte:02X}");
        }
    }

    Some((scheme, authority, path_with_query))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_split() {
        for (url, https, authority, path_with_query) in [
            ("http://example.com", false, "example.com", "/"),
            ("https://example.com/", true, "example.com", "/"),
            (
                "HTTPS://example.com:8443/a/b?c=d&e=f",
                true,
                "example.com:8443",
                "/a/b?c=d&e=f",
            ),
            ("http://[::1]:5050/hook", false, "[::1]:5050", "/hook"),
            ("http://example.com?to=me", false, "example.com", "/?to=me"),
            ("http://example.com/a#fragment", false, "example.com", "/a"),
            (
                "http://user:password@example.com/a",
                false,
                "example.com",
                "/a",
            ),
            ("http://example.com/a%20b", false, "example.com", "/a%20b"),
            (
                "http://example.com/a b?to={Email}&é",
                false,
                "example.com",
                "/a%20b?to=%7BEmail%7D&%C3%A9",
            ),
        ] {
            let (scheme, actual_authority, actual_path_with_query) = parse_url(url).expect(url);
            assert_eq!(https, matches!(scheme, Scheme::Https), "{url}");
            assert_eq!(authority, actual_authority, "{url}");
            assert_eq!(path_with_query, actual_path_with_query, "{url}");
        }
    }

    #[test]
    fn relative_and_non_http_urls_are_rejected() {
        for url in [
            "",
            "example.com",
            "/hook",
            "ftp://example.com",
            "http://",
            "http:///hook",
        ] {
            assert!(parse_url(url).is_none(), "{url}");
        }
    }
}
