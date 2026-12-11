//! `chat.history`, `chat.send`, `chat.stop`, `chat.retry` and `approvals.respond` over the WebSocket (`daemon.ts`
//! handlers), on the runner harness's fake sessions. The client checks every result against the manifest.

use super::*;
use common::{Client, connect};
use daemon::context::{Context, handlers};
use daemon::server::{Handlers, Server, ServerOptions};

struct Api {
    server: Server,
    client: Client,
}

async fn api(h: &Harness) -> Api {
    api_with(h, false).await
}

/// `files`: install M6 too, so the client can upload and download and `chat.send` can claim uploads.
async fn api_with(h: &Harness, files: bool) -> Api {
    let options = ServerOptions {
        port: 0,
        token: "t".into(),
        handlers: Handlers::default(),
        allowed_origins: vec![],
        defer_requests: true,
    };
    let server = Server::start(options).await.unwrap();
    let setup = common::no_cli_setup();
    let accounts =
        daemon::account_handlers::Accounts::new(daemon::account_handlers::AccountsOptions {
            db: h.db.clone(),
            root: h.root.0.clone(),
            accounts_dir: h.root.0.join("accounts"),
            events: server.broadcaster(),
            bot_view: Arc::new(h.runner.clone()),
            setup: setup.clone(),
            ops: Arc::new(setup),
            credentials: Arc::new(common::MemoryKeys::default()),
        });
    let context = Context {
        db: h.db.clone(),
        bots_dir: h.root.0.join("bots"),
        events: server.broadcaster(),
        bot_view: Arc::new(h.runner.clone()),
        app_version: None,
        accounts,
        late: daemon::context::Late::default(),
    };
    let mut table = handlers(&context);
    if files {
        fs::create_dir_all(h.root.0.join("shared-files")).unwrap();
        let m6 = daemon::m6::install(
            &mut table,
            &mut daemon::server::Routes::default(),
            daemon::m6::M6Deps {
                db: h.db.clone(),
                data_root: h.root.0.clone(),
                desktop_host_token: None,
                bot_for: Arc::new(|_: &str| None),
                worker: None,
            },
        )
        .unwrap();
        let _ = context.late.m6.set(Arc::new(m6));
    }
    server
        .activate("t", daemon::runner::register(table, &context, &h.runner))
        .unwrap();
    let mut client = connect(server.port()).await;
    client.hello("t").await;
    Api { server, client }
}

fn error_of(response: &Value) -> (String, String) {
    (
        response["error"]["code"].as_str().unwrap().to_owned(),
        response["error"]["message"].as_str().unwrap().to_owned(),
    )
}

/// The file's `com.apple.quarantine` attribute.
#[cfg(target_os = "macos")]
fn quarantine(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let mut value = [0u8; 256];
    // SAFETY: both strings are NUL-terminated and `value` is writable for the length given.
    let length = unsafe {
        libc::getxattr(
            path.as_ptr(),
            c"com.apple.quarantine".as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    let length = usize::try_from(length).unwrap_or_else(|_| panic!("no quarantine attribute"));
    String::from_utf8(value[..length].to_vec()).unwrap()
}

#[tokio::test]
async fn sends_uploaded_files_into_the_inbox_and_links_them_to_the_message() {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use sha2::{Digest, Sha256};
    let h = harness();
    let bot = h.bot(json!({}));
    let mut api = api_with(&h, true).await;
    let inbox = std::path::Path::new(&bot.home_folder).join("inbox");
    fs::create_dir_all(&inbox).unwrap();
    fs::write(inbox.join("notes.md"), b"an earlier file").unwrap();
    let bytes = b"# Notes\nShip it.\n";
    let open = api
        .client
        .call(
            1,
            "attachments.uploadBegin",
            json!({ "name": "notes.md", "byteLength": bytes.len() }),
        )
        .await;
    let upload = open["result"]["uploadId"].clone();
    api.client
        .call(
            2,
            "attachments.uploadWrite",
            json!({ "uploadId": upload, "offset": 0, "bytes": STANDARD.encode(bytes) }),
        )
        .await;
    let committed = api
        .client
        .call(
            3,
            "attachments.uploadCommit",
            json!({ "uploadId": upload, "sha256": format!("{:x}", Sha256::digest(bytes)) }),
        )
        .await;
    let id = committed["result"]["attachment"]["id"].clone();
    let sent = api
        .client
        .call(
            4,
            "chat.send",
            json!({ "botId": bot.id, "text": "Read this", "attachmentIds": [id] }),
        )
        .await;
    // The earlier inbox file stays; the upload takes a new name beside it.
    let name = sent["result"]["data"]["files"][0]
        .as_str()
        .unwrap_or_else(|| panic!("{sent}"))
        .to_owned();
    assert!(name.ends_with("-notes.md"), "{name}");
    assert_eq!(fs::read(inbox.join(&name)).unwrap(), bytes);
    assert_eq!(
        fs::read(inbox.join("notes.md")).unwrap(),
        b"an earlier file"
    );
    // The copy is marked as downloaded from the internet, as a browser's download would be.
    // On Windows that is `Zone.Identifier`, an NTFS alternate data stream.
    #[cfg(windows)]
    {
        let mut zone = inbox.join(&name).into_os_string();
        zone.push(":Zone.Identifier");
        assert_eq!(
            fs::read_to_string(zone).unwrap(),
            "[ZoneTransfer]\r\nZoneId=3\r\n"
        );
    }
    #[cfg(target_os = "macos")]
    {
        let value = quarantine(&inbox.join(&name));
        assert!(
            value.starts_with("0081;") && value.ends_with(";Tjommie;"),
            "{value}"
        );
    }
    wait_for(|| h.sent(0) > 0).await;
    assert_eq!(
        h.session(0).sent()[0],
        format!("Read this\n\n[Attached files, now in your inbox folder: {name}]")
    );
    // The message links the stored copy, so it downloads back by message and index.
    let opened = api
        .client
        .call(
            5,
            "attachments.open",
            json!({ "messageId": sent["result"]["id"], "attachmentIndex": 0 }),
        )
        .await;
    let read = api
        .client
        .call(
            6,
            "attachments.read",
            json!({ "transferId": opened["result"]["transferId"], "offset": 0, "length": 1024 }),
        )
        .await;
    assert_eq!(
        STANDARD
            .decode(read["result"]["bytes"].as_str().unwrap())
            .unwrap(),
        bytes
    );
    let again = api
        .client
        .call(
            7,
            "chat.send",
            json!({ "botId": bot.id, "text": "Again", "attachmentIds": [id] }),
        )
        .await;
    assert_eq!(error_of(&again).0, "unavailable", "claimed once only");
}

#[tokio::test]
async fn refuses_a_paired_devices_chat_send_that_names_files_on_this_pc() {
    use daemon::server::{Principal, RequestContext};
    use tokio_util::sync::CancellationToken;
    let h = harness();
    let bot = h.bot(json!({}));
    let api = api(&h).await;
    let secret = h.root.0.join("on-this-pc.txt");
    fs::write(&secret, "only for this PC").unwrap();
    let params = json!({ "botId": bot.id, "text": "Take this", "files": [secret] });
    let context = |principal| RequestContext {
        connection_id: "connection".into(),
        principal,
        signal: CancellationToken::new(),
    };
    let phone = Principal::Device {
        device_id: "phone".into(),
    };
    let refused = api
        .server
        .dispatch("chat.send", params.clone(), Some(context(phone)))
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Forbidden, "{}", refused.message);
    let inbox = std::path::Path::new(&bot.home_folder).join("inbox");
    assert!(!inbox.join("on-this-pc.txt").exists());
    assert!(history(&h.db(), &bot.id, None, 50).unwrap().is_empty());
    assert_eq!(h.session_count(), 0);
    // This PC still attaches its own files.
    let sent = api
        .server
        .dispatch("chat.send", params, Some(context(Principal::Local)))
        .await
        .unwrap();
    assert_eq!(sent["data"]["files"], json!(["on-this-pc.txt"]));
    assert_eq!(
        fs::read_to_string(inbox.join("on-this-pc.txt")).unwrap(),
        "only for this PC"
    );
}

#[tokio::test]
async fn refuses_uploaded_files_where_the_daemon_has_no_file_store() {
    let h = harness();
    let bot = h.bot(json!({}));
    let mut api = api(&h).await;
    let sent = api
        .client
        .call(
            1,
            "chat.send",
            json!({ "botId": bot.id, "text": "Hi", "attachmentIds": ["41f8bac7-358c-48cf-9f48-a3a358804da6"] }),
        )
        .await;
    assert_eq!(error_of(&sent).0, "unavailable");
    assert_eq!(h.session_count(), 0);
}

#[tokio::test]
async fn sends_a_message_into_a_turn_and_pages_the_chat_history() {
    let h = harness();
    let bot = h.bot(json!({}));
    let mut api = api(&h).await;
    let sent = api
        .client
        .call(1, "chat.send", json!({ "botId": bot.id, "text": "Begin" }))
        .await;
    assert_eq!(
        (
            sent["result"]["body"].clone(),
            sent["result"]["status"].clone()
        ),
        (json!("Begin"), json!("sent")),
        "{sent}"
    );
    wait_for(|| h.sent(0) > 0).await;
    assert_eq!(h.session(0).sent()[0], "Begin");
    h.session(0).emit(text("Hello"));
    h.session(0).emit(turn_done(true, None));
    settle().await;
    let page = api
        .client
        .call(2, "chat.history", json!({ "botId": bot.id, "limit": 1 }))
        .await;
    assert_eq!(page["result"]["hasMore"], json!(true));
    assert_eq!(page["result"]["messages"][0]["body"], json!("Hello"));
    let before = page["result"]["messages"][0]["id"].clone();
    let older = api
        .client
        .call(
            3,
            "chat.history",
            json!({ "botId": bot.id, "before": before }),
        )
        .await;
    assert_eq!(older["result"]["messages"].as_array().unwrap().len(), 1);
    assert_eq!(older["result"]["messages"][0]["body"], json!("Begin"));
    let missing = api
        .client
        .call(4, "chat.history", json!({ "botId": "nobody" }))
        .await;
    assert_eq!(
        error_of(&missing),
        ("not_found".to_owned(), "No such agent".to_owned())
    );
}

#[tokio::test]
async fn stops_a_turn_and_retries_the_interrupted_message() {
    let h = harness();
    let bot = h.bot(json!({}));
    let mut api = api(&h).await;
    let sent = api
        .client
        .call(1, "chat.send", json!({ "botId": bot.id, "text": "Begin" }))
        .await;
    let message_id = sent["result"]["id"].as_str().unwrap().to_owned();
    wait_for(|| h.sent(0) > 0).await;
    let stopped = api
        .client
        .call(2, "chat.stop", json!({ "botId": bot.id }))
        .await;
    assert_eq!(stopped["result"], json!({}));
    assert_eq!(h.session(0).interrupts(), 1);
    h.session(0).emit(turn_done(false, None));
    settle().await;
    assert_eq!(
        h.item_for_message(&message_id).status,
        WorkStatus::Interrupted
    );
    let retried = api
        .client
        .call(3, "chat.retry", json!({ "messageId": message_id }))
        .await;
    assert_eq!(retried["result"]["id"], json!(message_id));
    wait_for(|| h.session(0).sent().len() == 2).await;
    assert_eq!(h.item_for_message(&message_id).status, WorkStatus::Running);
}

#[tokio::test]
async fn answers_a_tool_approval_through_the_runner_and_its_session() {
    let h = harness();
    let bot = h.bot(json!({}));
    let mut api = api(&h).await;
    api.client
        .call(1, "chat.send", json!({ "botId": bot.id, "text": "Begin" }))
        .await;
    wait_for(|| h.sent(0) > 0).await;
    h.session(0)
        .emit(approval("cli-approval", "Write file", None));
    settle().await;
    let added = h.added_approvals().remove(0);
    let resolved = api
        .client
        .call(
            2,
            "approvals.respond",
            json!({ "approvalId": added.id, "decision": "once" }),
        )
        .await;
    assert_eq!(
        (
            resolved["result"]["id"].clone(),
            resolved["result"]["status"].clone()
        ),
        (json!(added.id), json!("allowed"))
    );
    assert_eq!(
        h.session(0).answers(),
        [("cli-approval".to_owned(), ApprovalAnswer::Once)]
    );
    let again = api
        .client
        .call(
            3,
            "approvals.respond",
            json!({ "approvalId": added.id, "decision": "once" }),
        )
        .await;
    assert_eq!(error_of(&again).0, "already_answered");
}
