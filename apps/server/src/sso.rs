use crate::{
    auth,
    oidc::Provider,
    storage::{hash, secret},
    ApiError, App,
};
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Redirect, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use uuid::Uuid;

const FLOW_TTL: Duration = Duration::from_secs(300);
const MAX_PENDING: usize = 512;
const FAILED: &str = "/?oidc_error=1";

pub(crate) struct Sso {
    provider: Provider,
    bindings: HashMap<String, Uuid>,
    pending: Mutex<HashMap<String, Pending>>,
}

struct Pending {
    browser_hash: String,
    nonce: String,
    verifier: String,
    previous_session: Option<String>,
    expires: Instant,
}

impl Sso {
    pub(crate) fn from_env(origin: &str) -> anyhow::Result<Option<Self>> {
        let names = [
            "ERGENT_OIDC_ISSUER",
            "ERGENT_OIDC_CLIENT_ID",
            "ERGENT_OIDC_CLIENT_SECRET",
            "ERGENT_OIDC_BINDINGS",
        ];
        let values = names.map(std::env::var_os);
        if values.iter().all(Option::is_none) {
            return Ok(None);
        }
        let [issuer, client_id, secret, bindings] = values;
        let value = |raw: Option<std::ffi::OsString>| {
            raw.and_then(|s| s.into_string().ok())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("OIDC 配置缺失或格式无效"))
        };
        Self::new(
            origin,
            &value(issuer)?,
            &value(client_id)?,
            &value(secret)?,
            &value(bindings)?,
        )
        .map(Some)
    }

    fn new(
        origin: &str,
        issuer: &str,
        id: &str,
        secret: &str,
        bindings: &str,
    ) -> anyhow::Result<Self> {
        crate::origin::validate(origin, false)?;
        let bindings: HashMap<String, Uuid> = serde_json::from_str(bindings).map_err(|_| {
            anyhow::anyhow!("ERGENT_OIDC_BINDINGS 需要 sub 到本地用户 UUID 的 JSON 对象")
        })?;
        anyhow::ensure!(
            !bindings.is_empty()
                && bindings.keys().all(|sub| !sub.trim().is_empty()
                    && sub.len() <= 255
                    && !sub.chars().any(char::is_control)),
            "OIDC 绑定需要有效的 sub"
        );
        let provider = Provider::new(
            issuer,
            id,
            secret,
            &format!("{origin}/api/auth/oidc/callback"),
        )?;
        Ok(Self {
            provider,
            bindings,
            pending: Mutex::new(HashMap::new()),
        })
    }

    async fn take(&self, state: &str, browser: &str) -> Option<Pending> {
        let mut flows = self.pending.lock().await;
        let pending = flows.get(state)?;
        if pending.browser_hash != hash(browser) {
            return None;
        }
        flows
            .remove(state)
            .filter(|flow| flow.expires > Instant::now())
    }
}

fn cookie_name(app: &App) -> &'static str {
    if app.origin.starts_with("https:") {
        "__Host-ergent_oidc"
    } else {
        "ergent_oidc"
    }
}

fn flow_cookie(app: &App, value: &str, age: u64) -> String {
    let name = cookie_name(app);
    let secure = if app.origin.starts_with("https:") {
        "; Secure"
    } else {
        ""
    };
    format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{secure}")
}

fn browser_cookie<'a>(app: &App, headers: &'a HeaderMap) -> Option<&'a str> {
    let name = cookie_name(app);
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|v| v.trim().split_once('='))
        .find_map(|(key, value)| (key == name && !value.is_empty()).then_some(value))
}

fn redirect(path: &str) -> Response {
    let mut response = Redirect::to(path).into_response();
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

fn add_cookie(response: &mut Response, cookie: String) {
    // Both cookie values consist exclusively of generated base64url or fixed ASCII.
    response
        .headers_mut()
        .append(header::SET_COOKIE, cookie.parse().expect("valid cookie"));
}

pub(crate) async fn status(State(app): State<App>) -> Json<serde_json::Value> {
    Json(json!({"data":{"enabled":app.sso.is_some()}}))
}

pub(crate) async fn start(State(app): State<App>, headers: HeaderMap) -> Response {
    let Some(sso) = &app.sso else {
        return redirect(FAILED);
    };
    let state = secret();
    let browser = secret();
    let nonce = secret();
    let verifier = secret();
    {
        let mut flows = sso.pending.lock().await;
        let now = Instant::now();
        let previous_browser = browser_cookie(&app, &headers).map(hash);
        flows.retain(|_, flow| {
            flow.expires > now && Some(&flow.browser_hash) != previous_browser.as_ref()
        });
        if flows.len() >= MAX_PENDING {
            return redirect(FAILED);
        }
        flows.insert(
            state.clone(),
            Pending {
                browser_hash: hash(&browser),
                nonce: nonce.clone(),
                verifier: verifier.clone(),
                // The normal Strict session cookie can be absent on a cross-site callback.
                previous_session: auth::cookie(&headers).map(|token| hash(&token)),
                expires: now + FLOW_TTL,
            },
        );
    }
    match sso.provider.start(&state, &nonce, &verifier).await {
        Ok(url) => {
            let mut response = redirect(&url);
            add_cookie(
                &mut response,
                flow_cookie(&app, &browser, FLOW_TTL.as_secs()),
            );
            response
        }
        Err(_) => {
            sso.pending.lock().await.remove(&state);
            redirect(FAILED)
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct Callback {
    state: String,
    code: Option<String>,
    error: Option<String>,
}

pub(crate) async fn callback(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Callback>, QueryRejection>,
) -> Response {
    let (Some(sso), Some(browser), Ok(Query(query))) =
        (&app.sso, browser_cookie(&app, &headers), query)
    else {
        return redirect(FAILED);
    };
    let Some(flow) = sso.take(&query.state, browser).await else {
        return redirect(FAILED);
    };
    let mut response = match complete(&app, sso, query, flow).await {
        Ok(token) => {
            let mut response = redirect("/");
            add_cookie(
                &mut response,
                auth::set_cookie(&app, &token, auth::SESSION_AGE),
            );
            response
        }
        Err(_) => redirect(FAILED),
    };
    add_cookie(&mut response, flow_cookie(&app, "", 0));
    response
}

async fn complete(
    app: &App,
    sso: &Sso,
    query: Callback,
    flow: Pending,
) -> Result<String, ApiError> {
    let code = query
        .code
        .filter(|c| !c.is_empty() && query.error.is_none())
        .ok_or_else(ApiError::unauthorized)?;
    let sub = sso
        .provider
        .exchange(&code, &flow.nonce, &flow.verifier)
        .await
        .map_err(|_| ApiError::unauthorized())?;
    mapped_session(app, sso, &sub, flow.previous_session.as_deref()).await
}

async fn mapped_session(
    app: &App,
    sso: &Sso,
    sub: &str,
    previous: Option<&str>,
) -> Result<String, ApiError> {
    let local_id = sso
        .bindings
        .get(sub)
        .ok_or_else(ApiError::unauthorized)?
        .to_string();
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let user: String = sqlx::query_scalar("SELECT id FROM users WHERE id=?")
        .bind(&local_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    let (token, _) = auth::issue_session(&mut tx, &user, previous).await?;
    tx.commit().await?;
    if let Some(hash) = previous {
        app.close_auth(hash).await;
    }
    Ok(token)
}

#[cfg(test)]
mod tests;
