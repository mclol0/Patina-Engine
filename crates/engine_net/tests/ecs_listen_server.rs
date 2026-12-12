//! A listen server: one ECS game hosts the authoritative [`DedicatedServerHost`] and plays on it
//! through [`ListenServerPlugin`], while a second game joins it remotely. Both players move, the
//! host's world and the remote's world both show both avatars where the server has them.
#![forbid(unsafe_code)]

use engine_core::{App, AppConfig, Transform};
use engine_net::{
    DedicatedServerHost, ListenServer, ListenServerPlugin, Net, NetPresetConfig,
    NetReplicationPlugin, NetReplicationResource, Replicated, ReplicatedId, SessionClient,
    TransportAdapter, memory_pair,
};
use std::time::Duration;

const TICK: Duration = Duration::from_micros(16_667);

fn new_app() -> App {
    App::new(AppConfig {
        fixed_hz: 60.0,
        worker_threads: Some(1),
        ..Default::default()
    })
}

fn net(app: &App) -> &NetReplicationResource {
    app.resources.get::<NetReplicationResource>().unwrap()
}

fn ecs_pos(app: &App, id: ReplicatedId) -> Option<[f32; 2]> {
    app.world
        .query::<(&Replicated, &Transform)>()
        .iter()
        .find(|(rep, _)| rep.id == id)
        .map(|(_, tf)| [tf.position.x, tf.position.y])
}

fn server_pos(host: &App, id: ReplicatedId) -> Option<[f32; 2]> {
    host.resources
        .get::<ListenServer>()
        .unwrap()
        .host
        .replication()
        .entity(id)
        .map(|s| s.pos_px())
}

/// Host a listen server serving `remote_server`, join it from a second game over
/// `remote_client`, and move the host right and the remote player down. `pump` runs between
/// ticks (real sockets need time to deliver).
fn play(
    preset: NetPresetConfig,
    remote_server: Box<dyn TransportAdapter>,
    remote_client: Box<dyn TransportAdapter>,
    pump: impl Fn(),
) {
    let host_server = DedicatedServerHost::new("listen", preset.clone());
    let target = host_server.session_target();
    let mut host = new_app();
    host.add_plugin(ListenServerPlugin::new(
        preset,
        host_server,
        remote_server,
        b"local-dev".to_vec(),
        [0x11; 16],
    ));
    let mut remote = new_app();
    remote.add_plugin(NetReplicationPlugin::remote_client(
        Net::coop(),
        remote_client,
        SessionClient::new(target, b"local-dev".to_vec(), [0x22; 16]),
    ));

    let both = |host: &mut App, remote: &mut App| {
        host.tick_frame_with_dt(TICK);
        pump();
        remote.tick_frame_with_dt(TICK);
        pump();
    };
    let mut ticks = 0;
    while !(net(&host).is_connected() && net(&remote).is_connected()) {
        ticks += 1;
        assert!(
            ticks < 600,
            "no Welcome: host {:?}, remote {:?}",
            net(&host)
                .remote()
                .map(|r| (&r.last_reject, &r.last_disconnect)),
            net(&remote)
                .remote()
                .map(|r| (&r.last_reject, &r.last_disconnect))
        );
        both(&mut host, &mut remote);
    }
    let host_avatar = net(&host).controlled_entity.expect("host avatar");
    let remote_avatar = net(&remote).controlled_entity.expect("remote avatar");
    assert_ne!(host_avatar, remote_avatar);
    assert_ne!(
        net(&host).client.local_player,
        net(&remote).client.local_player
    );
    assert_eq!(
        host.resources
            .get::<ListenServer>()
            .unwrap()
            .host
            .peer_count(),
        2
    );

    // Wait for both avatars to appear in both worlds.
    let visible =
        |app: &App| ecs_pos(app, host_avatar).is_some() && ecs_pos(app, remote_avatar).is_some();
    while !(visible(&host) && visible(&remote)) {
        ticks += 1;
        assert!(ticks < 1200, "the avatars never appeared in both worlds");
        both(&mut host, &mut remote);
    }
    let host_start = server_pos(&host, host_avatar).unwrap();
    let remote_start = server_pos(&host, remote_avatar).unwrap();
    for _ in 0..20 {
        host.resources
            .get_mut::<NetReplicationResource>()
            .unwrap()
            .set_local_input(127, 0, 0);
        remote
            .resources
            .get_mut::<NetReplicationResource>()
            .unwrap()
            .set_local_input(0, 127, 0);
        both(&mut host, &mut remote);
    }
    // Let the last inputs and snapshots land: both worlds settle on the server's positions.
    let mut settled = 0;
    loop {
        both(&mut host, &mut remote);
        let truth = [
            server_pos(&host, host_avatar).unwrap(),
            server_pos(&host, remote_avatar).unwrap(),
        ];
        let seen = |app: &App| [ecs_pos(app, host_avatar), ecs_pos(app, remote_avatar)];
        if truth[0][0] > host_start[0]
            && truth[1][1] > remote_start[1]
            && seen(&host) == [Some(truth[0]), Some(truth[1])]
            && seen(&remote) == [Some(truth[0]), Some(truth[1])]
        {
            settled += 1;
            if settled == 10 {
                break;
            }
        } else {
            settled = 0;
        }
        ticks += 1;
        assert!(
            ticks < 3000,
            "worlds never matched the server: server {truth:?}, host {:?}, remote {:?}",
            seen(&host),
            seen(&remote)
        );
    }
    // The host's player moved right only, the remote player down only.
    let host_end = server_pos(&host, host_avatar).unwrap();
    let remote_end = server_pos(&host, remote_avatar).unwrap();
    assert_eq!(host_end[1], host_start[1]);
    assert_eq!(remote_end[0], remote_start[0]);
    assert!(net(&remote).remote().unwrap().snapshots_applied > 20);
}

#[test]
fn a_host_plays_on_its_own_listen_server_with_a_remote_player_in_memory() {
    // The remote player's link is a second in-memory pair: no sockets, so this also runs on Wasm.
    let (server_end, client_end) = memory_pair("remote");
    play(
        Net::coop(),
        Box::new(server_end),
        Box::new(client_end),
        || {},
    );
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn a_host_plays_on_its_own_listen_server_with_a_remote_player_over_websocket() {
    use engine_net::{PeerId, WsConfig, WsFallbackAdapter, WsServerAdapter, WsServerConfig};
    let server = WsServerAdapter::bind(WsServerConfig::default()).unwrap();
    let client = WsFallbackAdapter::connect(
        PeerId(1),
        WsConfig {
            url: format!("ws://{}", server.local_addr()),
            auto_reconnect: false,
            ..WsConfig::default()
        },
    );
    // Plaintext loopback ws:// is the degraded fallback, so the host must opt in to it. The
    // host's own player is in process and needs no opt-in.
    let mut preset = Net::coop();
    preset.allow_unencrypted_transport = true;
    play(preset, Box::new(server), Box::new(client), || {
        std::thread::sleep(Duration::from_millis(1));
    });
}

/// The same listen server with the remote player on native QUIC (TLS 1.3, pinned loopback
/// certificate) instead of the WebSocket fallback: the host serves a QUIC peer and its own
/// in-memory player through one `MultiTransportAdapter`, with no unencrypted opt-in.
#[cfg(all(feature = "quic", not(target_family = "wasm")))]
#[test]
fn a_host_plays_on_its_own_listen_server_with_a_remote_player_over_quic() {
    use engine_net::{
        MAX_DATAGRAM_BYTES, QuicClientAdapter, QuicClientConfig, QuicServerAdapter,
        QuicServerConfig, loopback_test_credentials,
    };
    let (cert_der, key_der, pin) = loopback_test_credentials();
    let server = QuicServerAdapter::bind(QuicServerConfig {
        bind_addr: "127.0.0.1:0".into(),
        cert_der,
        key_der,
        max_peers: 8,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("bind QUIC listener");
    let client = QuicClientAdapter::connect(QuicClientConfig {
        server_addr: server.local_addr().to_string(),
        server_name: "localhost".into(),
        pinned_cert_sha256: pin,
        max_datagram_bytes: MAX_DATAGRAM_BYTES,
    })
    .expect("connect");
    assert!(server.security().is_encrypted_or_in_process());
    let preset = Net::coop();
    assert!(!preset.allow_unencrypted_transport);
    play(preset, Box::new(server), Box::new(client), || {
        std::thread::sleep(Duration::from_millis(1));
    });
}
