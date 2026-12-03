//! Two screens on one daemon: the PC's own window (the local principal, over the WebSocket) and a paired Mac (a device
//! principal, over Noise on loopback). Whatever either one changes in Settings, both are told. The daemon is put
//! together as `startup.rs` puts it: every broadcast reaches the local clients, then the paired devices through one
//! ordered queue. The providers, the API keys, the host's identity and the relay are synthetic.

mod common;
mod remote_support;

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{Client as Window, HealthyOps, MemoryKeys, TempRoot, connect, test_context};
use daemon::context::{Db, handlers};
use daemon::devices_store::add_device;
use daemon::peer_wire::{PeerWire, Socket};
use daemon::relay_client::Connector;
use daemon::remote::{Remote, RemoteOptions};
use daemon::remote_host::{Dispatch, RemoteHostOptions};
use daemon::server::{Handlers, RequestContext, Server, ServerOptions};
use daemon::settings::{get_settings, set_settings};
use protocol::Event;
use protocol::model::SettingsPatch;
use protocol::remote::{PairingCode, RefusedReason, RemotePreface, parse_pairing_code};
use protocol::wire::Id;
use remote_support::device::{AuthError, Client as Link, Pairing, authenticate};
use remote_support::{MemoryVault, key_of};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use transport::{Keypair, generate_keypair};

const TOKEN: &str = "synthetic-token";

/// The longest a screen waits for an event that may follow its answer.
const WAIT: Duration = Duration::from_secs(20);

/// A relay that never answers, so a `relayUrl` set here never reaches the network.
fn silent_relay() -> Connector {
    Arc::new(|_url: String| Box::pin(std::future::pending::<std::io::Result<Socket>>()))
}

/// The PC: one daemon, with its own window connected.
struct Pc {
    server: Server,
    remote: Arc<Remote>,
    db: Db,
    publisher: JoinHandle<()>,
    window: Window,
    requests: i64,
    marks: u32,
    /// Last, so the folder goes after everything that uses it.
    _root: TempRoot,
}

/// A paired Mac, and what it takes to come back.
struct Mac {
    link: Link,
    id: String,
    code: PairingCode,
    keys: Keypair,
}

/// What each screen was sent between two marks.
struct Heard {
    window: Vec<Value>,
    mac: Vec<Value>,
}

/// The data of every `name` event in `events`.
fn data(events: &[Value], name: &str) -> Vec<Value> {
    events
        .iter()
        .filter(|event| event["event"] == name)
        .map(|event| event["data"].clone())
        .collect()
}

/// The entry `id` of a list of accounts or devices.
fn row<'a>(list: &'a Value, id: &str) -> Option<&'a Value> {
    list.as_array()?.iter().find(|entry| entry["id"] == id)
}

fn bytes(key: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(key).unwrap()
}

async fn lan(code: &PairingCode) -> PeerWire {
    PeerWire::tcp(
        TcpStream::connect(("127.0.0.1", code.lan[0].port))
            .await
            .unwrap(),
    )
}

impl Pc {
    async fn start() -> Pc {
        let root = TempRoot::new();
        let server = Server::start(ServerOptions {
            port: 0,
            token: TOKEN.into(),
            handlers: Handlers::default(),
            allowed_origins: Vec::new(),
            defer_requests: true,
        })
        .await
        .unwrap();
        let context = test_context(
            &root.0,
            server.broadcaster(),
            Arc::new(HealthyOps),
            Arc::new(MemoryKeys::default()),
        );
        // No relay until a test sets one, whatever this build's default is: a pairing must not wait for one.
        let no_relay = SettingsPatch {
            chain_limit: None,
            relay_url: Some(None),
        };
        set_settings(&context.db.lock().unwrap(), &no_relay).unwrap();
        // `startup.rs`: the paired devices get every event through one ordered queue.
        let (publish, mut published) = mpsc::unbounded_channel::<Event>();
        server.tap_events(move |event| {
            let _ = publish.send(event.clone());
        });
        let dispatcher = server.dispatcher();
        let dispatch: Dispatch = Arc::new(
            move |method: String, params: Value, request: RequestContext| {
                let dispatcher = dispatcher.clone();
                Box::pin(async move { dispatcher.dispatch(&method, params, Some(request)).await })
            },
        );
        let mut host = RemoteHostOptions::new(context.db.clone(), root.0.clone(), dispatch);
        // Never the production 0.0.0.0 bind on this PC: loopback on a free port.
        host.port = 0;
        host.bind = [127, 0, 0, 1].into();
        host.addresses = Some(Arc::new(|| vec!["127.0.0.1".into()]));
        host.vault = Arc::new(MemoryVault::default());
        let stored = context.db.clone();
        let events = context.events.clone();
        let remote = Remote::new(RemoteOptions {
            host,
            relay_url: Arc::new(move || {
                get_settings(&stored.lock().unwrap())
                    .ok()
                    .and_then(|settings| settings.relay_url)
                    .map(|url| url.as_str().to_owned())
            }),
            relay_connect: silent_relay(),
            broadcast: Arc::new(move |event| events.send(event)),
        });
        let _ = context.late.remote.set(remote.clone());
        server
            .activate(TOKEN, remote.handlers(handlers(&context)))
            .unwrap();
        let publisher = tokio::spawn({
            let remote = remote.clone();
            async move {
                while let Some(event) = published.recv().await {
                    remote.publish(&event);
                }
            }
        });
        let mut window = connect(server.port()).await;
        window.hello(TOKEN).await;
        Pc {
            server,
            remote,
            db: context.db.clone(),
            publisher,
            window,
            requests: 0,
            marks: 0,
            _root: root,
        }
    }

    /// A call from the PC's own window, which must succeed.
    async fn call(&mut self, method: &str, params: Value) -> Value {
        self.requests += 1;
        let response = self.window.call(self.requests, method, params).await;
        assert_eq!(response["ok"], true, "{method}: {response}");
        response["result"].clone()
    }

    /// A device that is paired but not connected. Only after [`Pc::pair`]: the first pairing code makes this PC's
    /// identity, and a PC that lists devices but has none stored refuses to make a new one (`remote_identity.rs`).
    fn offline_device(&self, key: u8, name: &str) -> String {
        add_device(&self.db.lock().unwrap(), &key_of(key), name)
            .unwrap()
            .id
    }

    /// Pairs a Mac over the LAN and connects it, then leaves both screens with nothing unread.
    async fn pair(&mut self, name: &str) -> Mac {
        let invite = self.call("pairing.create", json!({})).await;
        let code = parse_pairing_code(
            invite["code"].as_str().unwrap(),
            jiff::Timestamp::now().as_millisecond(),
        )
        .unwrap();
        let keys = generate_keypair().unwrap();
        let paired = authenticate(
            lan(&code).await,
            Pairing {
                preface: RemotePreface::pair(&code.host_id, &code.pairing_id),
                private_key: &keys.private_key[..],
                host_key: &bytes(code.host_key.as_str()),
                psk: Some(&bytes(code.secret.as_str())),
                name,
            },
        )
        .await
        .map_err(|(error, _)| error)
        .unwrap();
        let id = paired.device_id.clone();
        let link = paired.connect().await;
        // The PC announces a device after welcoming it, and reads the device's first request only after that.
        assert_eq!(link.call("remote.ping", json!({})).await, Ok(json!({})));
        let mut mac = Mac {
            link,
            id,
            code,
            keys,
        };
        self.heard(&mut mac).await;
        mac
    }

    /// Broadcasts a marker behind everything sent so far, and returns the frame a screen gets for it. Events reach a
    /// screen in the order the daemon sent them, so reading up to the marker reads everything before it.
    fn mark(&mut self) -> Value {
        self.marks += 1;
        let id = format!("mark-{}", self.marks);
        self.server
            .broadcast(Event::BotDeleted(Id { id: id.clone() }));
        json!({ "type": "event", "event": "bot.deleted", "data": { "id": id } })
    }

    async fn window_up_to(&mut self, marker: &Value) -> Vec<Value> {
        let mut events = std::mem::take(&mut self.window.events);
        loop {
            let frame = self.window.next().await;
            if frame == *marker {
                return events;
            }
            events.push(frame);
        }
    }

    /// Everything the PC's window has been sent since the last mark.
    async fn window_heard(&mut self) -> Vec<Value> {
        let marker = self.mark();
        self.window_up_to(&marker).await
    }

    /// Everything each screen has been sent since the last mark. What the daemon sends before it answers a call is in
    /// here once the answer has arrived.
    async fn heard(&mut self, mac: &mut Mac) -> Heard {
        let marker = self.mark();
        let window = self.window_up_to(&marker).await;
        let mut seen = Vec::new();
        loop {
            let event = mac.link.next_event().await;
            if event == marker {
                return Heard { window, mac: seen };
            }
            seen.push(event);
        }
    }

    /// Both screens were told of exactly one settings change, and of these settings.
    async fn both_get_settings(&mut self, mac: &mut Mac, settings: Value) {
        let heard = self.heard(mac).await;
        assert_eq!(
            data(&heard.window, "settings.changed"),
            std::slice::from_ref(&settings),
            "the PC's window"
        );
        assert_eq!(data(&heard.mac, "settings.changed"), [settings], "the Mac");
    }

    /// Both screens were told the devices changed. "At least one" proves it only while nothing but the call under test
    /// can send `devices.changed` between the two marks: no relay is set, [`Pc::pair`] has read the pairing's own
    /// announcement, and no step closes or opens a connection. A test that sets a relay address, or revokes a device
    /// that is connected, needs a tighter check.
    async fn both_get_devices_changed(&mut self, mac: &mut Mac) {
        let heard = self.heard(mac).await;
        assert!(
            !data(&heard.window, "devices.changed").is_empty(),
            "the PC's window"
        );
        assert!(!data(&heard.mac, "devices.changed").is_empty(), "the Mac");
    }

    /// Waits for a `name` event whose data passes `wanted`: for events that may be sent after the call is answered.
    async fn window_hears(&mut self, name: &str, wanted: impl Fn(&Value) -> bool) {
        let found = |event: &Value| event["event"] == name && wanted(&event["data"]);
        let window = &mut self.window;
        timeout(WAIT, async {
            while !window.events.is_empty() {
                if found(&window.events.remove(0)) {
                    return;
                }
            }
            while !found(&window.next().await) {}
        })
        .await
        .unwrap_or_else(|_| panic!("the PC's window was never sent the {name} it waits for"));
    }

    /// [`Pc::window_hears`], for both screens.
    async fn both_hear(&mut self, mac: &mut Mac, name: &str, wanted: impl Fn(&Value) -> bool) {
        self.window_hears(name, &wanted).await;
        timeout(WAIT, async {
            loop {
                let event = mac.link.next_event().await;
                if event["event"] == name && wanted(&event["data"]) {
                    return;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the Mac was never sent the {name} it waits for"));
    }

    async fn close(self) {
        self.remote.close().await;
        self.server.close().await;
        self.publisher.abort();
    }
}

impl Mac {
    /// A call from the Mac, which must succeed.
    async fn call(&self, method: &str, params: Value) -> Value {
        self.link
            .call(method, params)
            .await
            .unwrap_or_else(|error| panic!("{method}: {error:?}"))
    }

    /// What the PC answers when the Mac comes back with the key it paired with: `None` lets it in.
    async fn refusal_on_return(&self) -> Option<AuthError> {
        authenticate(
            lan(&self.code).await,
            Pairing {
                preface: RemotePreface::resume(&self.code.host_id),
                private_key: &self.keys.private_key[..],
                host_key: &bytes(self.code.host_key.as_str()),
                psk: None,
                name: "Studio Mac",
            },
        )
        .await
        .err()
        .map(|(error, _)| error)
    }
}

#[tokio::test]
async fn a_chain_limit_changed_on_either_screen_reaches_both() {
    let mut pc = Pc::start().await;
    let mut mac = pc.pair("Studio Mac").await;
    mac.call("settings.set", json!({ "chainLimit": 7 })).await;
    pc.both_get_settings(&mut mac, json!({ "chainLimit": 7, "relayUrl": null }))
        .await;
    pc.call("settings.set", json!({ "chainLimit": 12 })).await;
    pc.both_get_settings(&mut mac, json!({ "chainLimit": 12, "relayUrl": null }))
        .await;
    pc.close().await;
}

#[tokio::test]
async fn a_relay_address_set_or_cleared_on_either_screen_reaches_both() {
    let mut pc = Pc::start().await;
    let mut mac = pc.pair("Studio Mac").await;
    let (first, second) = (
        "https://relay.example.test",
        "https://second-relay.example.test",
    );
    mac.call("settings.set", json!({ "relayUrl": first })).await;
    pc.both_get_settings(&mut mac, json!({ "chainLimit": 5, "relayUrl": first }))
        .await;
    mac.call("settings.set", json!({ "relayUrl": null })).await;
    pc.both_get_settings(&mut mac, json!({ "chainLimit": 5, "relayUrl": null }))
        .await;
    pc.call("settings.set", json!({ "relayUrl": second })).await;
    pc.both_get_settings(&mut mac, json!({ "chainLimit": 5, "relayUrl": second }))
        .await;
    pc.call("settings.set", json!({ "relayUrl": null })).await;
    pc.both_get_settings(&mut mac, json!({ "chainLimit": 5, "relayUrl": null }))
        .await;
    pc.close().await;
}

#[tokio::test]
async fn an_account_added_or_changed_on_either_screen_reaches_both() {
    let mut pc = Pc::start().await;
    let mut mac = pc.pair("Studio Mac").await;
    let added = mac
        .call(
            "accounts.create",
            json!({ "provider": "claude", "label": "Second Claude", "kind": "subscription" }),
        )
        .await;
    let id = added["id"].as_str().unwrap().to_owned();
    pc.both_hear(&mut mac, "accounts.changed", |accounts| {
        row(accounts, &id).is_some_and(|account| account["label"] == "Second Claude")
    })
    .await;

    mac.call(
        "accounts.update",
        json!({ "id": id, "patch": { "label": "Travel Claude" } }),
    )
    .await;
    pc.both_hear(&mut mac, "accounts.changed", |accounts| {
        row(accounts, &id).is_some_and(|account| account["label"] == "Travel Claude")
    })
    .await;

    pc.call(
        "accounts.update",
        json!({ "id": id, "patch": { "isDefault": true } }),
    )
    .await;
    pc.both_hear(&mut mac, "accounts.changed", |accounts| {
        row(accounts, &id).is_some_and(|account| account["isDefault"] == true)
    })
    .await;

    let keyed = pc
        .call(
            "accounts.create",
            json!({ "provider": "codex", "label": "Spare key", "kind": "api_key", "apiKey": "synthetic-test-key", "spendingCapUsd": 10 }),
        )
        .await;
    let keyed = keyed["id"].as_str().unwrap().to_owned();
    pc.both_hear(&mut mac, "accounts.changed", |accounts| {
        row(accounts, &keyed).is_some_and(|account| account["hasCredential"] == true)
    })
    .await;
    pc.close().await;
}

#[tokio::test]
async fn a_device_renamed_on_either_screen_reaches_both() {
    let mut pc = Pc::start().await;
    let mut mac = pc.pair("Studio Mac").await;
    let spare = pc.offline_device(9, "Spare phone");
    mac.call(
        "devices.rename",
        json!({ "id": spare, "name": "Kitchen phone" }),
    )
    .await;
    pc.both_get_devices_changed(&mut mac).await;
    let listed = pc.call("devices.list", json!({})).await;
    assert_eq!(row(&listed, &spare).unwrap()["name"], "Kitchen phone");

    pc.call(
        "devices.rename",
        json!({ "id": mac.id, "name": "Travel Mac" }),
    )
    .await;
    pc.both_get_devices_changed(&mut mac).await;
    let listed = mac.call("devices.list", json!({})).await;
    assert_eq!(row(&listed, &mac.id).unwrap()["name"], "Travel Mac");
    pc.close().await;
}

#[tokio::test]
async fn a_device_revoked_on_either_screen_reaches_both() {
    let mut pc = Pc::start().await;
    let mut mac = pc.pair("Studio Mac").await;
    // Offline, so nothing but the revocation itself can announce it: no connection closes.
    let spare = pc.offline_device(9, "Spare phone");
    let tablet = pc.offline_device(10, "Old tablet");
    mac.call("devices.revoke", json!({ "id": spare })).await;
    pc.both_get_devices_changed(&mut mac).await;
    let listed = pc.call("devices.list", json!({})).await;
    assert!(row(&listed, &spare).unwrap()["revokedAt"].is_string());

    pc.call("devices.revoke", json!({ "id": tablet })).await;
    pc.both_get_devices_changed(&mut mac).await;
    let listed = mac.call("devices.list", json!({})).await;
    assert!(row(&listed, &tablet).unwrap()["revokedAt"].is_string());
    pc.close().await;
}

#[tokio::test]
async fn a_mac_revoked_on_the_pc_is_cut_off_and_sent_nothing_more() {
    let mut pc = Pc::start().await;
    let mut mac = pc.pair("Studio Mac").await;
    pc.call("devices.revoke", json!({ "id": mac.id })).await;
    let heard = pc.window_heard().await;
    assert!(!data(&heard, "devices.changed").is_empty(), "{heard:?}");
    // Not the change that revoked it, nor the marker sent after: the connection just ends.
    assert_eq!(mac.link.events_until_closed().await, Vec::<Value>::new());
    assert_eq!(
        mac.refusal_on_return().await,
        Some(AuthError::Refused(RefusedReason::Revoked))
    );
    pc.close().await;
}

#[tokio::test]
async fn a_mac_that_revokes_itself_gets_no_answer_and_the_pc_is_told() {
    let mut pc = Pc::start().await;
    let mut mac = pc.pair("Studio Mac").await;
    let answer = mac
        .link
        .call("devices.revoke", json!({ "id": mac.id }))
        .await;
    assert_eq!(answer.map_err(|(code, _)| code), Err("closed".to_owned()));
    assert_eq!(mac.link.events_until_closed().await, Vec::<Value>::new());
    // The Mac can see the connection end before the PC has announced anything, so this waits rather than marks.
    pc.window_hears("devices.changed", |_| true).await;
    let listed = pc.call("devices.list", json!({})).await;
    assert!(row(&listed, &mac.id).unwrap()["revokedAt"].is_string());
    assert_eq!(
        mac.refusal_on_return().await,
        Some(AuthError::Refused(RefusedReason::Revoked))
    );
    pc.close().await;
}
