//! One JBoss Remoting socket: a Java object stream in each direction, carrying
//! version-prefixed messages.
//!
//! Each message is `oos.write(22)` (→ `TC_BLOCKDATA 01 16`), `oos.reset()`
//! (→ `TC_RESET`), `oos.writeObject(msg)`, flush. A server closing a pooled
//! connection writes the byte 254 instead of a version.

use javaser::{Error as SerError, ObjectReader, ObjectWriter, Value};
use std::io::{BufReader, BufWriter};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

pub const VERSION_2_2: u8 = 22;
pub const CLOSING: u8 = 254;

#[derive(Debug, thiserror::Error)]
pub enum ConnError {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization: {0}")]
    Ser(#[from] SerError),
    #[error("peer closed the connection")]
    Closed,
    #[error("unsupported wire version {0}")]
    Version(u8),
    #[error("unexpected message: {0}")]
    Protocol(String),
}

impl ConnError {
    pub fn is_closed(&self) -> bool {
        match self {
            ConnError::Closed => true,
            ConnError::Ser(e) => e.is_eof(),
            ConnError::Io(e) => matches!(
                e.kind(),
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
            ),
            _ => false,
        }
    }
}

pub struct Conn {
    stream: TcpStream,
    reader: ObjectReader<BufReader<TcpStream>>,
    writer: ObjectWriter<BufWriter<TcpStream>>,
}

impl Conn {
    /// Connect to `addr` and exchange stream headers.
    pub fn connect(addr: impl ToSocketAddrs, timeout: Duration) -> Result<Conn, ConnError> {
        let mut last = None;
        for a in addr.to_socket_addrs()? {
            match TcpStream::connect_timeout(&a, timeout) {
                Ok(s) => return Conn::handshake(s),
                Err(e) => last = Some(e),
            }
        }
        Err(last.map(ConnError::Io).unwrap_or(ConnError::Closed))
    }

    /// Wrap an established socket (either side) and exchange stream headers.
    /// Both peers write their header before reading the other's, so this never deadlocks.
    pub fn handshake(stream: TcpStream) -> Result<Conn, ConnError> {
        stream.set_nodelay(true)?;
        let mut writer = ObjectWriter::new(BufWriter::new(stream.try_clone()?))?;
        writer.flush()?;
        let reader = ObjectReader::new(BufReader::new(stream.try_clone()?))?;
        Ok(Conn { stream, reader, writer })
    }

    pub fn peer_addr(&self) -> Option<SocketAddr> {
        self.stream.peer_addr().ok()
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.stream.local_addr().ok()
    }

    pub fn set_read_timeout(&self, t: Option<Duration>) -> std::io::Result<()> {
        self.stream.set_read_timeout(t)
    }

    pub fn try_clone_stream(&self) -> std::io::Result<TcpStream> {
        self.stream.try_clone()
    }

    /// Send one message.
    pub fn send(&mut self, msg: &Value) -> Result<(), ConnError> {
        self.writer.write_block(&[VERSION_2_2]);
        self.writer.reset()?;
        self.writer.write_object(msg)?;
        self.writer.flush()?;
        Ok(())
    }

    /// Receive one message. `Err(Closed)` on EOF or the CLOSING marker.
    pub fn recv(&mut self) -> Result<Value, ConnError> {
        let version = match self.reader.read_block_byte() {
            Ok(v) => v,
            Err(e) if e.is_eof() => return Err(ConnError::Closed),
            Err(e) => return Err(e.into()),
        };
        match version {
            VERSION_2_2 | 1 | 2 => Ok(self.reader.read_object()?),
            CLOSING => Err(ConnError::Closed),
            v => Err(ConnError::Version(v)),
        }
    }

    /// Tell a client we are dropping this pooled connection (what ServerSocketWrapper.close does).
    pub fn send_closing(&mut self) {
        self.writer.write_block(&[CLOSING, CLOSING]);
        let _ = self.writer.flush();
    }

    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}
