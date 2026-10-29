//! Blocking connection primitives: TCP + framing, server list ping, and the login sequence.

use crate::auth::{self, Account};
use mc_platform::{Level, Platform};
use mc_protocol::crypto::{self, rsa::RsaPublicKey};
use mc_protocol::json::Json;
use mc_protocol::packets::{handshake, login, status, Packet};
use mc_protocol::{text, FrameReader, FrameWriter, ProtoError, RawPacket, PROTOCOL_VERSION};
use std::fmt;
use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum ClientError {
    Io(io::Error),
    Proto(ProtoError),
    /// The server ended the session with a reason.
    Kicked(String),
    Auth(String),
    Unexpected(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::Io(e) => write!(f, "I/O error: {e}"),
            ClientError::Proto(e) => write!(f, "protocol error: {e}"),
            ClientError::Kicked(r) => write!(f, "{r}"),
            ClientError::Auth(r) => write!(f, "authentication failed: {r}"),
            ClientError::Unexpected(r) => write!(f, "unexpected: {r}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(e: io::Error) -> Self {
        ClientError::Io(e)
    }
}

impl From<ProtoError> for ClientError {
    fn from(e: ProtoError) -> Self {
        ClientError::Proto(e)
    }
}

pub type Result<T> = std::result::Result<T, ClientError>;

/// A TCP connection with framing state. Single-owner; split it for the play loop.
pub struct Conn {
    pub stream: TcpStream,
    pub reader: FrameReader,
    pub writer: FrameWriter,
}

impl Conn {
    pub fn connect(host: &str, port: u16, timeout: Duration) -> Result<Conn> {
        let mut last_err = None;
        for addr in (host, port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&addr, timeout) {
                Ok(stream) => {
                    stream.set_nodelay(true)?;
                    return Ok(Conn {
                        stream,
                        reader: FrameReader::new(),
                        writer: FrameWriter::new(),
                    });
                }
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err
            .unwrap_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "host resolved to no addresses")
            })
            .into())
    }

    pub fn send<P: Packet>(&mut self, p: &P) -> Result<()> {
        self.writer
            .write_packet(&mut self.stream, P::ID, &p.to_body())?;
        Ok(())
    }

    pub fn recv(&mut self) -> Result<RawPacket> {
        Ok(self.reader.read_packet(&mut self.stream)?)
    }

    fn handshake(&mut self, host: &str, port: u16, next_state: i32) -> Result<()> {
        self.send(&handshake::Handshake {
            protocol_version: PROTOCOL_VERSION,
            server_address: host.to_owned(),
            server_port: port,
            next_state,
        })
    }
}

#[derive(Debug, Clone)]
pub struct ServerStatus {
    pub json: String,
    pub version_name: String,
    pub protocol: i32,
    pub online: i64,
    pub max: i64,
    pub motd: String,
    pub ping: Duration,
}

/// Server list ping (status state).
pub fn query_status(host: &str, port: u16, timeout: Duration) -> Result<ServerStatus> {
    let mut c = Conn::connect(host, port, timeout)?;
    c.stream.set_read_timeout(Some(timeout))?;
    c.handshake(host, port, handshake::NEXT_STATUS)?;
    c.send(&status::StatusRequest)?;
    let p = c.recv()?;
    let json = match status::Clientbound::decode(p.id, &p.body)? {
        status::Clientbound::StatusResponse(r) => r.json,
        other => {
            return Err(ClientError::Unexpected(format!(
                "expected status response, got {other:?}"
            )))
        }
    };
    let sent = Instant::now();
    c.send(&status::PingRequest(0x5EED))?;
    let p = c.recv()?;
    let ping = sent.elapsed();
    match status::Clientbound::decode(p.id, &p.body)? {
        status::Clientbound::PongResponse(status::PongResponse(0x5EED)) => {}
        other => return Err(ClientError::Unexpected(format!("bad pong: {other:?}"))),
    }
    let v = Json::parse(&json)?;
    let num = |a: &str, b: &str| {
        v.get(a)
            .and_then(|x| x.get(b))
            .and_then(Json::as_f64)
            .unwrap_or(-1.0)
    };
    Ok(ServerStatus {
        version_name: v
            .get("version")
            .and_then(|x| x.get("name"))
            .and_then(Json::as_str)
            .unwrap_or("?")
            .to_owned(),
        protocol: num("version", "protocol") as i32,
        online: num("players", "online") as i64,
        max: num("players", "max") as i64,
        motd: v
            .get("description")
            .map(text::json_to_plain)
            .unwrap_or_default(),
        json,
        ping,
    })
}

#[derive(Debug, Clone)]
pub struct LoginResult {
    pub uuid: u128,
    pub username: String,
    pub compression: Option<i32>,
    pub encrypted: bool,
}

/// Handshake + login state. On success the server has sent Login Success and we have
/// replied with Login Acknowledged, so the connection is in the configuration state.
pub fn login(
    c: &mut Conn,
    host: &str,
    port: u16,
    account: &Account,
    platform: &dyn Platform,
    translator: Option<&crate::session::Translator>,
) -> Result<LoginResult> {
    c.handshake(host, port, handshake::NEXT_LOGIN)?;
    c.send(&login::LoginStart {
        name: account.name().to_owned(),
        uuid: account.uuid(),
    })?;
    let mut result = LoginResult {
        uuid: 0,
        username: String::new(),
        compression: None,
        encrypted: false,
    };
    loop {
        let p = c.recv()?;
        match login::Clientbound::decode(p.id, &p.body)? {
            login::Clientbound::Disconnect(d) => {
                return Err(ClientError::Kicked(text::json_str_to_plain_with(
                    &d.reason,
                    translator.map(|t| t.as_fn()),
                )))
            }
            login::Clientbound::SetCompression(login::SetCompression(t)) => {
                platform.log(Level::Debug, &format!("compression threshold {t}"));
                c.reader.set_compression(t);
                c.writer.set_compression(t);
                result.compression = Some(t);
            }
            login::Clientbound::EncryptionRequest(req) => {
                let secret = crypto::shared_secret()?;
                let key = RsaPublicKey::from_spki_der(&req.public_key)?;
                match account {
                    Account::Online { uuid, access_token, .. } => {
                        let http = platform
                            .http()
                            .ok_or_else(|| ClientError::Auth("this build has no HTTPS client for online mode".into()))?;
                        let hash = crypto::server_hash(&req.server_id, &secret, &req.public_key);
                        auth::join_server(http, access_token, *uuid, &hash).map_err(ClientError::Auth)?;
                    }
                    Account::Offline { .. } => platform.log(
                        Level::Warn,
                        "server is in online mode; continuing encryption without a session join (expect a kick)",
                    ),
                }
                c.send(&login::EncryptionResponse {
                    shared_secret: key.encrypt_pkcs1v15(&secret)?,
                    verify_token: key.encrypt_pkcs1v15(&req.verify_token)?,
                })?;
                c.reader.enable_encryption(&secret);
                c.writer.enable_encryption(&secret);
                result.encrypted = true;
                platform.log(
                    Level::Debug,
                    &format!("encryption enabled ({}-bit RSA)", key.n.bits()),
                );
            }
            login::Clientbound::PluginRequest(req) => {
                platform.log(
                    Level::Debug,
                    &format!("login plugin request on {} (declined)", req.channel),
                );
                c.send(&login::LoginPluginResponse {
                    message_id: req.message_id,
                    data: None,
                })?;
            }
            login::Clientbound::LoginSuccess(s) => {
                result.uuid = s.uuid;
                result.username = s.username;
                c.send(&login::LoginAcknowledged)?;
                return Ok(result);
            }
            login::Clientbound::Unknown { id, len } => {
                platform.log(
                    Level::Warn,
                    &format!("unknown login packet 0x{id:02X} ({len} bytes)"),
                );
            }
        }
    }
}
