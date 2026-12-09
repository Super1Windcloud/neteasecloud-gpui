//! 复用 ncm-api-rs 的协议工具，在应用边界保留 HTTP 状态、响应体和登录 Cookie。

use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use ncm_api_rs::{
    ApiResponse, NcmError, Query, crypto,
    util::{
        config::{API_DOMAIN, DOMAIN, ENCRYPT_RESPONSE, choose_user_agent, get_os_config},
        cookie::{cookie_obj_to_string, cookie_to_json},
        device::{generate_device_id, generate_wnmcid, random_hex},
    },
};
use reqwest::header::{COOKIE, HeaderValue, REFERER, SET_COOKIE, USER_AGENT};
use serde_json::{Value, json};
use time::OffsetDateTime;

static DEVICE_ID: LazyLock<String> = LazyLock::new(generate_device_id);
static WNMCID: LazyLock<String> = LazyLock::new(generate_wnmcid);

#[derive(Clone, Copy)]
pub(super) enum Protocol {
    Weapi,
    Eapi,
}

#[derive(Clone)]
pub struct ApiClient {
    http: reqwest::Client,
    cookie: Option<String>,
    official_enabled: Arc<AtomicBool>,
}

impl ApiClient {
    pub(crate) fn new(cookie: Option<String>) -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .use_rustls_tls()
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self {
            http,
            cookie,
            official_enabled: Arc::default(),
        })
    }

    pub(crate) fn with_session(&self, cookie: Option<String>) -> Self {
        Self {
            http: self.http.clone(),
            cookie,
            official_enabled: self.official_enabled.clone(),
        }
    }

    pub(super) fn official_enabled(&self) -> bool {
        self.official_enabled.load(Ordering::Relaxed)
    }

    pub(super) fn set_official_enabled(&self, enabled: bool) {
        self.official_enabled.store(enabled, Ordering::Relaxed);
    }

    pub(super) async fn send(
        &self,
        path: &str,
        mut data: Value,
        protocol: Protocol,
        query: &Query,
    ) -> Result<ApiResponse, NcmError> {
        if self.official_enabled() {
            return Err(NcmError::InvalidParam("当前使用网易云官方 CLI".into()));
        }
        let route = path
            .strip_prefix("/api/")
            .ok_or_else(|| NcmError::InvalidParam("API 路径缺少 /api/ 前缀".into()))?;
        let cookie = query.cookie.as_deref().or(self.cookie.as_deref());
        let now = OffsetDateTime::now_utc();
        let mut cookies = request_cookies(cookie.unwrap_or_default(), path, now);
        let csrf = cookies.get("__csrf").cloned().unwrap_or_default();
        let encrypt_response = query.e_r.unwrap_or(ENCRYPT_RESPONSE);
        let (mut request, form) = match protocol {
            Protocol::Weapi => {
                let domain = query.domain.as_deref().unwrap_or(DOMAIN);
                let request = self
                    .http
                    .post(format!("{domain}/weapi/{route}"))
                    .header(REFERER, domain)
                    .header(
                        USER_AGENT,
                        query
                            .ua
                            .as_deref()
                            .unwrap_or_else(|| choose_user_agent("weapi", "pc")),
                    );
                data["csrf_token"] = Value::String(csrf);
                (request, crypto::weapi(&data))
            }
            Protocol::Eapi => {
                let domain = query.domain.as_deref().unwrap_or(API_DOMAIN);
                let request = self.http.post(format!("{domain}/eapi/{route}")).header(
                    USER_AGENT,
                    query
                        .ua
                        .as_deref()
                        .unwrap_or_else(|| choose_user_agent("api", "iphone")),
                );
                cookies = eapi_headers(&cookies, csrf, now);
                data["header"] = json!(cookies);
                data["e_r"] = Value::Bool(encrypt_response);
                (request, crypto::eapi(path, &data))
            }
        };
        // Cookie 序列化会转义非 ASCII 字符和控制字符。
        let mut cookie = HeaderValue::from_str(&cookie_obj_to_string(&cookies))
            .map_err(|_| NcmError::InvalidParam("请求 Cookie 格式无效".into()))?;
        cookie.set_sensitive(true);
        request = request.header(COOKIE, cookie);

        let response = request.form(&form).send().await?;
        let status = i64::from(response.status().as_u16());
        let cookie = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .map(strip_cookie_domain)
            .collect();
        let body = if matches!(protocol, Protocol::Eapi) && encrypt_response {
            let bytes = response.bytes().await?;
            crypto::eapi_res_decrypt(&hex::encode_upper(bytes)).unwrap_or(Value::Null)
        } else {
            let text = response.text().await?;
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        Ok(ApiResponse {
            status,
            body,
            cookie,
        })
    }
}

fn request_cookies(cookie: &str, path: &str, now: OffsetDateTime) -> HashMap<String, String> {
    let mut cookies = cookie_to_json(cookie);
    let os = get_os_config(cookies.get("os").map_or("pc", String::as_str));
    let nuid = random_hex(16);
    let millis = now.unix_timestamp_nanos() / 1_000_000;
    let nnid = format!("{nuid},{millis}");
    for (key, value) in [
        ("__remember_me", "true"),
        ("ntes_kaola_ad", "1"),
        ("_ntes_nnid", nnid.as_str()),
        ("_ntes_nuid", nuid.as_str()),
        ("WNMCID", WNMCID.as_str()),
        ("WEVNSM", "1.0.0"),
        ("osver", os.osver),
        ("deviceId", DEVICE_ID.as_str()),
        ("os", os.os),
        ("channel", os.channel),
        ("appver", os.appver),
    ] {
        cookies.entry(key.into()).or_insert_with(|| value.into());
    }
    if !path.contains("login") {
        cookies
            .entry("NMTID".into())
            .or_insert_with(|| random_hex(8));
    }
    cookies
}

fn eapi_headers(
    cookies: &HashMap<String, String>,
    csrf: String,
    now: OffsetDateTime,
) -> HashMap<String, String> {
    let seconds = now.unix_timestamp().to_string();
    let mut headers = HashMap::new();
    for (key, default) in [
        ("osver", ""),
        ("deviceId", ""),
        ("os", ""),
        ("appver", ""),
        ("versioncode", "140"),
        ("mobilename", ""),
        ("buildver", seconds.as_str()),
        ("resolution", "1920x1080"),
        ("channel", ""),
    ] {
        let value = cookies.get(key).map_or(default, String::as_str);
        headers.insert(key.into(), value.into());
    }
    for key in ["MUSIC_U", "MUSIC_A"] {
        if let Some(value) = cookies.get(key) {
            headers.insert(key.into(), value.clone());
        }
    }
    headers.insert("__csrf".into(), csrf);
    let millis = now.unix_timestamp_nanos() / 1_000_000;
    let sequence = rand::random_range(0..1000);
    headers.insert("requestId".into(), format!("{millis}_{sequence:04}"));
    headers
}

fn strip_cookie_domain(cookie: &str) -> String {
    let mut parts = cookie.split(';');
    let mut result = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        if part
            .split_once('=')
            .is_none_or(|(key, _)| !key.trim().eq_ignore_ascii_case("domain"))
        {
            result.push(';');
            result.push_str(part);
        }
    }
    result
}

pub(super) trait ResponseExt {
    fn code(&self) -> Option<i64>;
    fn message(&self) -> Option<&str>;
}

impl ResponseExt for ApiResponse {
    fn code(&self) -> Option<i64> {
        let code = self.body.get("code")?;
        code.as_i64().or_else(|| code.as_str()?.parse().ok())
    }

    fn message(&self) -> Option<&str> {
        [&self.body["message"], &self.body["msg"], &self.body]
            .into_iter()
            .filter_map(Value::as_str)
            .find(|message| !message.trim().is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn switching_to_official_blocks_existing_legacy_clients_before_http() {
        let client = ApiClient::new(None).unwrap();
        let existing_session = client.with_session(Some("MUSIC_U=fixture".into()));
        client.set_official_enabled(true);
        let result = existing_session
            .send("/api/example", json!({}), Protocol::Weapi, &Query::new())
            .await;
        assert!(
            matches!(result, Err(NcmError::InvalidParam(message)) if message.contains("官方 CLI"))
        );
        client.set_official_enabled(false);
        assert!(!existing_session.official_enabled());
    }
}
