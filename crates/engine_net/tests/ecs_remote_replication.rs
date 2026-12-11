//! An ECS game plays against a real authoritative server: `NetReplicationPlugin::remote_client`
//! joins a [`DedicatedServerHost`] over real sockets (the WebSocket fallback, and native QUIC
//! with TLS 1.3), moves its avatar with queued inputs, and mirrors the server's positions into
//! its `World`.
#![forbid(unsafe_code)]
#![cfg(not(target_family = "wasm"))]

use engine_core::{App, AppConfig, Transform};
use engine_net::{
    DedicatedServerHost, Net, NetReplicationPlugin, NetReplicationResource, PeerId, Replicated,
    SessionClient, TransportAdapter, WsConfig, WsFallbackAdapter, WsServerAdapter, WsServerConfig,
};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_micros(16_667);

fn tick(app: &mut App) {
    app.tick_frame_with_dt(TICK);
}

fn net(app: &App) -> &NetReplicationResource {
    app.resources.get::<NetReplicationResource>().unwrap()
}

/// Join `host` over `server`/`client`, hold right for 20 ticks, and return the avatar's ECS
/// x position before and after, and the server's.
fn play(
    server: &mut dyn TransportAdapter,
    client: Box<dyn TransportAdapter>,
    allow_unencrypted: bool,
) -> (f32, f32, f32) {
    let mut preset = Net::coop().dedicated();
    preset.allow_unencrypted_transport = allow_unencrypted;
    let mut host = DedicatedServerHost::new("ecs-remote", preset);
    let session = SessionClient::new(host.session_target(), b"local-dev".to_vec(), [0x3C; 16]);
    let mut app = App::new(AppConfig {
        fixed_hz: 60.0,
        worker_threads: Some(1),
        ..Default::default()
    });
    app.add_plugin(NetReplicationPlugin::remote_client(
        Net::coop(),
        client,
        session,
    ));

    let deadline = Instant::now() + Duration::from_secs(5);
    while !(net(&app).is_connected() && host.peer_count() == 1) {
        assert!(
            Instant::now() < deadline,
            "no Welcome: {:?}",
            net(&app)
                .remote()
                .map(|r| (&r.last_reject, &r.last_disconnect))
        );
        host.accept_pending_connections(server, 0);
        tick(&mut app);
        std::thread::sleep(Duration::from_millis(2));
    }
    let avatar = net(&app)
        .controlled_entity
        .expect("the Welcome names the avatar");
    assert_ne!(
        net(&app).client.local_player.0,
        0,
        "the Welcome names the player"
    );

    let ecs_x = |app: &App| {
        app.world
            .query::<(&Replicated, &Transform)>()
            .iter()
            .find(|(rep, _)| rep.id == avatar)
            .map(|(_, tf)| tf.position.x)
    };
    // The first snapshot spawns the avatar's proxy in the ECS world.
    let mut now = 0;
    let deadline = Instant::now() + Duration::from_secs(5);
    while ecs_x(&app).is_none() {
        assert!(Instant::now() < deadline, "the avatar never appeared");
        now += 16;
        host.step(server, now);
        std::thread::sleep(Duration::from_millis(2));
        tick(&mut app);
    }
    let start = ecs_x(&app).unwrap();

    for _ in 0..20 {
        app.resources
            .get_mut::<NetReplicationResource>()
            .unwrap()
            .set_local_input(127, 0, 0);
        tick(&mut app);
        std::thread::sleep(Duration::from_millis(2));
        now += 16;
        host.step(server, now);
    }
    // Let the last inputs and snapshots land.
    let deadline = Instant::now() + Duration::from_secs(5);
    let server_x = |host: &DedicatedServerHost| {
        host.replication()
            .entity(avatar)
            .map(|s| s.pos_px()[0])
            .unwrap()
    };
    loop {
        std::thread::sleep(Duration::from_millis(5));
        now += 16;
        host.step(server, now);
        std::thread::sleep(Duration::from_millis(2));
        tick(&mut app);
        if ecs_x(&app) == Some(server_x(&host)) && server_x(&host) > start {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "ECS x {:?} never matched the server's {}",
            ecs_x(&app),
            server_x(&host)
        );
    }
    assert!(net(&app).remote().unwrap().snapshots_applied > 20);
    let owner = app
        .world
        .query::<&Replicated>()
        .iter()
        .find(|rep| rep.id == avatar)
        .and_then(|rep| rep.owner);
    assert_eq!(
        owner,
        Some(net(&app).client.local_player),
        "the avatar is this player's"
    );
    (start, ecs_x(&app).unwrap(), server_x(&host))
}

fn ws_client(server: &WsServerAdapter) -> Box<dyn TransportAdapter> {
    Box::new(WsFallbackAdapter::connect(
        PeerId(1),
        WsConfig {
            url: format!("ws://{}", server.local_addr()),
            auto_reconnect: false,
            ..WsConfig::default()
        },
    ))
}

#[test]
fn an_ecs_game_plays_against_a_real_server_over_the_websocket_fallback() {
    let mut server = WsServerAdapter::bind(WsServerConfig::default()).unwrap();
    // Plaintext loopback ws:// is the degraded fallback, so the server must opt in to it.
    let client = ws_client(&server);
    let (start, end, authoritative) = play(&mut server, client, true);
    assert!(end > start, "the avatar moved right: {start} -> {end}");
    assert_eq!(end, authoritative);
}

#[cfg(feature = "quic")]
#[test]
fn an_ecs_game_plays_against_a_real_server_over_quic() {
    use engine_net::{
        MAX_DATAGRAM_BYTES, QuicClientAdapter, QuicClientConfig, QuicServerAdapter,
        QuicServerConfig, loopback_test_credentials,
    };
    let (cert_der, key_der, pin) = loopback_test_credentials();
    let mut server = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der,
        key_der,
        max_peers: 4,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .unwrap();
    let client = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: server.local_addr().to_string(),
        server_name: "localhost".into(),
        pinned_cert_sha256: pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .unwrap();
    let (start, end, authoritative) = play(&mut server, Box::new(client), false);
    assert!(end > start, "the avatar moved right: {start} -> {end}");
    assert_eq!(end, authoritative);
}

#[test]
fn a_refused_join_is_reported_to_the_game_and_moves_nothing() {
    let mut server = WsServerAdapter::bind(WsServerConfig::default()).unwrap();
    let mut host = DedicatedServerHost::new("ecs-refused", Net::coop().dedicated());
    let session = SessionClient::new(host.session_target(), b"local-dev".to_vec(), [0x3D; 16]);
    let mut app = App::new(AppConfig {
        fixed_hz: 60.0,
        worker_threads: Some(1),
        ..Default::default()
    });
    app.add_plugin(NetReplicationPlugin::remote_client(
        Net::coop(),
        ws_client(&server),
        session,
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    while net(&app).remote().unwrap().last_reject.is_none() {
        assert!(Instant::now() < deadline, "no refusal arrived");
        host.accept_pending_connections(&mut server, 0);
        app.resources
            .get_mut::<NetReplicationResource>()
            .unwrap()
            .set_local_input(127, 0, 0);
        tick(&mut app);
        std::thread::sleep(Duration::from_millis(2));
    }
    let remote = net(&app).remote().unwrap();
    assert!(
        remote
            .last_reject
            .as_deref()
            .unwrap()
            .contains("UnencryptedRefused"),
        "{:?}",
        remote.last_reject
    );
    assert!(!net(&app).is_connected());
    assert_eq!(
        net(&app).packets_exchanged,
        0,
        "no input was sent before a Welcome"
    );
    assert_eq!(app.world.query::<&Replicated>().iter().count(), 0);
}
