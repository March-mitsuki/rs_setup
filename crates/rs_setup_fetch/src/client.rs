use std::fmt;
use std::io::Read;
use std::ops::Range;

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Sends the requests. Implement it to use another HTTP library, or to add
/// headers.
pub trait Client: fmt::Debug + Send + Sync {
    /// Sends a GET request with the header `Range: bytes=<start>-<end - 1>`.
    ///
    /// Any status is a response, and only failing to get one is an error.
    /// Redirects have to be followed. The contents must not be decompressed.
    ///
    /// It may block for as long as it wants, but the thread and the connection
    /// stay around until it returns.
    fn get(&self, url: &str, range: Range<u64>) -> Result<Response, BoxError>;
}

pub struct Response {
    pub status: u16,
    /// The `Content-Range` header.
    pub content_range: Option<String>,
    pub body: Box<dyn Read>,
}

#[cfg(feature = "http")]
mod http {
    use std::time::Duration;

    use ureq::Agent;
    use ureq::tls::{RootCerts, TlsConfig};

    use super::*;

    /// The ready-made client.
    #[derive(Debug)]
    pub(crate) struct Http(Agent);

    impl Http {
        pub(crate) fn new(connections: usize) -> Self {
            // Only so that nothing stays around forever. The downloader itself
            // gives up earlier.
            let limit = Some(Duration::from_secs(60));
            // An installer may be used years after it was made, so it cannot
            // bring its own list of certificates.
            let roots = RootCerts::PlatformVerifier;
            let config = Agent::config_builder()
                .tls_config(TlsConfig::builder().root_certs(roots).build())
                .http_status_as_error(false)
                .user_agent("rs_setup")
                .max_idle_connections_per_host(connections)
                .timeout_connect(limit)
                .timeout_recv_response(limit)
                .timeout_per_read(limit)
                .build();
            Self(config.into())
        }
    }

    impl Client for Http {
        fn get(&self, url: &str, range: Range<u64>) -> Result<Response, BoxError> {
            let last = range.end.saturating_sub(1);
            let range = format!("bytes={}-{last}", range.start);
            let response = self.0.get(url).header("Range", range).call()?;
            let header = response.headers().get("Content-Range");
            let content_range = header.and_then(|value| value.to_str().ok());
            Ok(Response {
                status: response.status().as_u16(),
                content_range: content_range.map(Into::into),
                body: Box::new(response.into_body().into_reader()),
            })
        }
    }
}

#[cfg(feature = "http")]
pub(crate) use http::Http;
