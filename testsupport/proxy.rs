//! A company's HTTP proxy, for tests: tunnels (`CONNECT`) and requests in absolute form, with or without a
//! sign-in. It finds every name on this machine, whatever its own resolver would say, and writes down what
//! it was asked.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Proxy {
    pub addr: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Proxy {
    /// A proxy on loopback that wants `sign_in` (the value of `Proxy-Authorization`), if any.
    pub fn start(sign_in: Option<&str>) -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, sign_in) = (Arc::clone(&seen), sign_in.map(str::to_string));
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let (log, sign_in) = (Arc::clone(&log), sign_in.clone());
                let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                    serve(client, sign_in.as_deref(), &log)
                });
            }
        });
        Proxy { addr, seen }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The first line of each request it got.
    pub fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

fn serve(mut client: TcpStream, sign_in: Option<&str>, log: &Mutex<Vec<String>>) -> Option<()> {
    client.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0u8];
        client.read_exact(&mut b).ok()?;
        head.push(b[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let line = head.lines().next()?.to_string();
    log.lock().unwrap().push(line.clone());
    let own = |l: &str| l.to_ascii_lowercase().starts_with("proxy-");
    let given = head.lines().find_map(|l| l.strip_prefix("Proxy-Authorization: "));
    if sign_in.is_some() && given != sign_in {
        let no = "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"net\"\r\n\
                  Content-Length: 0\r\nConnection: close\r\n\r\n";
        return client.write_all(no.as_bytes()).ok();
    }
    let mut parts = line.split(' ');
    let (method, target) = (parts.next()?, parts.next()?);
    let mut server = if method == "CONNECT" {
        let port: u16 = target.rsplit_once(':')?.1.parse().ok()?;
        let Ok(server) = TcpStream::connect(("127.0.0.1", port)) else {
            let no = b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n";
            return client.write_all(no).ok();
        };
        client
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .ok()?;
        server
    } else {
        let (at, path) = target.strip_prefix("http://")?.split_once('/')?;
        let port = at.rsplit_once(':').map_or(Some(80), |(_, p)| p.parse().ok())?;
        let mut server = TcpStream::connect(("127.0.0.1", port)).ok()?;
        let rest: Vec<&str> = head.split("\r\n").skip(1).filter(|l| !own(l)).collect();
        let asked = format!("{method} /{path} HTTP/1.1\r\n{}", rest.join("\r\n"));
        server.write_all(asked.as_bytes()).ok()?;
        server
    };
    let (mut up, mut down) = (client.try_clone().ok()?, server.try_clone().ok()?);
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut up, &mut down);
        let _ = down.shutdown(std::net::Shutdown::Write);
    });
    let _ = std::io::copy(&mut server, &mut client);
    client.shutdown(std::net::Shutdown::Both).ok()
}
