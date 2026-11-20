use std::{future::Future, io, pin::Pin, time::Duration};

use anyhow::{anyhow, ensure, Context, Result};
use openidconnect::{
    core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata},
    reqwest, AccessTokenHash, AsyncHttpClient, AuthorizationCode, ClientId, ClientSecret,
    CsrfToken, EndpointMaybeSet, EndpointNotSet, EndpointSet, HttpRequest, HttpResponse, IssuerUrl,
    Nonce, OAuth2TokenResponse, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, TokenResponse,
};
use url::{Host, Url};

type DiscoveredClient = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

pub(crate) struct Provider {
    issuer: IssuerUrl,
    client_id: ClientId,
    secret: ClientSecret,
    redirect_uri: RedirectUrl,
    transport: Transport,
}

struct Transport {
    client: reqwest::Client,
    allow_loopback_http: bool,
}

impl<'a> AsyncHttpClient<'a> for Transport {
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<HttpResponse>> + Send + Sync + 'a>>;

    fn call(&'a self, request: HttpRequest) -> Self::Future {
        Box::pin(async move {
            let url = Url::parse(&request.uri().to_string()).map_err(io::Error::other)?;
            validate_transport(&url, self.allow_loopback_http).map_err(io::Error::other)?;
            self.client.call(request).await.map_err(io::Error::other)
        })
    }
}

fn validate_transport(url: &Url, allow_loopback_http: bool) -> Result<()> {
    let is_loopback = match url.host() {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(addr)) => addr.is_loopback(),
        Some(Host::Ipv6(addr)) => addr.is_loopback(),
        None => false,
    };
    ensure!(
        url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && (url.scheme() == "https"
                || (allow_loopback_http && url.scheme() == "http" && is_loopback)),
        "OIDC URLs require HTTPS or a loopback HTTP development address"
    );
    Ok(())
}

fn pkce_verifier(verifier: &str) -> Result<PkceCodeVerifier> {
    ensure!(
        (43..=128).contains(&verifier.len())
            && verifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b)),
        "invalid OIDC PKCE verifier"
    );
    Ok(PkceCodeVerifier::new(verifier.to_owned()))
}

impl Provider {
    pub(crate) fn new(
        issuer: &str,
        client_id: &str,
        client_secret: &str,
        redirect_uri: &str,
    ) -> Result<Self> {
        ensure!(
            !client_id.trim().is_empty() && !client_secret.trim().is_empty(),
            "OIDC credentials are incomplete"
        );
        let issuer = IssuerUrl::new(issuer.to_owned()).context("invalid OIDC issuer URL")?;
        let redirect_uri =
            RedirectUrl::new(redirect_uri.to_owned()).context("invalid OIDC callback URL")?;
        validate_transport(issuer.url(), true)?;
        validate_transport(redirect_uri.url(), true)?;
        ensure!(
            issuer.url().query().is_none() && redirect_uri.url().query().is_none(),
            "OIDC configuration URLs must not contain query parameters"
        );
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(10))
            .build()
            .context("could not build OIDC HTTP client")?;
        Ok(Self {
            transport: Transport {
                client: http,
                allow_loopback_http: issuer.url().scheme() == "http",
            },
            issuer,
            client_id: ClientId::new(client_id.to_owned()),
            secret: ClientSecret::new(client_secret.to_owned()),
            redirect_uri,
        })
    }

    async fn client(&self) -> Result<DiscoveredClient> {
        // Discovery also downloads the signing keys. Apply the transport policy to both requests.
        let metadata = CoreProviderMetadata::discover_async(self.issuer.clone(), &self.transport)
            .await
            .map_err(|_| anyhow!("OIDC discovery or signing key retrieval failed"))?;
        validate_transport(
            metadata.authorization_endpoint().url(),
            self.transport.allow_loopback_http,
        )?;
        let token_endpoint = metadata
            .token_endpoint()
            .context("OIDC token endpoint is missing")?;
        validate_transport(token_endpoint.url(), self.transport.allow_loopback_http)?;
        Ok(CoreClient::from_provider_metadata(
            metadata,
            self.client_id.clone(),
            Some(self.secret.clone()),
        )
        .set_redirect_uri(self.redirect_uri.clone()))
    }

    pub(crate) async fn start(&self, state: &str, nonce: &str, verifier: &str) -> Result<String> {
        ensure!(
            !state.is_empty() && !nonce.is_empty(),
            "missing OIDC transaction parameters"
        );
        let challenge = PkceCodeChallenge::from_code_verifier_sha256(&pkce_verifier(verifier)?);
        let client = self.client().await?;
        let state = CsrfToken::new(state.to_owned());
        let nonce = Nonce::new(nonce.to_owned());
        let (url, _, _) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                move || state,
                move || nonce,
            )
            .set_pkce_challenge(challenge)
            .url();
        Ok(url.into())
    }

    pub(crate) async fn exchange(&self, code: &str, nonce: &str, verifier: &str) -> Result<String> {
        ensure!(
            !code.is_empty() && !nonce.is_empty(),
            "missing OIDC callback parameters"
        );
        let verifier = pkce_verifier(verifier)?;
        let client = self.client().await?;
        let token_response = client
            .exchange_code(AuthorizationCode::new(code.to_owned()))?
            .set_pkce_verifier(verifier)
            .request_async(&self.transport)
            .await
            .map_err(|_| anyhow!("OIDC code exchange failed"))?;
        let id_token = token_response
            .id_token()
            .context("OIDC ID token is missing")?;
        let verifier = client.id_token_verifier();
        let claims = id_token
            .claims(&verifier, &Nonce::new(nonce.to_owned()))
            .map_err(|_| anyhow!("OIDC ID token validation failed"))?;
        if let Some(authorized_party) = claims.authorized_party() {
            ensure!(
                authorized_party == &self.client_id,
                "OIDC authorized party mismatch"
            );
        }
        if let Some(expected_hash) = claims.access_token_hash() {
            let actual = AccessTokenHash::from_token(
                token_response.access_token(),
                id_token.signing_alg()?,
                id_token.signing_key(&verifier)?,
            )?;
            ensure!(expected_hash == &actual, "OIDC access token hash mismatch");
        }
        let subject = claims.subject().as_str();
        ensure!(!subject.trim().is_empty(), "OIDC subject is missing");
        Ok(subject.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{response::Redirect, routing::get, Json, Router};
    use serde_json::{json, Value};
    use std::collections::HashMap;

    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CALLBACK: &str = "http://127.0.0.1:8371/api/auth/oidc/callback";

    fn provider(issuer: &str) -> Result<Provider> {
        Provider::new(issuer, "ergent", "test-secret", CALLBACK)
    }

    fn metadata(issuer: &str) -> Value {
        json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/authorize"),
            "token_endpoint": format!("{issuer}/token"),
            "jwks_uri": format!("{issuer}/jwks"),
            "response_types_supported": ["code"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["RS256"]
        })
    }

    async fn mock_issuer(
        routes: impl FnOnce(&str) -> Router,
    ) -> (Provider, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let app = routes(&issuer).route("/jwks", get(|| async { Json(json!({"keys": []})) }));
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (provider(&issuer).unwrap(), server)
    }

    #[test]
    fn configuration_allows_https_and_loopback_development() {
        for issuer in [
            "https://id.example.org",
            "http://localhost:1411",
            "http://[::1]:1411",
        ] {
            assert!(provider(issuer).is_ok());
        }
        for issuer in [
            "",
            "file:///tmp/issuer",
            "http://id.example.org",
            "https://u:p@id.example.org",
            "https://id.example.org/#fragment",
            "https://id.example.org/?issuer=test",
        ] {
            assert!(provider(issuer).is_err());
        }
        assert!(Provider::new("https://id.example.org", " ", "secret", CALLBACK).is_err());
        assert!(Provider::new("https://id.example.org", "ergent", "", CALLBACK).is_err());
        assert!(Provider::new(
            "https://id.example.org",
            "ergent",
            "secret",
            "http://app.example.org/callback"
        )
        .is_err());
        assert!(pkce_verifier(&"!".repeat(43)).is_err());
        assert!(pkce_verifier(&"v".repeat(42)).is_err());
        assert!(pkce_verifier(&"v".repeat(129)).is_err());
    }

    #[tokio::test]
    async fn authorization_requests_use_s256_openid_and_the_registered_callback() {
        let (idp, server) = mock_issuer(|issuer| {
            let doc = metadata(issuer);
            Router::new().route(
                "/.well-known/openid-configuration",
                get(|| async { Json(doc) }),
            )
        })
        .await;
        let url = Url::parse(
            &idp.start("sample-state", "sample-nonce", VERIFIER)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(url.path(), "/authorize");
        let params: HashMap<_, _> = url.query_pairs().collect();
        for (key, value) in [
            ("client_id", "ergent"),
            ("redirect_uri", CALLBACK),
            ("response_type", "code"),
            ("scope", "openid"),
            ("state", "sample-state"),
            ("nonce", "sample-nonce"),
            ("code_challenge_method", "S256"),
            (
                "code_challenge",
                "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
            ),
        ] {
            assert_eq!(params[key], value);
        }
        server.abort();
    }

    #[tokio::test]
    async fn discovery_refuses_redirected_metadata() {
        let (idp, server) = mock_issuer(|issuer| {
            let doc = metadata(issuer);
            Router::new()
                .route(
                    "/.well-known/openid-configuration",
                    get(|| async { Redirect::temporary("/metadata") }),
                )
                .route("/metadata", get(|| async { Json(doc) }))
        })
        .await;
        assert!(idp.start("state", "nonce", VERIFIER).await.is_err());
        server.abort();
    }

    #[tokio::test]
    async fn discovery_refuses_mismatched_issuer_and_cleartext_public_endpoints() {
        for (field, url) in [
            ("issuer", "https://different.example.org"),
            ("authorization_endpoint", "http://id.example.org/authorize"),
            ("token_endpoint", "http://id.example.org/token"),
            ("jwks_uri", "http://id.example.org/jwks"),
        ] {
            let (idp, server) = mock_issuer(|issuer| {
                let mut doc = metadata(issuer);
                doc[field] = json!(url);
                Router::new().route(
                    "/.well-known/openid-configuration",
                    get(|| async { Json(doc) }),
                )
            })
            .await;
            assert!(
                idp.start("state", "nonce", VERIFIER).await.is_err(),
                "{field}"
            );
            server.abort();
        }
    }
}
