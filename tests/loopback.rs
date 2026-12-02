use fast_rs::Error;
use fast_rs::cli::Options;
use fast_rs::discovery::{FULL_SIZE, Target, discover_from};
use fast_rs::engine::{Direction, INITIAL, MIN_TIME, measure, unloaded};
use fast_rs::http_client::{Transfer, probe};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::thread;
use std::time::{Duration, Instant};
use ureq::Agent;

fn read_http_head(reader: &mut impl BufRead) -> Option<(String, Option<usize>)> {
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return None;
    }
    let mut content_length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse::<usize>().ok();
        }
    }
    Some((request_line, content_length))
}

#[test]
fn discovery_discovers_targets_over_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let site = format!("http://{addr}");
    let api = format!("http://{addr}/api");
    let server = thread::spawn(move || {
        for expected_prefix in [
            "GET / ",
            "GET /js/app-deadbeef.js ",
            "GET /api?https=false&token=tok123&urlCount=2 ",
            "GET / ",
            "GET /js/app-deadbeef.js ",
            "GET /api?https=true&token=tok123&urlCount=1 ",
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let (line, _) = read_http_head(&mut BufReader::new(&stream)).unwrap();
            assert!(line.starts_with(expected_prefix), "got {line:?}");
            let body = if line.starts_with("GET / ") {
                "<script src='/js/app-deadbeef.js'></script>".to_string()
            } else if line.starts_with("GET /js/") {
                "{token:'tok123'}".to_string()
            } else {
                format!(
                    r#"{{"client":{{"isp":"Mock ISP"}},"targets":[{{"url":"http://{addr}/speedtest","location":{{"city":"Lab","country":"ID"}}}}]}}"#
                )
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });

    let agent: Agent = Agent::config_builder().proxy(None).build().into();
    let found = discover_from(&agent, &site, &api, false, 2).unwrap();
    assert_eq!(found.client.isp.as_deref(), Some("Mock ISP"));
    assert_eq!(found.targets.len(), 1);
    assert_eq!(
        found.targets[0].transfer_url(1),
        format!("http://{addr}/speedtest/range/0-0")
    );

    let err = discover_from(&agent, &site, &api, true, 1).err().unwrap();
    assert!(matches!(err, Error::Discovery(_)));
    server.join().unwrap();
}

#[test]
fn http_client_loopback_checks_wire_requests_and_counters() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/speedtest", socket.local_addr().unwrap());
    let server = thread::spawn(move || {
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
            let (line, content_length) = read_http_head(&mut reader).unwrap();
            assert!(line.starts_with(&format!("{method} /speedtest ")));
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
    let agent: Agent = Agent::config_builder().proxy(None).build().into();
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
fn http_client_active_stream_exceeding_stall_timeout_succeeds() {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/speedtest", socket.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = socket.accept().unwrap();
        let _ = read_http_head(&mut BufReader::new(&stream));
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        for chunk in [b"abc", b"def", b"ghi"] {
            thread::sleep(Duration::from_millis(1450));
            stream.write_all(chunk).unwrap();
            stream.flush().unwrap();
        }
    });
    let agent: Agent = Agent::config_builder().proxy(None).build().into();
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
fn engine_measures_one_worker_through_ramp_and_steady_on_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let target = Target {
        url: format!("http://{addr}/speedtest"),
        location: None,
    };
    let agent: Agent = Agent::config_builder().proxy(None).build().into();
    let done = AtomicBool::new(false);
    let result = thread::scope(|scope| {
        let done = &done;
        scope.spawn(move || {
            for conn in listener.incoming() {
                let mut conn = conn.unwrap();
                if done.load(Relaxed) {
                    break;
                }
                conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let Some((line, _)) = read_http_head(&mut BufReader::new(&conn)) else {
                    continue;
                };
                let length = if line.starts_with("GET ") {
                    let path = line.split_whitespace().nth(1).unwrap();
                    let bytes = path
                        .split_once("0-")
                        .map_or(FULL_SIZE, |(_, end)| end.parse::<usize>().unwrap() + 1);
                    // Shape the fixture to about 2 Mbit/s.
                    thread::sleep(Duration::from_secs_f64(bytes as f64 / 250_000.0));
                    bytes
                } else {
                    0
                };
                let _ = write!(
                    conn,
                    "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                );
                let _ = io::copy(&mut io::repeat(1).take(length as u64), &mut conn);
            }
        });
        let targets = [target];
        let options = Options {
            duration: MIN_TIME,
            connections: 1,
            ..Options::default()
        };
        let mut max_workers = 0;
        let phase_agent: Agent = Agent::config_builder().proxy(None).build().into();
        let result = unloaded(&agent, &targets).and_then(|(target, _)| {
            measure(
                phase_agent,
                &targets,
                target,
                &options,
                Direction::Download,
                |p| max_workers = max_workers.max(p.workers),
            )
        });
        done.store(true, Relaxed);
        let _ = TcpStream::connect(addr);
        (result, max_workers)
    });
    let phase = result.0.unwrap();
    assert_eq!(result.1, 1);
    assert!(phase.mbps > 0. && phase.loaded_ms > 0. && phase.bytes > INITIAL as u64);
}

#[test]
fn engine_measures_upload_promptly_when_response_stalls_on_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let target = Target {
        url: format!("http://{addr}/speedtest"),
        location: None,
    };
    let done = Arc::new(AtomicBool::new(false));
    let server_done = Arc::clone(&done);
    let server = thread::spawn(move || {
        let mut held = Vec::new();
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            if server_done.load(Relaxed) {
                break;
            }
            conn.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            let mut reader = BufReader::new(&mut conn);
            let Some((_, len)) = read_http_head(&mut reader) else {
                continue;
            };
            let content_length = len.unwrap_or(0);
            let _ = io::copy(&mut reader.take(content_length as u64), &mut io::sink());
            if content_length <= INITIAL {
                let _ = write!(
                    conn,
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            } else {
                // Hold stalled upload connections open without answering.
                held.push(conn);
            }
        }
    });
    let phase_agent: Agent = Agent::config_builder().proxy(None).build().into();
    let options = Options {
        duration: Duration::from_secs(1),
        connections: 1,
        upload: true,
        ..Options::default()
    };
    let started = Instant::now();
    let phase = measure(
        phase_agent,
        &[target],
        0,
        &options,
        Direction::Upload,
        |_| {},
    )
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(phase.mbps > 0. && phase.loaded_ms > 0. && phase.bytes >= INITIAL as u64);
    done.store(true, Relaxed);
    let _ = TcpStream::connect(addr);
    server.join().unwrap();
}
