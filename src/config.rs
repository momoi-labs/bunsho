//! Server settings that need more than a plain parse.

use std::net::SocketAddr;
use std::str::FromStr;

use url::{Host, Url};

/// The address people type to reach Bunsho.
///
/// Its scheme decides whether cookies are `Secure` and `__Host-` prefixed. A
/// browser drops those over plain HTTP, and a session must not cross a network
/// without them, so `http://` is accepted only for this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicUrl {
    origin: String,
    secure: bool,
}

impl PublicUrl {
    /// `scheme://host[:port]`, normalized as a browser sends it in `Origin`.
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Whether browsers reach Bunsho over HTTPS.
    #[must_use]
    pub const fn is_secure(&self) -> bool {
        self.secure
    }

    /// Plain HTTP serves insecure cookies, so refuse to listen beyond loopback.
    pub fn validate_listen(&self, listen: SocketAddr) -> Result<(), String> {
        if !self.secure && !listen.ip().is_loopback() {
            return Err(format!(
                "refusing to listen on {listen} with plain HTTP public URL {}; \
                 bind a loopback address or use an https:// public URL",
                self.origin
            ));
        }
        Ok(())
    }
}

impl FromStr for PublicUrl {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let parsed = Url::parse(value).map_err(|err| err.to_string())?;
        if parsed.cannot_be_a_base() || parsed.host().is_none() {
            return Err("expected a full URL such as https://bunsho.int.momoi.cloud".to_owned());
        }
        if parsed.path() != "/"
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || value.contains('@')
        {
            return Err("expected only a scheme, a host and an optional port".to_owned());
        }
        if parsed.port() == Some(0) {
            return Err("port must be between 1 and 65535".to_owned());
        }
        let secure = match parsed.scheme() {
            "https" => true,
            "http" if is_loopback(parsed.host()) => false,
            "http" => return Err("http:// is only accepted for localhost; use https://".to_owned()),
            _ => return Err("expected an http:// or https:// URL".to_owned()),
        };
        Ok(Self {
            origin: parsed.origin().ascii_serialization(),
            secure,
        })
    }
}

fn is_loopback(host: Option<Host<&str>>) -> bool {
    match host {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_only_for_this_machine() {
        for (raw, expected_origin) in [
            ("http://localhost:3000", "http://localhost:3000"),
            ("http://localhost:80", "http://localhost"),
            ("http://127.0.0.1", "http://127.0.0.1"),
            ("http://[::1]:3000/", "http://[::1]:3000"),
        ] {
            let parsed: PublicUrl = raw.parse().unwrap();
            assert!(!parsed.is_secure(), "{raw}");
            assert_eq!(parsed.origin(), expected_origin, "{raw}");
        }

        for (raw, expected_origin) in [
            (
                "https://Bunsho.int.momoi.cloud/",
                "https://bunsho.int.momoi.cloud",
            ),
            (
                "HTTPS://Bunsho.int.momoi.cloud:443",
                "https://bunsho.int.momoi.cloud",
            ),
            (
                "https://bunsho.int.momoi.cloud:8443/",
                "https://bunsho.int.momoi.cloud:8443",
            ),
        ] {
            let parsed: PublicUrl = raw.parse().unwrap();
            assert!(parsed.is_secure(), "{raw}");
            assert_eq!(parsed.origin(), expected_origin, "{raw}");
        }

        for rejected in [
            "http://bunsho.int.momoi.cloud",
            "http://localhost.evil.test",
            "https://bunsho.int.momoi.cloud/path",
            "https://bunsho.int.momoi.cloud?query=1",
            "https://bunsho.int.momoi.cloud#frag",
            "https://user@bunsho.int.momoi.cloud",
            "https://@bunsho.int.momoi.cloud",
            "https://bunsho.int.momoi.cloud:abc",
            "https://bunsho.int.momoi.cloud:99999",
            "https://bunsho.int.momoi.cloud:0",
            "ftp://localhost",
            "localhost:3000",
        ] {
            assert!(rejected.parse::<PublicUrl>().is_err(), "{rejected}");
        }
    }

    #[test]
    fn plain_http_cannot_listen_beyond_loopback() {
        let local: PublicUrl = "http://localhost:3000".parse().unwrap();
        for allowed in ["127.0.0.1:3000", "[::1]:3000"] {
            assert!(
                local.validate_listen(allowed.parse().unwrap()).is_ok(),
                "{allowed}"
            );
        }
        for rejected in ["0.0.0.0:3000", "[::]:3000", "192.168.1.10:3000"] {
            assert!(
                local.validate_listen(rejected.parse().unwrap()).is_err(),
                "{rejected}"
            );
        }

        let https: PublicUrl = "https://bunsho.int.momoi.cloud".parse().unwrap();
        for allowed in [
            "127.0.0.1:3000",
            "[::1]:3000",
            "0.0.0.0:3000",
            "[::]:3000",
            "192.168.1.10:3000",
        ] {
            assert!(
                https.validate_listen(allowed.parse().unwrap()).is_ok(),
                "{allowed}"
            );
        }
    }
}
