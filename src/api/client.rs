//! 将网易云 API 调用交给上游 SDK，在 GPUI 切换模式时拦截旧客户端。

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use ncm_api_rs::{ApiClient as SdkClient, ApiResponse, NcmError};
use serde_json::Value;

#[derive(Clone)]
pub struct ApiClient {
    sdk: SdkClient,
    official_enabled: Arc<AtomicBool>,
}

impl ApiClient {
    pub(crate) fn new(cookie: Option<String>) -> Self {
        Self {
            sdk: SdkClient::new(cookie),
            official_enabled: Arc::default(),
        }
    }

    pub(crate) fn with_session(&self, cookie: Option<String>) -> Self {
        let mut sdk = self.sdk.clone();
        sdk.set_cookie(cookie.unwrap_or_default());
        Self {
            sdk,
            official_enabled: self.official_enabled.clone(),
        }
    }

    pub(super) fn official_enabled(&self) -> bool {
        self.official_enabled.load(Ordering::Relaxed)
    }

    pub(super) fn set_official_enabled(&self, enabled: bool) {
        self.official_enabled.store(enabled, Ordering::Relaxed);
    }

    pub(super) fn sdk(&self) -> Result<&SdkClient, NcmError> {
        if self.official_enabled() {
            return Err(NcmError::InvalidParam("当前使用网易云官方 CLI".into()));
        }
        Ok(&self.sdk)
    }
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
    use ncm_api_rs::Query;

    #[tokio::test]
    async fn switching_to_official_blocks_existing_sdk_clients_before_http() {
        let client = ApiClient::new(None);
        let existing_session = client.with_session(Some("MUSIC_U=fixture".into()));
        client.set_official_enabled(true);
        let query = Query {
            domain: Some("http://127.0.0.1:0".into()),
            ..Query::new()
        };
        let result = existing_session.user_account(&query).await;
        assert!(
            matches!(result, Err(NcmError::InvalidParam(message)) if message.contains("官方 CLI"))
        );
        client.set_official_enabled(false);
        assert!(!existing_session.official_enabled());
    }
}
