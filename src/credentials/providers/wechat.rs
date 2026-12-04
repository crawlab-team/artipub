use crate::{
    campaign::{bounded_body, provider_client},
    credentials::{Error, Result},
};
use reqwest::{Client, Proxy, StatusCode, Url};
use serde::Deserialize;
use serde_json::json;
use zeroize::Zeroizing;

const STABLE_TOKEN_URL: &str = "https://api.weixin.qq.com/cgi-bin/stable_token";

pub(super) async fn verify(app_id: &str, app_secret: &str) -> Result<()> {
    let proxy = match std::env::var("KIRZNER_WECHAT_PROXY_URL") {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => return Err(Error::WechatNetwork),
    };
    let client = client_builder(proxy.as_deref())?
        .build()
        .map_err(|_| Error::WechatNetwork)?;
    verify_at(&client, STABLE_TOKEN_URL, app_id, app_secret).await
}

fn client_builder(proxy: Option<&str>) -> Result<reqwest::ClientBuilder> {
    let mut builder = provider_client(Client::builder());
    if let Some(proxy) = proxy.map(str::trim).filter(|value| !value.is_empty()) {
        let proxy = Url::parse(proxy).map_err(|_| Error::WechatNetwork)?;
        if !matches!(proxy.scheme(), "http" | "https")
            || proxy.host().is_none()
            || !proxy.username().is_empty()
            || proxy.password().is_some()
        {
            return Err(Error::WechatNetwork);
        }
        builder = builder.proxy(Proxy::https(proxy).map_err(|_| Error::WechatNetwork)?);
    }
    Ok(builder)
}

#[derive(Deserialize)]
struct StableToken {
    #[serde(default)]
    errcode: i64,
    access_token: Option<String>,
}

async fn verify_at(client: &Client, url: &str, app_id: &str, app_secret: &str) -> Result<()> {
    let response = client
        .post(url)
        .json(&json!({
            "grant_type": "client_credential",
            "appid": app_id,
            "secret": app_secret,
            "force_refresh": false
        }))
        .send()
        .await
        .map_err(|_| Error::WechatNetwork)?;
    if response.status() != StatusCode::OK {
        return Err(Error::WechatNetwork);
    }

    let bytes = Zeroizing::new(
        bounded_body(response, 16 * 1024)
            .await
            .map_err(|_| Error::WechatNetwork)?,
    );
    let token: StableToken =
        serde_json::from_slice(&bytes).map_err(|_| Error::ProviderUnavailable)?;
    let access_token = token.access_token.map(Zeroizing::new);
    match token.errcode {
        0 if access_token.is_some_and(|value| !value.trim().is_empty()) => Ok(()),
        40164 => Err(Error::WechatIpNotAllowed),
        40013 => Err(Error::WechatInvalidAppId),
        40125 => Err(Error::WechatInvalidAppSecret),
        _ => Err(Error::ProviderUnavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::post};
    use serde_json::Value;

    #[tokio::test]
    async fn stable_token_uses_client_credentials_and_checks_wechat_errors() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/cgi-bin/stable_token",
            listener.local_addr().unwrap()
        );
        let router = Router::new().route(
            "/cgi-bin/stable_token",
            post(|Json(request): Json<Value>| async move {
                let app_id = request["appid"].as_str().unwrap();
                assert_eq!(request, json!({
                    "grant_type": "client_credential",
                    "appid": app_id,
                    "secret": "synthetic-app-secret",
                    "force_refresh": false,
                }));
                let (status, response) = match app_id {
                    "wx_success" => (StatusCode::OK, json!({"access_token": "synthetic-token"})),
                    "wx_zero" => (StatusCode::OK, json!({"errcode": 0, "access_token": "synthetic-token"})),
                    "wx_empty_token" => (StatusCode::OK, json!({"errcode": 0, "access_token": " "})),
                    "wx_ip" => (StatusCode::OK, json!({"errcode": 40164, "access_token": "synthetic-token", "errmsg": "synthetic-app-secret"})),
                    "wx_invalid_id" => (StatusCode::OK, json!({"errcode": 40013})),
                    "wx_invalid_secret" => (StatusCode::OK, json!({"errcode": 40125})),
                    _ => (StatusCode::BAD_GATEWAY, json!({"access_token": "synthetic-token"})),
                };
                (status, Json(response))
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = client_builder(Some(" \t "))
            .unwrap()
            .https_only(false)
            .build()
            .unwrap();
        for (app_id, expected) in [
            ("wx_success", Ok(())),
            ("wx_zero", Ok(())),
            ("wx_empty_token", Err(Error::ProviderUnavailable)),
            ("wx_ip", Err(Error::WechatIpNotAllowed)),
            ("wx_invalid_id", Err(Error::WechatInvalidAppId)),
            ("wx_invalid_secret", Err(Error::WechatInvalidAppSecret)),
            ("wx_proxy_error", Err(Error::WechatNetwork)),
        ] {
            assert_eq!(
                verify_at(&client, &url, app_id, "synthetic-app-secret").await,
                expected,
                "{app_id}"
            );
        }
        server.abort();
    }
}
