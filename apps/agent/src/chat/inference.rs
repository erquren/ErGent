use super::{AsyncRead, AsyncWrite, ChatModel, ChatSettings, Rpc};
use anyhow::{ensure, Context, Result};
use ergent_protocol::{ChatEvent, ChatModelDefaults, ChatServiceTier};
use serde_json::{json, Value};
use std::collections::HashSet;

struct CatalogModel {
    model: ChatModel,
    fast_tier: Option<String>,
    has_service_tiers: bool,
}

impl CatalogModel {
    fn from_native(row: &Value) -> Result<Self> {
        let id = row["model"]
            .as_str()
            .or_else(|| row["id"].as_str())
            .context("模型缺少 ID")?;
        let fast_tier = match row["serviceTiers"].as_array() {
            Some(tiers) => tiers.iter().find_map(|tier| {
                let id = tier["id"].as_str()?;
                (matches!(id, "priority" | "fast")
                    || tier["name"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("fast")))
                .then(|| id.to_string())
            }),
            None => row["additionalSpeedTiers"].as_array().and_then(|tiers| {
                tiers.iter().find_map(|v| {
                    v.as_str()
                        .filter(|s| matches!(*s, "fast" | "priority"))
                        .map(str::to_owned)
                })
            }),
        };
        let model = ChatModel {
            id: id.into(),
            label: row["displayName"].as_str().unwrap_or(id).into(),
            supported_reasoning_efforts: row["supportedReasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| entry["reasoningEffort"].as_str().map(str::to_owned))
                .collect(),
            default_reasoning_effort: row["defaultReasoningEffort"].as_str().map(str::to_owned),
            is_default: row["isDefault"].as_bool().unwrap_or(false),
            supports_fast: fast_tier.is_some(),
        };
        Ok(Self {
            model,
            fast_tier,
            has_service_tiers: row["serviceTiers"].is_array(),
        })
    }
}

async fn catalog<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
) -> Result<Vec<CatalogModel>> {
    let mut models = Vec::new();
    let mut ids = HashSet::new();
    let mut cursors = HashSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let result = rpc
            .setup_call(2, "model/list", json!({"limit":100,"cursor":cursor}))
            .await?;
        for row in result["data"]
            .as_array()
            .context("Codex 模型列表格式无效")?
        {
            let entry = CatalogModel::from_native(row)?;
            if !entry.model.id.is_empty() && ids.insert(entry.model.id.clone()) {
                models.push(entry);
            }
        }
        let Some(next) = result["nextCursor"].as_str().filter(|s| !s.is_empty()) else {
            break;
        };
        ensure!(
            cursors.insert(next.to_owned()) && cursors.len() < 128,
            "Codex 模型列表分页异常"
        );
        cursor = Some(next.to_owned());
    }
    Ok(models)
}

pub(super) async fn list_models<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    cwd: &str,
) -> Result<ChatEvent> {
    let mut models: Vec<_> = catalog(rpc).await?.into_iter().map(|e| e.model).collect();
    // A temporary thread resolves the same profile as a new conversation,
    // including models outside the catalog. It never starts a model turn.
    let defaults = rpc
        .setup_call(7, "thread/start", json!({"cwd":cwd,"ephemeral":true}))
        .await
        .ok()
        .map(|thread| ChatModelDefaults {
            model: thread["model"].as_str().map(str::to_owned),
            reasoning_effort: thread["reasoningEffort"].as_str().map(str::to_owned),
            service_tier: thread["serviceTier"].as_str().map(str::to_owned),
            sandbox: thread["sandbox"]["type"].as_str().map(str::to_owned),
            approval_policy: thread["approvalPolicy"].as_str().map(str::to_owned),
        });
    for entry in &mut models {
        entry.is_default =
            defaults.as_ref().and_then(|d| d.model.as_deref()) == Some(entry.id.as_str());
    }
    let event = ChatEvent::Models { models, defaults };
    ensure!(
        serde_json::to_vec(&event)?.len() < ergent_protocol::MAX_MESSAGE - 1024,
        "Codex 模型列表超过传输上限"
    );
    Ok(event)
}

pub(super) fn needs_defaults(settings: &ChatSettings, resuming: bool) -> bool {
    (resuming
        && (settings.model.is_none()
            || settings.permission_mode == super::PermissionMode::Default
            || settings.reasoning_effort.is_none()
            || settings.service_tier.is_none()))
        || (settings.model.is_none()
            && (settings.reasoning_effort.is_some()
                || settings.service_tier == Some(ChatServiceTier::Fast)))
}

#[derive(Default)]
pub(super) struct Overrides {
    effort: Option<String>,
    // As in Codex, omitted inherits a tier and present null clears it.
    tier: Option<Option<String>>,
    restoring_defaults: bool,
}

pub(super) async fn resolve<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    rpc: &mut Rpc<R, W>,
    settings: &ChatSettings,
    defaults: Option<&Value>,
    resuming: bool,
) -> Result<Overrides> {
    let defaults = defaults.unwrap_or(&Value::Null);
    let models = if settings.reasoning_effort.is_some() || settings.service_tier.is_some() {
        catalog(rpc).await?
    } else {
        Vec::new()
    };
    let entry = if settings.reasoning_effort.is_some()
        || settings.service_tier == Some(ChatServiceTier::Fast)
    {
        let model = settings
            .model
            .as_deref()
            .or_else(|| defaults["model"].as_str())
            .context("Codex 未返回默认模型")?;
        Some(
            models
                .iter()
                .find(|e| e.model.id == model)
                .with_context(|| {
                    format!("设备模型列表中没有 {model}，请重新选择模型或使用设备默认设置")
                })?,
        )
    } else {
        None
    };

    let effort = if let Some(effort) = &settings.reasoning_effort {
        ensure!(
            entry
                .as_ref()
                .is_some_and(|e| e.model.supported_reasoning_efforts.contains(effort)),
            "当前模型不支持推理强度 {effort}"
        );
        Some(effort.clone())
    } else {
        defaults["reasoningEffort"].as_str().map(str::to_owned)
    };
    let tier = match settings.service_tier {
        Some(ChatServiceTier::Fast) => Some(Some(
            entry
                .and_then(|e| e.fast_tier.clone())
                .context("当前模型不支持 Fast")?,
        )),
        // Earlier releases accepted only the native enum fast/flex; null
        // explicitly clears the tier there. Newer releases accept "default".
        Some(ChatServiceTier::Default) => Some(
            models
                .iter()
                .any(|m| m.has_service_tiers)
                .then(|| "default".to_owned()),
        ),
        None => resuming.then(|| defaults["serviceTier"].as_str().map(str::to_owned)),
    };
    Ok(Overrides {
        effort,
        tier,
        restoring_defaults: resuming,
    })
}

impl Overrides {
    pub(super) fn apply_thread(&self, params: &mut Value) {
        if let Some(effort) = &self.effort {
            params["config"] = json!({"model_reasoning_effort":effort});
        }
        if let Some(tier) = &self.tier {
            params["serviceTier"] = json!(tier);
        }
    }

    pub(super) async fn apply_turn<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
        &self,
        rpc: &mut Rpc<R, W>,
        thread: &Value,
        params: &mut Value,
    ) -> Result<()> {
        if let Some(effort) = &self.effort {
            params["effort"] = json!(effort);
        } else if self.restoring_defaults && !thread["reasoningEffort"].is_null() {
            // No configured effort in the fresh thread, but resume restored an old
            // explicit override. Use the current model's catalog default.
            let model = thread["model"].as_str().context("Codex 未返回会话模型")?;
            let effort = catalog(rpc)
                .await?
                .into_iter()
                .find(|e| e.model.id == model)
                .and_then(|e| e.model.default_reasoning_effort)
                .context("无法恢复模型的默认推理强度，请选择明确的强度")?;
            params["effort"] = json!(effort);
        }
        if let Some(tier) = &self.tier {
            params["serviceTier"] = json!(tier);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, split};

    fn sample() -> Value {
        json!({"model":"agent", "supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"xhigh"}],
            "defaultReasoningEffort":"low","serviceTiers":[{"id":"priority","name":"Fast"}]})
    }

    #[test]
    fn fast_tier_uses_current_catalog_or_legacy_metadata() {
        let current = CatalogModel::from_native(&sample()).unwrap();
        assert!(current.model.supports_fast);
        assert_eq!(current.fast_tier.as_deref(), Some("priority"));
        assert_eq!(current.model.supported_reasoning_efforts, ["low", "xhigh"]);
        let legacy =
            CatalogModel::from_native(&json!({"id":"old","additionalSpeedTiers":["fast"]}))
                .unwrap();
        assert_eq!(legacy.fast_tier.as_deref(), Some("fast"));
        let standard = CatalogModel::from_native(
            &json!({"id":"standard","serviceTiers":[{"id":"ultrafast","name":"Ultrafast"}]}),
        )
        .unwrap();
        assert!(!standard.model.supports_fast);
    }

    async fn answer_catalog<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
        rpc: &mut Rpc<R, W>,
        model: Value,
    ) {
        let req = rpc.read().await.unwrap();
        assert_eq!(req["method"], "model/list");
        rpc.write(json!({"id":req["id"],"result":{"data":[model]}}))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn validates_selections_and_applies_native_fields_to_threads_and_turns() {
        let (a, b) = duplex(4096);
        let (ar, aw) = split(a);
        let (br, bw) = split(b);
        let mut rpc = Rpc::new(ar, aw);
        let mut native = Rpc::new(br, bw);
        let mut settings = ChatSettings {
            reasoning_effort: Some("xhigh".into()),
            service_tier: Some(ChatServiceTier::Fast),
            ..Default::default()
        };
        let defaults = json!({"model":"agent","reasoningEffort":"medium","serviceTier":"default"});
        let (resolution, ()) = tokio::join!(
            resolve(&mut rpc, &settings, Some(&defaults), true),
            answer_catalog(&mut native, sample())
        );
        let overrides = resolution.unwrap();
        let mut params = json!({});
        overrides.apply_thread(&mut params);
        assert_eq!(
            params,
            json!({"config":{"model_reasoning_effort":"xhigh"},"serviceTier":"priority"})
        );
        let mut turn = json!({});
        overrides
            .apply_turn(&mut rpc, &defaults, &mut turn)
            .await
            .unwrap();
        assert_eq!(turn, json!({"effort":"xhigh","serviceTier":"priority"}));

        settings.reasoning_effort = Some("ultra".into());
        let (resolution, ()) = tokio::join!(
            resolve(&mut rpc, &settings, Some(&defaults), false),
            answer_catalog(&mut native, sample())
        );
        assert!(resolution.is_err());
        settings.reasoning_effort = None;
        let (resolution, ()) = tokio::join!(
            resolve(&mut rpc, &settings, Some(&defaults), false),
            answer_catalog(&mut native, json!({"id":"agent"}))
        );
        assert!(resolution.is_err());
    }

    #[tokio::test]
    async fn standard_speed_and_inherited_defaults_replace_prior_fast_and_effort() {
        let (a, b) = duplex(4096);
        let (ar, aw) = split(a);
        let (br, bw) = split(b);
        let mut rpc = Rpc::new(ar, aw);
        let mut native = Rpc::new(br, bw);
        let defaults = json!({"model":"agent","reasoningEffort":"low","serviceTier":"priority"});
        let old_thread =
            json!({"model":"agent","reasoningEffort":"xhigh","serviceTier":"priority"});
        for (setting, catalog, expected) in [
            (None, None, json!("priority")),
            (
                Some(ChatServiceTier::Default),
                Some(sample()),
                json!("default"),
            ),
            (
                Some(ChatServiceTier::Default),
                Some(json!({"id":"legacy"})),
                Value::Null,
            ),
        ] {
            let settings = ChatSettings {
                service_tier: setting,
                ..Default::default()
            };
            let resolution = resolve(&mut rpc, &settings, Some(&defaults), true);
            let overrides = match catalog {
                Some(row) => tokio::join!(resolution, answer_catalog(&mut native, row)).0,
                None => resolution.await,
            }
            .unwrap();
            let mut params = json!({});
            overrides
                .apply_turn(&mut rpc, &old_thread, &mut params)
                .await
                .unwrap();
            assert_eq!(params, json!({"effort":"low","serviceTier":expected}));
        }

        let clean = json!({"model":"agent","reasoningEffort":null,"serviceTier":null});
        let overrides = resolve(&mut rpc, &ChatSettings::default(), Some(&clean), true)
            .await
            .unwrap();
        let mut params = json!({});
        let (result, ()) = tokio::join!(
            overrides.apply_turn(&mut rpc, &old_thread, &mut params),
            answer_catalog(&mut native, sample())
        );
        result.unwrap();
        assert_eq!(params, json!({"effort":"low","serviceTier":null}));
    }
}
