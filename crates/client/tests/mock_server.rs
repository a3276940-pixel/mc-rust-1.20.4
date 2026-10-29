//! End-to-end tests against an in-process fake server that speaks the server side of
//! protocol 765 using the same codec: handshake, encryption, compression, configuration,
//! play, reconfiguration, unknown packets and disconnect.

use mc_client::auth::Account;
use mc_client::{Event, Session, SessionConfig};
use mc_platform::{HttpClient, HttpRequest, HttpResponse, Level, Platform};
use mc_protocol::crypto::rsa::{spki_der, unpad_pkcs1v15, BigUint};
use mc_protocol::crypto::server_hash;
use mc_protocol::json::Json;
use mc_protocol::nbt::Nbt;
use mc_protocol::packets::{config, handshake, login, play, status, Packet};
use mc_protocol::{FrameReader, FrameWriter, RawPacket};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

// 512-bit test key generated with `openssl genpkey` (test-only; small to keep debug builds fast).
const N: &str = "c29d709455d16644febf3099195747cd0efcb539f6247019c4ae1ed5707132af5d7106ee3a0e004a396344a4ac1534921041365544d4516eac1a7548bac90b6f";
const D: &str = "b12a7c4b3d58b45e48fea9f225e493e3b42a0f9ce55bc48560cc161bbe11fecd9892f0ccf4dddb07e0eaadc40c1bd1922cd5f263165acbdf6b77d27f64f03701";

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

struct ServerConn {
    s: TcpStream,
    r: FrameReader,
    w: FrameWriter,
}

impl ServerConn {
    fn send<P: Packet>(&mut self, p: &P) {
        self.w
            .write_packet(&mut self.s, P::ID, &p.to_body())
            .unwrap();
    }
    fn send_raw(&mut self, id: i32, body: &[u8]) {
        self.w.write_packet(&mut self.s, id, body).unwrap();
    }
    fn recv(&mut self) -> RawPacket {
        self.r.read_packet(&mut self.s).unwrap()
    }
    /// Read until a packet with P's id arrives, skipping others (e.g. periodic position updates).
    fn expect<P: Packet>(&mut self) -> P {
        eprintln!("[server] waiting for {}", std::any::type_name::<P>());
        for _ in 0..50 {
            let p = self.recv();
            if p.id == P::ID {
                return P::from_body(&p.body).unwrap();
            }
        }
        panic!("never received {}", std::any::type_name::<P>());
    }
}

#[derive(Default)]
struct TestPlatform {
    lines: Mutex<Vec<String>>,
    http: Option<FakeSessionServer>,
}

impl Platform for TestPlatform {
    fn log(&self, level: Level, msg: &str) {
        eprintln!("[client] {level} {msg}");
        self.lines.lock().unwrap().push(format!("{level} {msg}"));
    }
    fn http(&self) -> Option<&dyn HttpClient> {
        self.http.as_ref().map(|h| h as &dyn HttpClient)
    }
}

/// Records session-join requests and answers 204.
#[derive(Default)]
struct FakeSessionServer {
    requests: Mutex<Vec<HttpRequest>>,
}

impl HttpClient for FakeSessionServer {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        self.requests.lock().unwrap().push(req.clone());
        Ok(HttpResponse {
            status: 204,
            body: vec![],
        })
    }
}

fn registry_codec() -> Nbt {
    Nbt::Compound(vec![(
        "minecraft:dimension_type".into(),
        Nbt::Compound(vec![
            (
                "type".into(),
                Nbt::String("minecraft:dimension_type".into()),
            ),
            (
                "value".into(),
                Nbt::List(
                    10,
                    vec![Nbt::Compound(vec![
                        ("name".into(), Nbt::String("minecraft:overworld".into())),
                        ("id".into(), Nbt::Int(0)),
                        (
                            "element".into(),
                            Nbt::Compound(vec![
                                ("min_y".into(), Nbt::Int(-64)),
                                ("height".into(), Nbt::Int(384)),
                            ]),
                        ),
                    ])],
                ),
            ),
        ]),
    )])
}

struct ServerOptions {
    encrypt: bool,
    compression: Option<i32>,
}

/// Returns (server id hash the server expects, if encrypted).
fn run_server(listener: TcpListener, opts: ServerOptions) -> Option<String> {
    let (s, _) = listener.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut c = ServerConn {
        s,
        r: FrameReader::new(),
        w: FrameWriter::new(),
    };

    let hs = c.expect::<handshake::Handshake>();
    assert_eq!(hs.protocol_version, 765);
    assert_eq!(hs.next_state, handshake::NEXT_LOGIN);
    let start = c.expect::<login::LoginStart>();
    assert_eq!(start.name, "Tester");

    let mut expected_hash = None;
    if opts.encrypt {
        let der = spki_der(&unhex(N), &[1, 0, 1]);
        let token = vec![9, 8, 7, 6];
        c.send(&login::EncryptionRequest {
            server_id: "".into(),
            public_key: der.clone(),
            verify_token: token.clone(),
        });
        let resp = c.expect::<login::EncryptionResponse>();
        let (n, d) = (
            BigUint::from_be_bytes(&unhex(N)),
            BigUint::from_be_bytes(&unhex(D)),
        );
        let decrypt = |ct: &[u8]| BigUint::from_be_bytes(ct).modpow(&d, &n).to_be_bytes(64);
        let secret_block = decrypt(&resp.shared_secret);
        let secret: [u8; 16] = unpad_pkcs1v15(&secret_block).unwrap().try_into().unwrap();
        assert_eq!(unpad_pkcs1v15(&decrypt(&resp.verify_token)).unwrap(), token);
        expected_hash = Some(server_hash("", &secret, &der));
        c.r.enable_encryption(&secret);
        c.w.enable_encryption(&secret);
    }
    if let Some(t) = opts.compression {
        c.send(&login::SetCompression(t));
        c.r.set_compression(t);
        c.w.set_compression(t);
    }
    c.send(&login::LoginPluginRequest {
        message_id: 3,
        channel: "test:probe".into(),
        data: vec![1],
    });
    let pr = c.expect::<login::LoginPluginResponse>();
    assert_eq!(
        pr,
        login::LoginPluginResponse {
            message_id: 3,
            data: None
        }
    );
    c.send(&login::LoginSuccess {
        uuid: start.uuid,
        username: start.name.clone(),
        properties: vec![],
    });
    c.expect::<login::LoginAcknowledged>();

    // Configuration
    let info = c.expect::<config::SClientInformation>();
    assert_eq!(info.0.locale, "en_us");
    let brand = c.expect::<config::SPluginMessage>();
    assert_eq!(brand.0.channel, "minecraft:brand");
    c.send(&config::CPluginMessage(
        mc_protocol::packets::PluginMessage::brand("mock"),
    ));
    c.send(&config::FeatureFlags {
        flags: vec!["minecraft:vanilla".into()],
    });
    c.send(&config::RegistryData {
        codec: Some(registry_codec()),
    });
    c.send_raw(0x7E, &[1, 2, 3]); // unknown configuration packet
    c.send(&config::CKeepAlive(77));
    assert_eq!(c.expect::<config::SKeepAlive>(), config::SKeepAlive(77));
    c.send(&config::Ping(5));
    assert_eq!(c.expect::<config::Pong>(), config::Pong(5));
    c.send(&config::CAddResourcePack(config::AddResourcePack {
        uuid: 11,
        url: "http://example.invalid/pack.zip".into(),
        hash: String::new(),
        forced: false,
        prompt: None,
    }));
    let rp = c.expect::<config::SResourcePackResponse>();
    assert_eq!(
        rp.0,
        config::ResourcePackResponse {
            uuid: 11,
            result: config::PACK_DECLINED
        }
    );
    c.send(&config::FinishConfiguration);
    c.expect::<config::FinishConfigurationAck>();

    // Play
    c.send(&play::Login {
        entity_id: 42,
        hardcore: false,
        dimensions: vec!["minecraft:overworld".into()],
        max_players: 10,
        view_distance: 8,
        simulation_distance: 8,
        reduced_debug_info: false,
        enable_respawn_screen: true,
        limited_crafting: false,
        spawn: play::SpawnInfo {
            dimension_type: "minecraft:overworld".into(),
            dimension_name: "minecraft:overworld".into(),
            hashed_seed: 0,
            game_mode: 0,
            previous_game_mode: -1,
            is_debug: false,
            is_flat: false,
            death_location: None,
            portal_cooldown: 0,
        },
    });
    c.send(&play::SyncPosition {
        x: 8.5,
        y: 65.0,
        z: -3.5,
        yaw: 0.0,
        pitch: 0.0,
        flags: 0,
        teleport_id: 5,
    });
    assert_eq!(
        c.expect::<play::ConfirmTeleport>(),
        play::ConfirmTeleport(5)
    );
    let pr = c.expect::<play::SetPlayerPositionRotation>();
    assert_eq!((pr.x, pr.y, pr.z), (8.5, 65.0, -3.5));

    c.send(&play::ChunkBatchStart);
    let mut chunk = vec![0u8; 20_000];
    chunk[..8].copy_from_slice(&[0, 0, 0, 1, 0xFF, 0xFF, 0xFF, 0xFE]); // x=1, z=-2
    for (i, b) in chunk[8..].iter_mut().enumerate() {
        *b = (i % 13) as u8;
    }
    c.send_raw(play::ChunkData::ID, &chunk);
    c.send(&play::ChunkBatchFinished(1));
    let ack = c.expect::<play::ChunkBatchReceived>();
    assert!(ack.0 > 0.0);

    c.send_raw(0x70, &[0xAB; 100]); // update_advancements: not decoded, must not crash
    c.send_raw(play::Login::ID - 1, &[]); // update_light (0x28) with a bogus empty body: also unknown
    c.send(&play::SetHealth {
        health: 1.0,
        food: 2,
        saturation: 0.0,
    });
    c.send_raw(play::SetHealth::ID, &[0, 0]); // malformed known packet: logged, not fatal
    c.send(&play::CKeepAlive(1234));
    assert_eq!(c.expect::<play::SKeepAlive>(), play::SKeepAlive(1234));
    c.send(&play::Ping(9));
    assert_eq!(c.expect::<play::Pong>(), play::Pong(9));
    c.send(&play::SystemChat {
        content: Some(Nbt::String("hello from mock".into())),
        overlay: false,
    });
    c.send(&play::UnloadChunk { x: 1, z: -2 });

    // Server-initiated reconfiguration and back to play.
    c.send(&play::StartConfiguration);
    c.expect::<play::AcknowledgeConfiguration>();
    c.expect::<config::SClientInformation>();
    c.send(&config::FinishConfiguration);
    c.expect::<config::FinishConfigurationAck>();
    // Like vanilla, the server re-positions the player after reconfiguration.
    c.send(&play::SyncPosition {
        x: 8.5,
        y: 65.0,
        z: -3.5,
        yaw: 0.0,
        pitch: 0.0,
        flags: 0,
        teleport_id: 6,
    });
    assert_eq!(
        c.expect::<play::ConfirmTeleport>(),
        play::ConfirmTeleport(6)
    );

    // Idle long enough for at least one periodic position update (every 20 ticks).
    let pos = c.expect::<play::SetPlayerPosition>();
    assert_eq!((pos.x, pos.y, pos.z), (8.5, 65.0, -3.5));

    c.send(&play::Disconnect {
        reason: Some(Nbt::Compound(vec![(
            "text".into(),
            Nbt::String("bye".into()),
        )])),
    });
    thread::sleep(Duration::from_millis(100));
    expected_hash
}

fn collect_events(session: &Session) -> Vec<Event> {
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(e) = session.wait_event(Duration::from_millis(100)) {
            let done = matches!(e, Event::Disconnected { .. });
            events.push(e);
            if done {
                break;
            }
        }
    }
    events
}

fn check_events(events: &[Event], encrypted: bool, compression: Option<i32>) {
    let names: Vec<String> = events
        .iter()
        .map(|e| format!("{e:?}").chars().take(60).collect())
        .collect();
    let find = |pred: &dyn Fn(&Event) -> bool| {
        events
            .iter()
            .position(pred)
            .unwrap_or_else(|| panic!("missing event in {names:#?}"))
    };
    let li = find(
        &|e| matches!(e, Event::LoggedIn { encrypted: en, compression: co, .. } if *en == encrypted && *co == compression),
    );
    let reg = find(
        &|e| matches!(e, Event::Registries { codec } if codec.get("minecraft:dimension_type").is_some()),
    );
    let joined = find(&|e| matches!(e, Event::Joined { entity_id: 42, .. }));
    let tp = find(&|e| matches!(e, Event::Teleported { pos, .. } if *pos == [8.5, 65.0, -3.5]));
    let chunk = find(
        &|e| matches!(e, Event::ChunkLoaded { x: 1, z: -2, body } if body.len() == 20_000 && body[100] == (92 % 13) as u8),
    );
    let chat = find(&|e| matches!(e, Event::Chat { text, .. } if text == "hello from mock"));
    let unload = find(&|e| matches!(e, Event::ChunkUnloaded { x: 1, z: -2 }));
    let bye = find(&|e| matches!(e, Event::Disconnected { reason } if reason == "bye"));
    assert!(
        li < reg
            && reg < joined
            && joined < tp
            && tp < chunk
            && chunk < chat
            && chat < unload
            && unload < bye,
        "{names:#?}"
    );
}

#[test]
fn offline_plain() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        run_server(
            listener,
            ServerOptions {
                encrypt: false,
                compression: None,
            },
        )
    });
    let platform = Arc::new(TestPlatform::default());
    let session = Session::start(
        SessionConfig::new("127.0.0.1", port, Account::offline("Tester")),
        platform.clone(),
    );
    let events = collect_events(&session);
    assert_eq!(server.join().unwrap(), None);
    check_events(&events, false, None);
    let stats = session.stats();
    assert!(stats.unknown.contains_key(&("configuration", 0x7E)));
    assert!(stats.unknown.contains_key(&("play", 0x70)));
    assert_eq!(stats.decode_errors, 1, "the malformed SetHealth");
    assert!(stats.keep_alives >= 2);
}

#[test]
fn offline_encrypted_compressed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        run_server(
            listener,
            ServerOptions {
                encrypt: true,
                compression: Some(64),
            },
        )
    });
    let platform = Arc::new(TestPlatform::default());
    let session = Session::start(
        SessionConfig::new("127.0.0.1", port, Account::offline("Tester")),
        platform.clone(),
    );
    let events = collect_events(&session);
    assert!(server.join().unwrap().is_some());
    check_events(&events, true, Some(64));
    assert!(platform
        .lines
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.contains("online mode")));
}

#[test]
fn online_join_sends_correct_server_hash() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        run_server(
            listener,
            ServerOptions {
                encrypt: true,
                compression: Some(256),
            },
        )
    });
    let platform = Arc::new(TestPlatform {
        http: Some(FakeSessionServer::default()),
        ..Default::default()
    });
    let account = Account::Online {
        name: "Tester".into(),
        uuid: 0xabcdef,
        access_token: "tok".into(),
    };
    let session = Session::start(
        SessionConfig::new("127.0.0.1", port, account),
        platform.clone(),
    );
    let events = collect_events(&session);
    let expected_hash = server.join().unwrap().unwrap();
    check_events(&events, true, Some(256));

    let reqs = platform.http.as_ref().unwrap().requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url, mc_client::auth::SESSION_JOIN_URL);
    let body = Json::parse(std::str::from_utf8(&reqs[0].body).unwrap()).unwrap();
    assert_eq!(
        body.get("serverId").unwrap().as_str(),
        Some(expected_hash.as_str())
    );
    assert_eq!(
        body.get("selectedProfile").unwrap().as_str(),
        Some(format!("{:032x}", 0xabcdef).as_str())
    );
    assert_eq!(body.get("accessToken").unwrap().as_str(), Some("tok"));
}

#[test]
fn status_ping() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (s, _) = listener.accept().unwrap();
        let mut c = ServerConn {
            s,
            r: FrameReader::new(),
            w: FrameWriter::new(),
        };
        assert_eq!(
            c.expect::<handshake::Handshake>().next_state,
            handshake::NEXT_STATUS
        );
        c.expect::<status::StatusRequest>();
        c.send(&status::StatusResponse {
            json: r#"{"version":{"name":"1.20.4","protocol":765},"players":{"max":5,"online":1},"description":{"text":"Mock ","extra":["MOTD"]}}"#.into(),
        });
        let ping = c.expect::<status::PingRequest>();
        c.send(&status::PongResponse(ping.0));
    });
    let st = mc_client::query_status("127.0.0.1", port, Duration::from_secs(5)).unwrap();
    server.join().unwrap();
    assert_eq!(
        (st.version_name.as_str(), st.protocol, st.online, st.max),
        ("1.20.4", 765, 1, 5)
    );
    assert_eq!(st.motd, "Mock MOTD");
}

#[test]
fn login_disconnect_is_reported() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (s, _) = listener.accept().unwrap();
        let mut c = ServerConn {
            s,
            r: FrameReader::new(),
            w: FrameWriter::new(),
        };
        c.expect::<handshake::Handshake>();
        c.expect::<login::LoginStart>();
        c.send(&login::LoginDisconnect {
            reason: r#"{"text":"You are not white-listed"}"#.into(),
        });
        thread::sleep(Duration::from_millis(100));
    });
    let session = Session::start(
        SessionConfig::new("127.0.0.1", port, Account::offline("Tester")),
        Arc::new(TestPlatform::default()),
    );
    let events = collect_events(&session);
    server.join().unwrap();
    assert!(
        matches!(events.last(), Some(Event::Disconnected { reason }) if reason.contains("not white-listed")),
        "{events:?}"
    );
}
