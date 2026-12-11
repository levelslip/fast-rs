use crate::{Error, Result};
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Body, RequestBuilder, SendBody, http::Response};

const STALL_TIMEOUT: Duration = Duration::from_secs(4);
const FLUSH_BYTES: u64 = 256 * 1024;
const FLUSH_INTERVAL: Duration = Duration::from_millis(50);
pub const BUFFER_SIZE: usize = 128 * 1024;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[allow(deprecated)]
fn install_rustls_crypto_provider() {
    // Ring keeps the Linux binary within the size budget; it does not support
    // post-quantum algorithms.
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn tls_config() -> TlsConfig {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let config = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let config = {
        install_rustls_crypto_provider();
        TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::WebPki)
            .build()
    };

    config
}

pub fn agent(connections: usize) -> Agent {
    Agent::config_builder()
        .tls_config(tls_config())
        .timeout_global(Some(Duration::from_secs(10)))
        .max_idle_connections(connections + 2)
        .max_idle_connections_per_host(connections + 1)
        .build()
        .into()
}

// OCA replies to probes and uploads with an empty body. Drain short responses
// so that the next probe can reuse the connection.
fn drain(response: &mut Response<Body>) -> Result<()> {
    io::copy(
        &mut response.body_mut().with_config().limit(64 * 1024).reader(),
        &mut io::sink(),
    )?;
    Ok(())
}

fn success(response: Response<Body>) -> Result<Response<Body>> {
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(Error::Transfer(format!(
            "target returned HTTP {}",
            response.status()
        )))
    }
}

pub fn probe(agent: &Agent, url: &str, timeout: Duration) -> Result<f64> {
    let start = Instant::now();
    let mut response = success(
        agent
            .post(url)
            .header("Content-Length", "0")
            .config()
            .max_redirects(0)
            .timeout_global(Some(timeout))
            .build()
            .send_empty()?,
    )?;
    let milliseconds = start.elapsed().as_secs_f64() * 1000.0;
    drain(&mut response)?;
    Ok(milliseconds)
}

const UPLOAD_FILL_BYTE: u8 = 0xa5;

struct RepeatBufferReader<'a> {
    remaining: usize,
    running: &'a AtomicBool,
}

impl Read for RepeatBufferReader<'_> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if !self.running.load(Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "phase ended",
            ));
        }
        let n = output.len().min(self.remaining);
        output[..n].fill(UPLOAD_FILL_BYTE);
        self.remaining -= n;
        Ok(n)
    }
}

pub struct Transfer<'a> {
    pub agent: &'a Agent,
    pub bytes: &'a AtomicU64,
    pub running: &'a AtomicBool,
    pub deadline: Instant,
}

impl Transfer<'_> {
    pub fn time_left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    pub fn active(&self) -> bool {
        self.running.load(Relaxed) && !self.time_left().is_zero()
    }

    fn configure<B>(&self, request: RequestBuilder<B>) -> RequestBuilder<B> {
        let remaining = self.time_left();
        let stall = remaining.min(STALL_TIMEOUT);
        request
            .config()
            .max_redirects(0)
            .timeout_global(Some(remaining))
            .timeout_connect(Some(stall))
            .timeout_send_request(Some(stall))
            .timeout_recv_response(Some(stall))
            .timeout_per_read(Some(stall))
            .timeout_per_write(Some(stall))
            .build()
    }

    pub fn download(&self, url: &str, size: usize, buf: &mut [u8]) -> Result<()> {
        let mut response = success(
            self.configure(self.agent.get(url).header("Accept-Encoding", "identity"))
                .call()?,
        )?;
        let mut reader = response.body_mut().as_reader();
        let mut received = 0;
        let mut pending = 0u64;
        let mut next_flush = Instant::now() + FLUSH_INTERVAL;
        let mut completed_in_phase = true;
        while self.running.load(Relaxed) {
            let n = match reader.read(buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    if pending > 0 {
                        self.bytes.fetch_add(pending, Relaxed);
                    }
                    return Err(e.into());
                }
            };
            received += n;
            if received > size {
                return Err(Error::Transfer(
                    "target sent more bytes than requested".into(),
                ));
            }
            let now = Instant::now();
            if !self.running.load(Relaxed) || now >= self.deadline {
                completed_in_phase = false;
                break;
            }
            pending += n as u64;
            if pending >= FLUSH_BYTES || now >= next_flush {
                self.bytes.fetch_add(pending, Relaxed);
                pending = 0;
                next_flush = now + FLUSH_INTERVAL;
            }
        }
        if pending > 0 {
            self.bytes.fetch_add(pending, Relaxed);
        }
        if completed_in_phase && self.active() && received != size {
            return Err(Error::Transfer(format!(
                "incomplete download ({received}/{size} bytes)"
            )));
        }
        Ok(())
    }

    pub fn upload(&self, url: &str, size: usize) -> Result<()> {
        let mut reader = RepeatBufferReader {
            remaining: size,
            running: self.running,
        };
        let mut response = success(
            self.configure(
                self.agent
                    .post(url)
                    .header("Content-Type", "application/octet-stream")
                    .header("Content-Length", size.to_string()),
            )
            .send(SendBody::from_reader(&mut reader))?,
        )?;
        drain(&mut response)?;
        if reader.remaining != 0 {
            return Err(Error::Transfer(
                "target replied before receiving the upload".into(),
            ));
        }
        // Bytes supplied to the HTTP client may still be in its socket buffers.
        // Count a payload only after the server acknowledges the request.
        if self.active() {
            self.bytes.fetch_add(size as u64, Relaxed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_reader_is_bounded_and_exact() {
        let running = AtomicBool::new(true);
        const SAMPLE_SIZE: usize = 64 * 1024;
        for size in [0, 1, SAMPLE_SIZE, SAMPLE_SIZE * 3 + 7] {
            let mut reader = RepeatBufferReader {
                remaining: size,
                running: &running,
            };
            let mut buf = [0; 4093];
            let mut total = 0;
            loop {
                let n = reader.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                assert!(buf[..n].iter().all(|&b| b == UPLOAD_FILL_BYTE));
                total += n;
            }
            assert_eq!(total, size);
        }
    }
}
