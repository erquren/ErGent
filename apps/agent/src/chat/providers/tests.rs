use super::*;

#[tokio::test]
async fn approval_is_once_only_and_streams_finish_without_duplicate_text() {
    for provider in [ChatProvider::Antigravity, ChatProvider::Claude] {
        let (client, agent) = tokio::io::duplex(8192);
        let (cr, cw) = tokio::io::split(client);
        let (ar, aw) = tokio::io::split(agent);
        let (events, mut messages) = mpsc::channel(8);
        let out = Output {
            chat_id: "chat".into(),
            events,
        };
        let (control, controls) = mpsc::channel(4);
        let session = match provider {
            ChatProvider::Antigravity => Session::Antigravity("session".into()),
            _ => Session::Claude(claude::Stream::new("session".into(), false)),
        };
        let run = async {
            let mut rpc = Rpc::new(cr, cw);
            rpc.jsonrpc = provider == ChatProvider::Antigravity;
            watch(&mut rpc, session, &out, controls).await.unwrap()
        };
        let serve = async {
            let mut peer = Rpc::new(ar, aw);
            let acp = provider == ChatProvider::Antigravity;
            let request = if acp {
                json!({"id":7,"method":"session/request_permission","params":{"sessionId":"session","toolCall":{"title":"Read","rawInput":{"path":"demo"}},"options":[{"kind":"allow_always","optionId":"forever"},{"kind":"allow_once","optionId":"once"}]}})
            } else {
                json!({"type":"control_request","request_id":"ask","request":{"subtype":"can_use_tool","tool_name":"Read","input":{"path":"demo"}}})
            };
            peer.write(request).await.unwrap();
            let Some(AgentEvent::Chat {
                event: ChatEvent::ApprovalRequested { request_id, text },
                ..
            }) = messages.recv().await
            else {
                panic!("expected approval")
            };
            assert!(text.contains("demo"));
            control
                .send(ChatCommand::Approval {
                    request_id,
                    allow: true,
                })
                .await
                .unwrap();
            let reply = peer.read().await.unwrap();
            if acp {
                assert_eq!(
                    reply,
                    json!({"jsonrpc":"2.0","id":7,"result":{"outcome":{"outcome":"selected","optionId":"once"}}})
                );
                peer.write(json!({"method":"session/update","params":{"sessionId":"session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hello"}}}})).await.unwrap();
                peer.write(json!({"id":3,"result":{"stopReason":"end_turn"}}))
                    .await
                    .unwrap();
            } else {
                assert_eq!(reply["response"]["request_id"], "ask");
                assert_eq!(
                    reply["response"]["response"],
                    json!({"behavior":"allow","updatedInput":{"path":"demo"}})
                );
                peer.write(json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hello"}}})).await.unwrap();
                peer.write(json!({"type":"assistant","message":{"content":[{"type":"text","text":"hello"}]}})).await.unwrap();
                peer.write(json!({"type":"result","subtype":"success","result":"hello"}))
                    .await
                    .unwrap();
            }
        };
        let (event, ()) = tokio::join!(run, serve);
        assert!(matches!(event, ChatEvent::Completed));
        assert!(matches!(
            messages.try_recv(),
            Ok(AgentEvent::Chat {
                event: ChatEvent::ApprovalResolved { .. },
                ..
            })
        ));
        assert!(
            matches!(messages.try_recv(),Ok(AgentEvent::Chat{event:ChatEvent::AssistantDelta{text},..}) if text=="hello")
        );
        assert!(messages.try_recv().is_err());
    }
}

#[tokio::test]
async fn stopping_cancels_pending_acp_permissions() {
    let (client, agent) = tokio::io::duplex(8192);
    let (cr, cw) = tokio::io::split(client);
    let (ar, aw) = tokio::io::split(agent);
    let (events, mut messages) = mpsc::channel(4);
    let out = Output {
        chat_id: "chat".into(),
        events,
    };
    let (control, controls) = mpsc::channel(4);
    let run = async {
        let mut rpc = Rpc::new(cr, cw);
        rpc.jsonrpc = true;
        watch(&mut rpc, Session::Antigravity("s".into()), &out, controls)
            .await
            .unwrap()
    };
    let serve = async {
        let mut peer = Rpc::new(ar, aw);
        peer.write(json!({"id":5,"method":"session/request_permission","params":{"sessionId":"s","toolCall":{"title":"Read"},"options":[{"kind":"allow_once","optionId":"yes"},{"kind":"reject_once","optionId":"no"}]}})).await.unwrap();
        assert!(matches!(
            messages.recv().await,
            Some(AgentEvent::Chat {
                event: ChatEvent::ApprovalRequested { .. },
                ..
            })
        ));
        control.send(ChatCommand::Interrupt).await.unwrap();
        let cancel = peer.read().await.unwrap();
        assert_eq!(cancel["method"], "session/cancel");
        assert_eq!(cancel["params"]["sessionId"], "s");
        assert_eq!(
            peer.read().await.unwrap(),
            json!({"jsonrpc":"2.0","id":5,"result":{"outcome":{"outcome":"cancelled"}}})
        );
        peer.write(json!({"id":3,"result":{"stopReason":"cancelled"}}))
            .await
            .unwrap();
    };
    let (event, ()) = tokio::join!(run, serve);
    assert!(matches!(event, ChatEvent::Interrupted));
}

#[tokio::test]
#[ignore = "requires agy and claude on PATH; initializes both CLIs without model turns"]
async fn installed_providers_initialize_drafts() {
    let cwd = std::env::temp_dir();
    for provider in [ChatProvider::Antigravity, ChatProvider::Claude] {
        let (events, _rx) = mpsc::channel(4);
        let (_tx, controls) = mpsc::channel(4);
        let out = Output {
            chat_id: "test".into(),
            events,
        };
        let event = run(
            provider,
            cwd.to_str().unwrap(),
            "",
            None,
            None,
            &out,
            controls,
        )
        .await
        .unwrap();
        assert!(matches!(event,ChatEvent::Ready{thread_id} if thread_id.is_empty()));
    }
}
