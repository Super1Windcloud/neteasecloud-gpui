//! 将网易云 API 调用交给上游 SDK。

use ncm_api_rs::{ApiClient as SdkClient, ApiResponse};
use serde_json::Value;

#[derive(Clone)]
pub struct ApiClient {
    pub(super) sdk: SdkClient,
}

impl ApiClient {
    pub(crate) fn new(cookie: Option<String>) -> Self {
        Self {
            sdk: SdkClient::new(cookie),
        }
    }

    pub(crate) fn with_session(&self, cookie: Option<String>) -> Self {
        let mut sdk = self.sdk.clone();
        sdk.set_cookie(cookie.unwrap_or_default());
        Self { sdk }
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
