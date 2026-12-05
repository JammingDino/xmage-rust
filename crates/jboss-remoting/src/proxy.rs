//! Outbound connections, optionally through a SOCKS5 or HTTP CONNECT proxy
//! (the Java client's "Network" preferences: `proxyType` NONE/SOCKS/HTTP).
//! Every socket the client opens — primary calls, the secondary control
//! connection and callback sockets — goes through [`Dialer::dial`].

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyKind {
    Socks5,
    Http,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxy {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    /// Empty = no authentication.
    pub user: String,
    pub password: String,
}

/// Opens TCP connections directly or through a proxy.
#[derive(Clone, Debug)]
pub struct Dialer {
    pub proxy: Option<Proxy>,
    pub timeout: Duration,
}

impl Dialer {
    pub fn direct(timeout: Duration) -> Self {
        Dialer { proxy: None, timeout }
    }

    /// Connect to `host:port`. Through a proxy, `host` is resolved by the proxy.
    pub fn dial(&self, host: &str, port: u16) -> io::Result<TcpStream> {
        match &self.proxy {
            None => connect_any((host, port), self.timeout),
            Some(p) => {
                let mut s = connect_any((p.host.as_str(), p.port), self.timeout)?;
                s.set_read_timeout(Some(self.timeout))?;
                match p.kind {
                    ProxyKind::Socks5 => socks5_handshake(&mut s, p, host, port)?,
                    ProxyKind::Http => http_connect(&mut s, p, host, port)?,
                }
                s.set_read_timeout(None)?;
                Ok(s)
            }
        }
    }
}

fn connect_any(addr: impl ToSocketAddrs, timeout: Duration) -> io::Result<TcpStream> {
    let mut last = None;
    for a in addr.to_socket_addrs()? {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => {
                s.set_nodelay(true).ok();
                return Ok(s);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no address")))
}

fn proxy_err(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionRefused, format!("proxy: {}", msg.into()))
}

/// RFC 1928 CONNECT with a domain-name target; RFC 1929 user/password auth.
fn socks5_handshake(s: &mut TcpStream, p: &Proxy, host: &str, port: u16) -> io::Result<()> {
    let auth = !p.user.is_empty();
    if auth {
        s.write_all(&[5, 2, 0, 2])?;
    } else {
        s.write_all(&[5, 1, 0])?;
    }
    let mut r = [0u8; 2];
    s.read_exact(&mut r)?;
    if r[0] != 5 {
        return Err(proxy_err("not a SOCKS5 proxy"));
    }
    match r[1] {
        0 => {}
        2 if auth => {
            let (u, pw) = (p.user.as_bytes(), p.password.as_bytes());
            if u.len() > 255 || pw.len() > 255 {
                return Err(proxy_err("user or password too long"));
            }
            let mut m = vec![1, u.len() as u8];
            m.extend_from_slice(u);
            m.push(pw.len() as u8);
            m.extend_from_slice(pw);
            s.write_all(&m)?;
            s.read_exact(&mut r)?;
            if r[1] != 0 {
                return Err(proxy_err("SOCKS5 authentication failed"));
            }
        }
        _ => return Err(proxy_err("SOCKS5 proxy wants an authentication method we don't offer")),
    }
    let h = host.as_bytes();
    if h.len() > 255 {
        return Err(proxy_err("host name too long"));
    }
    let mut req = vec![5, 1, 0, 3, h.len() as u8];
    req.extend_from_slice(h);
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req)?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head)?;
    if head[1] != 0 {
        let why = match head[1] {
            1 => "general failure",
            2 => "not allowed by ruleset",
            3 => "network unreachable",
            4 => "host unreachable",
            5 => "connection refused",
            6 => "TTL expired",
            7 => "command not supported",
            8 => "address type not supported",
            _ => "unknown error",
        };
        return Err(proxy_err(format!("SOCKS5 connect to {host}:{port} failed: {why}")));
    }
    let skip = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l)?;
            l[0] as usize
        }
        _ => return Err(proxy_err("bad SOCKS5 reply")),
    };
    let mut rest = vec![0u8; skip + 2];
    s.read_exact(&mut rest)?;
    Ok(())
}

fn http_connect(s: &mut TcpStream, p: &Proxy, host: &str, port: u16) -> io::Result<()> {
    let mut req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
    if !p.user.is_empty() {
        let token = base64(format!("{}:{}", p.user, p.password).as_bytes());
        req.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes())?;
    // Read the response head one byte at a time: the tunnelled server may start
    // talking (JBoss writes its stream header at once), so never read past it.
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && !head.ends_with(b"\n\n") {
        if s.read(&mut b)? == 0 {
            return Err(proxy_err("proxy closed the connection"));
        }
        head.push(b[0]);
        if head.len() > 16 * 1024 {
            return Err(proxy_err("CONNECT response too long"));
        }
    }
    let head = String::from_utf8_lossy(&head);
    let status = head.lines().next().unwrap_or("").to_string();
    let code: u16 = status.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    if !(200..300).contains(&code) {
        return Err(proxy_err(format!("HTTP CONNECT to {host}:{port} failed: {}", status.trim())));
    }
    Ok(())
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(super::base64(b"Aladdin:open sesame"), "QWxhZGRpbjpvcGVuIHNlc2FtZQ==");
        assert_eq!(super::base64(b"ab"), "YWI=");
    }

    use super::*;
    use std::net::TcpListener;

    /// Minimal no-auth SOCKS5 proxy for one connection, piping both ways.
    fn one_shot_socks5() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut b = [0u8; 3];
            c.read_exact(&mut b).unwrap();
            c.write_all(&[5, 0]).unwrap();
            let mut h = [0u8; 5];
            c.read_exact(&mut h).unwrap();
            let mut name = vec![0u8; h[4] as usize];
            c.read_exact(&mut name).unwrap();
            let mut pb = [0u8; 2];
            c.read_exact(&mut pb).unwrap();
            let target = format!("{}:{}", String::from_utf8(name).unwrap(), u16::from_be_bytes(pb));
            let up = TcpStream::connect(target).unwrap();
            c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            let (mut c2, mut up2) = (c.try_clone().unwrap(), up.try_clone().unwrap());
            let mut up = up;
            std::thread::spawn(move || {
                let _ = io::copy(&mut c2, &mut up);
            });
            let _ = io::copy(&mut up2, &mut c);
        });
        port
    }

    #[test]
    fn http_connect_reaches_target_and_keeps_early_bytes() {
        let tport = 4242;
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let pport = proxy.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut c, _) = proxy.accept().unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                c.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            let head = String::from_utf8(head).unwrap();
            assert!(head.starts_with(&format!("CONNECT localhost:{tport} HTTP/1.1")), "{head}");
            assert!(head.contains("Proxy-Authorization: Basic dTpw"), "{head}");
            // Response head and the tunnelled server's first bytes in ONE write.
            c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\nhi").unwrap();
            let mut x = [0u8; 2];
            c.read_exact(&mut x).unwrap();
            assert_eq!(&x, b"ok");
        });
        let d = Dialer {
            proxy: Some(Proxy { kind: ProxyKind::Http, host: "127.0.0.1".into(), port: pport, user: "u".into(), password: "p".into() }),
            timeout: Duration::from_secs(5),
        };
        let mut s = d.dial("localhost", tport).unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"hi");
        s.write_all(b"ok").unwrap();
    }

    #[test]
    fn socks5_reaches_target() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let tport = target.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = target.accept().unwrap();
            s.write_all(b"hi").unwrap();
        });
        let pport = one_shot_socks5();
        let d = Dialer {
            proxy: Some(Proxy { kind: ProxyKind::Socks5, host: "127.0.0.1".into(), port: pport, user: String::new(), password: String::new() }),
            timeout: Duration::from_secs(5),
        };
        let mut s = d.dial("localhost", tport).unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"hi");
    }
}
