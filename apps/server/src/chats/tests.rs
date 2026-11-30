use super::*;
use crate::{AgentLink, Connections, Hub};
use base64::{engine::general_purpose::STANDARD, Engine};
use openidconnect::reqwest;
use std::sync::Arc;
use tokio::sync::{watch, Mutex};

async fn read_json(request: reqwest::RequestBuilder) -> Value {
    let res = request.send().await.unwrap().error_for_status().unwrap();
    serde_json::from_slice(&res.bytes().await.unwrap()).unwrap()
}

struct Fixture {
    _tmp: tempfile::TempDir,
    db: SqlitePool,
    commands: mpsc::Receiver<AgentCommand>,
    app: App,
    server: tokio::task::JoinHandle<()>,
    client: reqwest::Client,
    origin: String,
}
impl Fixture {
    async fn new(chat_support: ChatSupport) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let db = storage::open(&tmp.path().join("chats.db")).await.unwrap();
        for user in ["alice", "bob"] {
            sqlx::query("INSERT INTO users VALUES(?,?, 'unused')")
                .bind(user)
                .bind(user)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO web_sessions VALUES(?,?, 'csrf',?)")
                .bind(storage::hash(user))
                .bind(user)
                .bind(storage::now() + 600)
                .execute(&db)
                .await
                .unwrap();
        }
        sqlx::query("INSERT INTO machines(id,owner_id,name,os,arch,credential_hash) VALUES('device','alice','Mac','macOS','arm64','unused')").execute(&db).await.unwrap();
        let (sender, commands) = mpsc::channel(4);
        let (stop, _) = watch::channel(false);
        let mut hub = Hub::default();
        hub.agents.insert(
            "device".into(),
            AgentLink {
                idle_updates: true,
                probe: None,
                chat_support,
                lookups: Default::default(),
                connection: "link".into(),
                owner: "alice".into(),
                tx: sender,
                stop,
                ready: true,
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let app = App {
            db: db.clone(),
            sso: None,
            origin: origin.clone(),
            allowed_origins: vec![origin.clone()],
            allow_any_origin: false,
            trusted_proxies: vec![],
            hub: Arc::new(Mutex::new(hub)),
            login_locks: Arc::new(std::array::from_fn(|_| Mutex::new(()))),
            login_policy: Default::default(),
            connections: Connections::default(),
        };
        let api = router()
            .layer(DefaultBodyLimit::max(64 * 1024))
            .with_state(app.clone());
        let server = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        Self {
            _tmp: tmp,
            db,
            commands,
            app,
            server,
            client,
            origin,
        }
    }
    fn write(&self, path: &str, body: &Value, method: reqwest::Method) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.origin))
            .header("cookie", "ergent_session=alice")
            .header("origin", &self.origin)
            .header("x-csrf-token", "csrf")
            .header("content-type", "application/json")
            .body(body.to_string())
    }
    fn post(&self, path: &str, body: &Value) -> reqwest::RequestBuilder {
        self.write(path, body, reqwest::Method::POST)
    }
    fn get(&self, path: &str, user: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!("{}{path}", self.origin))
            .header("cookie", format!("ergent_session={user}"))
    }
    async fn record(&self, id: &str, event: ChatEvent) {
        record(&self.db, "device", "link", id, event).await.unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

#[tokio::test]
async fn idle_update_excludes_admitted_requests_and_waiting_turns() {
    let mut f = Fixture::new(ChatSupport::Cli).await;
    let guard = f.app.connections.admission.read().await;
    assert!(!crate::idle_update::grant(&f.app, "device", "link").await);
    drop(guard);
    let created = read_json(f.post(
        "/machines/device/chats",
        &json!({"title":"test","cwd":"/project"}),
    ))
    .await;
    let id = created["data"]["id"].as_str().unwrap();
    f.commands.recv().await.unwrap();
    for status in ["creating", "running", "approval", "question"] {
        sqlx::query("UPDATE chats SET status=? WHERE id=?")
            .bind(status)
            .bind(id)
            .execute(&f.db)
            .await
            .unwrap();
        assert!(!crate::idle_update::jobs_idle(&f.app, None).await);
        assert!(!crate::idle_update::grant(&f.app, "device", "link").await);
    }
    sqlx::query("UPDATE chats SET status='idle',connection_id=NULL WHERE id=?")
        .bind(id)
        .execute(&f.db)
        .await
        .unwrap();
    assert!(crate::idle_update::grant(&f.app, "device", "link").await);
    assert!(matches!(
        f.commands.recv().await,
        Some(AgentCommand::IdleUpdateDecision { granted: true })
    ));
    let response = f
        .post(
            "/machines/device/chats",
            &json!({"title":"late","cwd":"/project"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn cli_lookup_uses_the_owned_chats_provider_directory_and_thread() {
    use ergent_protocol::{CliData, CliQuery};
    let mut f = Fixture::new(ChatSupport::Cli).await;
    let created = read_json(f.post(
        "/machines/device/chats",
        &json!({"provider":"antigravity","title":"CLI","cwd":"/project"}),
    ))
    .await;
    let id = created["data"]["id"].as_str().unwrap();
    assert_eq!(created["data"]["cliCommands"], true);
    f.commands.recv().await.unwrap();
    f.record(
        id,
        ChatEvent::Ready {
            thread_id: "native-id".into(),
        },
    )
    .await;
    let path = format!("/chats/{id}/cli/commands");
    assert_eq!(
        f.get(&path, "bob").send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let result = tokio::spawn(read_json(f.get(&path, "alice")));
    let Some(AgentCommand::Chat {
        chat_id,
        command:
            ChatCommand::ReadCli {
                provider,
                cwd,
                thread_id,
                query: CliQuery::Commands,
            },
    }) = f.commands.recv().await
    else {
        panic!("expected CLI lookup")
    };
    assert_eq!(
        (provider, cwd.as_str(), thread_id.as_str()),
        (ChatProvider::Antigravity, "/project", "native-id")
    );
    lookup_response(
        &f.app,
        "device",
        "link",
        &chat_id,
        ChatEvent::CliData {
            data: CliData::Commands(vec![]),
        },
    )
    .await;
    assert_eq!(result.await.unwrap()["data"]["commands"], json!([]));
    f.app
        .hub
        .lock()
        .await
        .agents
        .get_mut("device")
        .unwrap()
        .chat_support = ChatSupport::Permissions;
    assert_eq!(
        f.get(&path, "alice").send().await.unwrap().status(),
        StatusCode::CONFLICT
    );
    assert!(f.commands.try_recv().is_err());
}

#[tokio::test]
async fn permission_discovery_is_scoped_to_the_owner_provider_and_directory() {
    let mut f = Fixture::new(ChatSupport::Permissions).await;
    let path = "/machines/device/chat-permissions?provider=antigravity&cwd=/work";
    assert_eq!(
        f.get(path, "bob").send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let pending = tokio::spawn(read_json(f.get(path, "alice")));
    let Some(AgentCommand::Chat {
        chat_id,
        command: ChatCommand::ListPermissions { provider, cwd },
    }) = f.commands.recv().await
    else {
        panic!("expected permissions lookup");
    };
    assert_eq!(provider, ChatProvider::Antigravity);
    assert_eq!(cwd, "/work");
    lookup_response(
        &f.app,
        "device",
        "link",
        &chat_id,
        ChatEvent::Permissions {
            current_mode: Some("plan".into()),
            modes: vec![ergent_protocol::ChatPermissionOption {
                id: "plan".into(),
                label: "Plan".into(),
                description: None,
            }],
            details: None,
        },
    )
    .await;
    let data = pending.await.unwrap();
    assert_eq!(data["data"]["currentMode"], "plan");
    assert_eq!(data["data"]["modes"][0]["id"], "plan");
}

#[tokio::test]
async fn permission_settings_survive_reopen_and_require_a_capable_agent() {
    for provider in [
        ChatProvider::Codex,
        ChatProvider::Ercode,
        ChatProvider::Antigravity,
        ChatProvider::Claude,
    ] {
        let mut f = Fixture::new(ChatSupport::Permissions).await;
        let (field, selected, reset) = if provider.uses_app_server() {
            ("permissionMode", "fullAccess", json!("default"))
        } else {
            ("providerMode", "plan", Value::Null)
        };
        let mut body = json!({"cwd":"/work","title":"Permissions","provider":provider});
        body[field] = json!(selected);
        let route = "/machines/device/chats";
        let created = read_json(f.post(route, &body)).await;
        let id = created["data"]["id"].as_str().unwrap();
        assert_eq!(created["data"][field], selected);
        let Some(AgentCommand::Chat {
            command:
                ChatCommand::Create {
                    settings: Some(settings),
                    ..
                },
            ..
        }) = f.commands.recv().await
        else {
            panic!("expected create");
        };
        assert_eq!(serde_json::to_value(&settings).unwrap()[field], selected);
        f.record(
            id,
            ChatEvent::Ready {
                thread_id: String::new(),
            },
        )
        .await;
        let path = format!("/chats/{id}");
        assert_eq!(
            read_json(f.get(&path, "alice")).await["data"]["chat"][field],
            selected
        );
        let turn = || json!({"requestId":Uuid::new_v4(),"text":"test"});
        read_json(f.post(&format!("{path}/turn"), &turn())).await;
        assert!(
            matches!(f.commands.recv().await, Some(AgentCommand::Chat {command:ChatCommand::Turn {settings:Some(s),..},..}) if s == settings)
        );
        f.record(
            id,
            ChatEvent::Ready {
                thread_id: "native".into(),
            },
        )
        .await;
        f.record(id, ChatEvent::Completed).await;
        f.app
            .hub
            .lock()
            .await
            .agents
            .get_mut("device")
            .unwrap()
            .chat_support = ChatSupport::Providers;
        assert_eq!(
            read_json(f.get(&path, "alice")).await["data"]["chat"]["canSend"],
            false
        );
        assert_eq!(
            f.post(
                &format!("{path}/turn"),
                &json!({"requestId":Uuid::new_v4(),"text":"test"})
            )
            .send()
            .await
            .unwrap()
            .status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            f.post(route, &body).send().await.unwrap().status(),
            StatusCode::CONFLICT
        );
        let restored =
            read_json(f.write(&path, &json!({(field):reset}), reqwest::Method::PATCH)).await;
        assert_eq!(restored["data"][field], reset);
        assert_eq!(restored["data"]["canSend"], false);
        f.app
            .hub
            .lock()
            .await
            .agents
            .get_mut("device")
            .unwrap()
            .chat_support = ChatSupport::Permissions;
        read_json(f.post(&format!("{path}/turn"), &turn())).await;
        assert!(
            matches!(f.commands.recv().await, Some(AgentCommand::Chat {command:ChatCommand::Turn {settings:Some(s),..},..}) if s == ChatSettings::default())
        );
        f.record(id, ChatEvent::Completed).await;
        f.app
            .hub
            .lock()
            .await
            .agents
            .get_mut("device")
            .unwrap()
            .chat_support = ChatSupport::Providers;
        assert_eq!(
            read_json(f.get(&path, "alice")).await["data"]["chat"]["canSend"],
            true
        );
    }
}

#[tokio::test]
async fn opening_a_native_chat_is_scoped_and_resumes_the_same_thread() {
    use ergent_protocol::{CodexEntry, CodexQuery};
    let mut f = Fixture::new(ChatSupport::Providers).await;
    let native = Uuid::new_v4().to_string();
    let mut ids = std::collections::HashSet::new();
    for provider in [ChatProvider::Codex, ChatProvider::Ercode] {
        let path = format!("/machines/device/{}/threads/{native}", provider.as_str());
        assert_eq!(
            f.get(
                &format!("/machines/device/{}/projects", provider.as_str()),
                "bob"
            )
            .send()
            .await
            .unwrap()
            .status(),
            StatusCode::NOT_FOUND
        );

        let mut chat_id = String::new();
        for attempt in 0..2 {
            let pending = tokio::spawn(read_json(f.post(&path, &json!({}))));
            let Some(AgentCommand::Chat {
                chat_id: lookup,
                command:
                    ChatCommand::BrowseCodex {
                        provider: listed_provider,
                        query: CodexQuery::Thread { id },
                    },
            }) = f.commands.recv().await
            else {
                panic!("expected lookup")
            };
            assert_eq!(listed_provider, provider);
            assert_eq!(id, native);
            lookup_response(
                &f.app,
                "device",
                "link",
                &lookup,
                ChatEvent::CodexPage {
                    entries: vec![CodexEntry {
                        id: native.clone(),
                        title: "Existing thread".into(),
                        cwd: "/work".into(),
                    }],
                    cursor: None,
                },
            )
            .await;
            let data = pending.await.unwrap();
            assert_eq!(data["data"]["nativeThreadId"], native);
            let id = data["data"]["id"].as_str().unwrap();
            let Some(AgentCommand::Chat {
                command:
                    ChatCommand::SyncCodex {
                        provider: synced_provider,
                        thread_id,
                        checkpoint,
                    },
                ..
            }) = f.commands.recv().await
            else {
                panic!("expected native history")
            };
            assert_eq!(synced_provider, provider);
            assert_eq!(data["data"]["provider"], provider.as_str());
            assert_eq!(thread_id, native);
            if attempt == 0 {
                chat_id = id.to_owned();
                assert!(checkpoint.is_empty());
            } else {
                assert_eq!(id, chat_id);
                assert_eq!(checkpoint, "past");
            }
            f.record(
                id,
                ChatEvent::CodexMessage {
                    turn: "past".into(),
                    item: "question".into(),
                    part: 0,
                    assistant: false,
                    text: "Earlier prompt".into(),
                },
            )
            .await;
            f.record(
                id,
                ChatEvent::CodexCheckpoint {
                    turn: "past".into(),
                },
            )
            .await;
            f.record(
                id,
                ChatEvent::Ready {
                    thread_id: native.clone(),
                },
            )
            .await;
        }
        let history = read_json(f.get(&format!("/chats/{chat_id}"), "alice")).await;
        assert_eq!(
            history["data"]["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["kind"] == "user")
                .count(),
            1
        );
        read_json(f.post(
            &format!("/chats/{chat_id}/turn"),
            &json!({"text":"Continue","requestId":Uuid::new_v4()}),
        ))
        .await;
        assert!(
            matches!(f.commands.recv().await,Some(AgentCommand::Chat{command:ChatCommand::Turn{provider:p,thread_id,native:true,..},..}) if p==provider && thread_id==native)
        );
        assert!(ids.insert(chat_id));
    }
}

#[tokio::test]
async fn provider_is_pinned_across_turns_and_checked_on_reconnect() {
    for provider in [ChatProvider::Antigravity, ChatProvider::Claude] {
        let mut f = Fixture::new(ChatSupport::Providers).await;
        let key = Uuid::new_v4().to_string();
        let body = json!({"provider":provider,"cwd":"/work","title":"Chat"});
        let route = "/machines/device/chats";
        let created = read_json(f.post(route, &body).header("idempotency-key", &key)).await;
        let id = created["data"]["id"].as_str().unwrap();
        assert_eq!(created["data"]["provider"], provider.as_str());
        assert!(
            matches!(f.commands.recv().await,Some(AgentCommand::Chat{command: ChatCommand::Create{provider:p,..},..}) if p==provider)
        );
        let codex = json!({"cwd":"/work","title":"Chat"});
        assert_eq!(
            f.post(route, &codex)
                .header("idempotency-key", &key)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::CONFLICT
        );
        let path = format!("/chats/{id}");
        assert_eq!(
            f.write(&path, &json!({"model":"wrong"}), reqwest::Method::PATCH)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::CONFLICT
        );
        f.record(
            id,
            ChatEvent::Ready {
                thread_id: String::new(),
            },
        )
        .await;
        assert_eq!(
            f.write(&path, &json!({"model":"wrong"}), reqwest::Method::PATCH)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        let turn = || json!({"requestId":Uuid::new_v4().to_string(),"text":"hello","images":[]});
        for thread in ["", "native-id"] {
            read_json(f.post(&format!("{path}/turn"), &turn())).await;
            assert!(
                matches!(f.commands.recv().await,Some(AgentCommand::Chat{command: ChatCommand::Turn{provider:p,thread_id,..},..}) if p==provider && thread_id==thread)
            );
            f.record(
                id,
                ChatEvent::Ready {
                    thread_id: "native-id".into(),
                },
            )
            .await;
            f.record(id, ChatEvent::Completed).await;
        }
        f.app
            .hub
            .lock()
            .await
            .agents
            .get_mut("device")
            .unwrap()
            .chat_support = ChatSupport::Library;
        let history = read_json(f.get(&path, "alice")).await;
        assert_eq!(history["data"]["chat"]["canSend"], false);
        assert_eq!(
            f.post(&format!("{path}/turn"), &turn())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            f.post(route, &body).send().await.unwrap().status(),
            StatusCode::CONFLICT
        );
    }
}

#[tokio::test]
async fn inference_settings_survive_resume_and_require_a_capable_agent() {
    let mut f = Fixture::new(ChatSupport::Inference).await;
    let key = Uuid::new_v4().to_string();
    let body =
        json!({"cwd":"/work","title":"Inference","reasoningEffort":"high","serviceTier":"fast"});
    let create = |payload: &Value| {
        f.post("/machines/device/chats", payload)
            .header("idempotency-key", &key)
    };
    let created = read_json(create(&body)).await;
    let id = created["data"]["id"].as_str().unwrap();
    let path = format!("/chats/{id}");
    assert_eq!(created["data"]["reasoningEffort"], "high");
    assert_eq!(created["data"]["serviceTier"], "fast");
    assert_eq!(read_json(create(&body)).await["data"]["id"], id);
    for (field, value) in [("reasoningEffort", "medium"), ("serviceTier", "default")] {
        let mut changed = body.clone();
        changed[field] = json!(value);
        assert_eq!(
            create(&changed).send().await.unwrap().status(),
            StatusCode::CONFLICT
        );
    }
    assert!(
        matches!(f.commands.try_recv().unwrap(), AgentCommand::Chat {
        command: ChatCommand::Create { settings: Some(ChatSettings {
            reasoning_effort: Some(e), service_tier: Some(ChatServiceTier::Fast), ..
        }), .. }, ..
    } if e == "high")
    );
    assert_eq!(
        f.write(
            &path,
            &json!({"reasoningEffort":"low"}),
            reqwest::Method::PATCH
        )
        .send()
        .await
        .unwrap()
        .status(),
        StatusCode::CONFLICT
    );
    f.record(
        id,
        ChatEvent::Ready {
            thread_id: "native-thread".into(),
        },
    )
    .await;
    let changed = read_json(f.write(
        &path,
        &json!({"serviceTier":"default"}),
        reqwest::Method::PATCH,
    ))
    .await;
    assert_eq!(changed["data"]["reasoningEffort"], "high");
    assert_eq!(changed["data"]["serviceTier"], "default");
    for invalid in [
        json!({"serviceTier":"fastest"}),
        json!({"reasoningEffort":"high\n"}),
    ] {
        assert_eq!(
            f.write(&path, &invalid, reqwest::Method::PATCH)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let message = json!({"text":"Resume","requestId":Uuid::new_v4().to_string()});
    let turn = format!("{path}/turn");
    read_json(f.post(&turn, &message)).await;
    assert!(
        matches!(f.commands.try_recv().unwrap(), AgentCommand::Chat {
        command: ChatCommand::Turn {thread_id, settings: Some(ChatSettings {
            reasoning_effort: Some(e), service_tier: Some(ChatServiceTier::Default), ..
        }), .. }, ..
    } if e == "high" && thread_id == "native-thread")
    );
    f.record(id, ChatEvent::Completed).await;
    f.app
        .hub
        .lock()
        .await
        .agents
        .get_mut("device")
        .unwrap()
        .chat_support = ChatSupport::Controls;
    let message = json!({"text":"Retry on old device","requestId":Uuid::new_v4().to_string()});
    assert_eq!(
        f.post(&turn, &message).send().await.unwrap().status(),
        StatusCode::CONFLICT
    );
    assert!(f.commands.try_recv().is_err());
    let cleared = read_json(f.write(
        &path,
        &json!({"reasoningEffort":null,"serviceTier":null}),
        reqwest::Method::PATCH,
    ))
    .await;
    assert!(
        cleared["data"]["reasoningEffort"].is_null() && cleared["data"]["serviceTier"].is_null()
    );
    read_json(f.post(&turn, &message)).await;
}

#[tokio::test]
async fn image_turn_survives_refresh_is_idempotent_and_belongs_to_its_owner() {
    let mut f = Fixture::new(ChatSupport::Basic).await;
    let db = f.db.clone();
    let new_chat = json!({"cwd":"/work","title":"Test"});
    let key = Uuid::new_v4().to_string();
    let created = read_json(
        f.post("/machines/device/chats", &new_chat)
            .header("idempotency-key", &key),
    )
    .await;
    let id = created["data"]["id"].as_str().unwrap();
    assert!(matches!(
        f.commands.recv().await,
        Some(AgentCommand::Chat {
            command: ChatCommand::Create { .. },
            ..
        })
    ));
    let duplicate = read_json(
        f.post("/machines/device/chats", &new_chat)
            .header("idempotency-key", &key),
    )
    .await;
    assert_eq!(duplicate["data"]["id"], id);
    let path = format!("/chats/{id}");
    let turn_path = format!("{path}/turn");
    record(
        &db,
        "device",
        "link",
        id,
        ChatEvent::Ready {
            thread_id: String::new(),
        },
    )
    .await
    .unwrap();

    let mut bytes = vec![42; 80 * 1024];
    bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    let image_url = format!("data:image/png;base64,{}", STANDARD.encode(&bytes));
    let input = json!({"requestId":Uuid::new_v4().to_string(),"text":"","images":[image_url]});
    assert!(f
        .post(&turn_path, &input)
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    assert!(f
        .post(&turn_path, &input)
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    let Some(AgentCommand::Chat {
        command: ChatCommand::Turn {
            images, thread_id, ..
        },
        ..
    }) = f.commands.recv().await
    else {
        panic!("missing turn");
    };
    assert_eq!(images, vec![image_url]);
    assert!(thread_id.is_empty());
    assert!(f.commands.try_recv().is_err());
    record(
        &db,
        "device",
        "link",
        id,
        ChatEvent::Ready {
            thread_id: "native-id".into(),
        },
    )
    .await
    .unwrap();
    record(
        &db,
        "other-device",
        "link",
        id,
        ChatEvent::Failed {
            message: "wrong device".into(),
        },
    )
    .await
    .unwrap();
    record(
        &db,
        "device",
        "link",
        id,
        ChatEvent::ApprovalRequested {
            request_id: "req".into(),
            text: "Allow file edit?".into(),
        },
    )
    .await
    .unwrap();
    let history = read_json(f.get(&path, "alice")).await;
    assert_eq!(history["data"]["chat"]["approval"]["requestId"], "req");
    let attachment = history["data"]["events"][1]["images"][0]
        .as_str()
        .unwrap()
        .strip_prefix("/api/v1")
        .unwrap();
    assert_eq!(
        f.get(attachment, "alice")
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap()
            .as_ref(),
        bytes
    );
    for restricted in [attachment, &path] {
        assert_eq!(
            f.get(restricted, "bob").send().await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
    }

    let approval = json!({"requestId":"req","allow":false});
    assert!(f
        .post(&format!("{path}/approval"), &approval)
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    assert!(matches!(
        f.commands.recv().await,
        Some(AgentCommand::Chat {
            command: ChatCommand::Approval { allow: false, .. },
            ..
        })
    ));
    assert_eq!(
        f.post(&format!("{path}/approval"), &approval)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    disconnect(&db, Some("old-link")).await.unwrap();
    record(
        &db,
        "device",
        "link",
        id,
        ChatEvent::ApprovalResolved {
            request_id: "req".into(),
        },
    )
    .await
    .unwrap();
    record(
        &db,
        "device",
        "link",
        id,
        ChatEvent::AssistantDelta {
            text: "hello".into(),
        },
    )
    .await
    .unwrap();
    disconnect(&db, Some("link")).await.unwrap();
    record(&db, "device", "link", id, ChatEvent::Completed)
        .await
        .unwrap();
    let cursor = history["data"]["events"][2]["id"].as_i64().unwrap();
    let resumed = read_json(f.get(&format!("{path}?after={cursor}"), "alice")).await;
    assert_eq!(resumed["data"]["chat"]["status"], "interrupted");
    assert_eq!(resumed["data"]["chat"]["canSend"], true);
    let incremental = resumed["data"]["events"].as_array().unwrap();
    assert_eq!(incremental.len(), 3);
    assert_eq!(incremental[1]["text"], "hello");
}

#[tokio::test]
async fn chat_controls_preserve_acknowledgements_and_attachment_access() {
    let mut f = Fixture::new(ChatSupport::Inference).await;
    let models_task = tokio::spawn(read_json(
        f.get("/machines/device/chat-models?cwd=/work", "alice"),
    ));
    let Some(AgentCommand::Chat {
        chat_id: query_id,
        command:
            ChatCommand::ListModels {
                provider: ChatProvider::Codex,
                cwd,
            },
    }) = f.commands.recv().await
    else {
        panic!("model request")
    };
    assert_eq!(cwd, "/work");
    lookup_response(
        &f.app,
        "device",
        "link",
        &query_id,
        ChatEvent::Models {
            defaults: None,
            models: vec![ergent_protocol::ChatModel {
                id: "my-model".into(),
                label: "My Model".into(),
                supported_reasoning_efforts: vec!["medium".into(), "high".into()],
                default_reasoning_effort: Some("medium".into()),
                supports_fast: true,
                is_default: true,
            }],
        },
    )
    .await;
    let catalog = models_task.await.unwrap();
    assert_eq!(catalog["data"]["inferenceControls"], true);
    assert_eq!(
        catalog["data"]["models"][0],
        json!({
            "id":"my-model","displayName":"My Model","supportedReasoningEfforts":["medium","high"],
            "defaultReasoningEffort":"medium","supportsFast":true,"isDefault":true
        })
    );

    let created=read_json(f.post("/machines/device/chats",&json!({"cwd":"/work","title":"Documents","model":"my-model","permissionMode":"alwaysAllow"}))).await;
    let id = created["data"]["id"].as_str().unwrap();
    let path = format!("/chats/{id}");
    assert!(matches!(
        f.commands.recv().await,
        Some(AgentCommand::Chat {
            command: ChatCommand::Create {
                settings: Some(ChatSettings {
                    permission_mode: PermissionMode::AlwaysAllow,
                    ..
                }),
                ..
            },
            ..
        })
    ));
    f.record(
        id,
        ChatEvent::Ready {
            thread_id: String::new(),
        },
    )
    .await;
    let turn = json!({"requestId":Uuid::new_v4().to_string(),"text":"Read this","files":[{"name":"说明.pdf","mime":"application/pdf","data":STANDARD.encode(b"%PDF-1.7\n")} ]});
    read_json(f.post(&format!("{path}/turn"), &turn)).await;
    let Some(AgentCommand::Chat {
        command:
            ChatCommand::Turn {
                files,
                settings: Some(settings),
                ..
            },
        ..
    }) = f.commands.recv().await
    else {
        panic!("turn")
    };
    assert_eq!(settings.model.as_deref(), Some("my-model"));
    assert_eq!(files[0].name, "说明.pdf");
    let history = read_json(f.get(&path, "alice")).await;
    let file = history["data"]["events"][1]["files"][0]["url"]
        .as_str()
        .unwrap()
        .strip_prefix("/api/v1")
        .unwrap();
    let response = f.get(file, "alice").send().await.unwrap();
    assert!(response.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .starts_with("attachment;"));
    assert_eq!(&response.bytes().await.unwrap()[..], b"%PDF-1.7\n");
    assert_eq!(
        f.get(file, "bob").send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    f.record(
        id,
        ChatEvent::TurnStarted {
            turn_id: "turn".into(),
        },
    )
    .await;
    let steer_path = format!("{path}/steer");
    let request = Uuid::new_v4().to_string();
    let steer = json!({"requestId":request,"expectedTurnId":"turn","text":"continue"});
    let mut stale = steer.clone();
    stale["expectedTurnId"] = json!("stale");
    assert_eq!(
        f.post(&steer_path, &stale).send().await.unwrap().status(),
        StatusCode::CONFLICT
    );
    for _ in 0..2 {
        assert_eq!(
            read_json(f.post(&steer_path, &steer)).await["data"]["queued"],
            true
        );
    }
    assert!(
        matches!(f.commands.try_recv().unwrap(),AgentCommand::Chat{command:ChatCommand::Steer{turn_id,..},..} if turn_id=="turn")
    );
    assert!(f.commands.try_recv().is_err());
    let history = read_json(f.get(&path, "alice")).await;
    assert!(!history["data"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["text"] == "continue"));
    f.record(
        id,
        ChatEvent::SteerResult {
            request_id: request.clone(),
            error: None,
        },
    )
    .await;
    assert_eq!(
        read_json(f.post(&steer_path, &steer)).await["data"]["accepted"],
        true
    );
    let qjson = json!([{"id":"choice","header":"Choose","question":"Which one?","isOther":false,"isSecret":false,"options":[{"label":"A","description":"Alpha"}]},{"id":"secret","header":"Secret","question":"Value?","isOther":false,"isSecret":true,"options":[]}]);
    f.record(
        id,
        ChatEvent::QuestionRequested {
            request_id: "q".into(),
            questions: serde_json::from_value(qjson).unwrap(),
        },
    )
    .await;
    assert_eq!(
        read_json(f.get(&path, "alice")).await["data"]["chat"]["question"]["questions"][0]["id"],
        "choice"
    );
    let answer_path = format!("{path}/answer");
    let mut answer =
        json!({"requestId":"q","answers":{"choice":["invalid"],"secret":["private-value"]}});
    assert_eq!(
        f.post(&answer_path, &answer).send().await.unwrap().status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    answer["answers"]["choice"] = json!(["A"]);
    read_json(f.post(&answer_path, &answer)).await;
    assert!(
        matches!(f.commands.try_recv().unwrap(),AgentCommand::Chat{command:ChatCommand::Answer{answers,..},..} if answers["secret"]==["private-value"])
    );
    f.record(
        id,
        ChatEvent::QuestionResolved {
            request_id: "q".into(),
        },
    )
    .await;
    let mut unconfirmed = steer.clone();
    unconfirmed["requestId"] = json!(Uuid::new_v4().to_string());
    read_json(f.post(&steer_path, &unconfirmed)).await;
    f.record(id, ChatEvent::Completed).await;
    assert_eq!(
        f.post(&steer_path, &unconfirmed)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let history = read_json(f.get(&path, "alice")).await;
    assert!(!history.to_string().contains("private-value"));
    assert!(history["data"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["kind"] == "steer_failed"));
    let patch = json!({"archived":true,"title":"Archived","model":null,"permissionMode":"default"});
    let result = read_json(f.write(&path, &patch, reqwest::Method::PATCH)).await;
    assert_eq!(result["data"]["archived"], true);
    assert!(result["data"]["model"].is_null());
    assert_eq!(
        read_json(f.get("/machines/device/chats", "alice")).await["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        read_json(f.get("/machines/device/chats?archived=true", "alice")).await["data"]["items"][0]
            ["id"],
        id
    );
    read_json(f.write(&path, &json!({"archived":false}), reqwest::Method::PATCH)).await;
    assert_eq!(
        read_json(f.get("/machines/device/chats", "alice")).await["data"]["items"][0]["id"],
        id
    );
}

#[tokio::test]
async fn fork_is_idempotent_and_shared_snapshots_are_revocable() {
    let mut f = Fixture::new(ChatSupport::CliActions).await;
    let created = read_json(f.post(
        "/machines/device/chats",
        &json!({"title":"Main","cwd":"/project"}),
    ))
    .await;
    let id = created["data"]["id"].as_str().unwrap();
    f.commands.recv().await.unwrap();
    f.record(
        id,
        ChatEvent::Ready {
            thread_id: "parent".into(),
        },
    )
    .await;
    let fork = format!("/chats/{id}/fork");
    let request = json!({"requestId":Uuid::new_v4(),"side":false,"newWorktree":true});
    let child = read_json(f.post(&fork, &request)).await;
    assert!(child["data"]["cwd"]
        .as_str()
        .unwrap()
        .starts_with("/project-worktree-"));
    assert!(
        matches!(f.commands.recv().await,Some(AgentCommand::Chat {command:ChatCommand::Fork{source,new_cwd:Some(_),..},..}) if source=="parent")
    );
    assert_eq!(
        read_json(f.post(&fork, &request)).await["data"]["id"],
        child["data"]["id"]
    );
    assert!(f.commands.try_recv().is_err());
    let share = format!("/chats/{id}/share");
    assert_eq!(
        f.post(&share, &json!({})).send().await.unwrap().status(),
        StatusCode::CONFLICT
    );
    for (kind, text) in [
        ("user", "hello"),
        ("activity", "private tool output"),
        ("assistant_delta", "hello "),
        ("assistant_delta", "world"),
    ] {
        sqlx::query("INSERT INTO chat_events(chat_id,kind,text) VALUES(?,?,?)")
            .bind(id)
            .bind(kind)
            .bind(text)
            .execute(&f.db)
            .await
            .unwrap();
    }
    assert_eq!(
        f.get(&share, "bob").send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let res = read_json(f.post(&share, &json!({}))).await;
    let token = res["data"]["token"].as_str().unwrap();
    let link = format!("{}/shared-chats/{token}", f.origin);
    assert_eq!(
        read_json(f.client.get(&link)).await["data"]["messages"],
        json!([["user", "hello"], ["assistant", "hello world"]])
    );
    read_json(f.write(&share, &json!({}), reqwest::Method::DELETE)).await;
    assert_eq!(
        f.client.get(&link).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
}
