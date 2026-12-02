use crate::Result;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use ureq::{Agent, Body, RequestBuilder, SendBody, http::Response};

const STALL_TIMEOUT: Duration = Duration::from_secs(4);
const FLUSH_BYTES: u64 = 256 * 1024;
const FLUSH_INTERVAL: Duration = Duration::from_millis(50);
pub const BUFFER_SIZE: usize = 128 * 1024;

pub fn agent(connections: usize) -> Agent {
    Agent::config_builder()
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
        Err(format!("target returned HTTP {}", response.status()).into())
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
                return Err("target sent more bytes than requested".into());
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
            return Err(format!("incomplete download ({received}/{size} bytes)").into());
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
            return Err("target replied before receiving the upload".into());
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
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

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

    #[test]
    fn loopback_checks_wire_requests_and_counters() {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/speedtest", socket.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for (method, len, body) in [
                ("POST", Some(0), ""),
                ("GET", None, "abcd"),
                ("POST", Some(70000), ""),
                ("POST", Some(8), ""),
            ] {
                let (mut stream, _) = socket.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(&format!("{method} /speedtest ")));
                let mut content_length = None;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((key, value)) = line.split_once(':')
                        && key.eq_ignore_ascii_case("content-length")
                    {
                        content_length = Some(value.trim().parse::<usize>().unwrap());
                    }
                }
                assert_eq!(content_length, len);
                if let Some(n) = len {
                    let mut payload = vec![0; n];
                    reader.read_exact(&mut payload).unwrap();
                    assert!(payload.iter().all(|&v| v == 0xa5));
                }
                let status = if len == Some(8) {
                    "503 Unavailable"
                } else {
                    "200 OK"
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let agent = Agent::config_builder().proxy(None).build().into();
        let tx = Transfer {
            agent: &agent,
            bytes: &AtomicU64::new(0),
            running: &AtomicBool::new(true),
            deadline: Instant::now() + Duration::from_secs(4),
        };
        assert!(probe(&agent, &url, Duration::from_secs(2)).unwrap() > 0.);
        let mut buf = [0; 3];
        tx.download(&url, 4, &mut buf).unwrap();
        assert_eq!(tx.bytes.load(Relaxed), 4);
        tx.upload(&url, 70000).unwrap();
        assert_eq!(tx.bytes.load(Relaxed), 70004);
        assert!(tx.upload(&url, 8).is_err());
        assert_eq!(tx.bytes.load(Relaxed), 70004);
        server.join().unwrap();
    }

    #[test]
    fn active_stream_exceeding_stall_timeout_succeeds() {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/speedtest", socket.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = socket.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                line.clear();
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            for chunk in [b"abc", b"def", b"ghi"] {
                std::thread::sleep(Duration::from_millis(1450));
                stream.write_all(chunk).unwrap();
                stream.flush().unwrap();
            }
        });
        let agent = Agent::config_builder().proxy(None).build().into();
        let tx = Transfer {
            agent: &agent,
            bytes: &AtomicU64::new(0),
            running: &AtomicBool::new(true),
            deadline: Instant::now() + Duration::from_secs(8),
        };
        let mut buf = [0; 4];
        tx.download(&url, 9, &mut buf).unwrap();
        assert_eq!(tx.bytes.load(Relaxed), 9);
        server.join().unwrap();
    }

    #[test]
    fn shutdown_interrupts_stalled_upload_without_waiting_timeout() {
        use std::sync::mpsc;

        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/speedtest", socket.local_addr().unwrap());
        let (ready_tx, ready_rx) = mpsc::channel();
        let (stop_tx, stop_rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = socket.accept().unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                line.clear();
            }
            let mut payload = [0; 1024];
            reader.read_exact(&mut payload).unwrap();
            let _ = ready_tx.send(());
            let _ = stop_rx.recv();
        });
        let agent: Agent = Agent::config_builder().proxy(None).build().into();
        let bytes = AtomicU64::new(0);
        let running = AtomicBool::new(true);
        let deadline = Instant::now() + Duration::from_secs(10);
        let tx = Transfer {
            agent: &agent,
            bytes: &bytes,
            running: &running,
            deadline,
        };
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| tx.upload(&url, 1024));
            ready_rx.recv().unwrap();
            let started = Instant::now();
            running.store(false, Relaxed);
            agent.clone().shutdown();
            assert!(worker.join().unwrap().is_err());
            assert!(started.elapsed() < Duration::from_secs(1));
            assert_eq!(bytes.load(Relaxed), 0);
        });
        let _ = stop_tx.send(());
        server.join().unwrap();
    }
}
