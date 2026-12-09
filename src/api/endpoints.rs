//! 使用上游 SDK 的公开端点，桌面扩展通过 SDK 的通用请求发送。

use ncm_api_rs::{ApiResponse, CryptoType, Query, RequestOption, error::Result};
use serde_json::{Value, json};
use time::OffsetDateTime;

use super::ApiClient;

impl ApiClient {
    pub(crate) async fn user_account(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.user_account(query).await
    }

    pub(crate) async fn vip_info(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.vip_info(query).await
    }

    pub(crate) async fn login_qr_key(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.login_qr_key(query).await
    }

    pub(crate) async fn login_qr_check(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.login_qr_check(query).await
    }

    pub(crate) async fn captcha_sent(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.captcha_sent(query).await
    }

    pub(crate) async fn cloudsearch(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.cloudsearch(query).await
    }

    pub(crate) async fn song_detail(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.song_detail(query).await
    }

    pub(crate) async fn song_url_v1(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.song_url_v1(query).await
    }

    pub(crate) async fn song_red_count(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.song_red_count(query).await
    }

    pub(crate) async fn lyric(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.lyric(query).await
    }

    pub(crate) async fn like(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.like(query).await
    }

    pub(crate) async fn likelist(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.likelist(query).await
    }

    pub(crate) async fn playmode_intelligence_list(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.playmode_intelligence_list(query).await
    }

    pub(crate) async fn user_playlist(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.user_playlist(query).await
    }

    pub(crate) async fn playlist_detail(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.playlist_detail(query).await
    }

    pub(crate) async fn playlist_create(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.playlist_create(query).await
    }

    pub(crate) async fn playlist_tracks(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.playlist_tracks(query).await
    }

    pub(crate) async fn comment_music(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.comment_music(query).await
    }

    pub(crate) async fn comment_playlist(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.comment_playlist(query).await
    }

    pub(crate) async fn comment(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.comment(query).await
    }

    pub(crate) async fn msg_private(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.msg_private(query).await
    }

    pub(crate) async fn msg_comments(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.msg_comments(query).await
    }

    pub(crate) async fn msg_forwards(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.msg_forwards(query).await
    }

    pub(crate) async fn msg_notices(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.msg_notices(query).await
    }

    pub(crate) async fn banner(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.banner(query).await
    }

    pub(crate) async fn homepage_block_page(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.homepage_block_page(query).await
    }

    pub(crate) async fn recommend_songs(&self, query: &Query) -> Result<ApiResponse> {
        self.sdk()?.recommend_songs(query).await
    }

    pub(crate) async fn login_cellphone(&self, query: &Query) -> Result<ApiResponse> {
        if let Some(captcha) = query.get("captcha") {
            // v0.1.0 会同时发送 password，服务端会将短信登录识别成密码登录。
            return self
                .post_weapi(
                    "/api/w/login/cellphone",
                    captcha_payload(query, captcha),
                    query,
                )
                .await;
        }
        self.sdk()?.login_cellphone(query).await
    }

    pub(crate) async fn msg_count_clear(&self, query: &Query) -> Result<ApiResponse> {
        self.post_weapi("/api/msg/count/clear", json!({}), query)
            .await
    }

    pub(crate) async fn pc_rcmd_resource_show(&self, query: &Query) -> Result<ApiResponse> {
        let block_request_param = query
            .get_or("block_request_param", "")
            .parse::<Value>()
            .ok()
            .filter(|value| value.is_object())
            .unwrap_or_else(|| {
                json!({
                    "PC_HOMEPAGE_DAILY_MIX": {
                        "clientTime": recommendation_client_time()
                    }
                })
            });
        let data = json!({
            "pageCode": query.get_or("page_code", "PC_RECOMMEND_HOME"),
            "isFirstScreen": query.get_or("is_first_screen", "true") == "true",
            "cursor": query.get_i64("cursor", 0),
            "extJson": query.get_or("ext_json", ""),
            "blockCodeOrderList": query.get_or("block_code_order_list", ""),
            "blockRequestParam": block_request_param,
        });
        self.post_weapi("/api/pc/page/rcmd/resource/show", data, query)
            .await
    }

    pub(crate) async fn personal_page_playlist_rcmd(&self, query: &Query) -> Result<ApiResponse> {
        self.post_weapi("/api/pc/personal/page/playlist/rcmd", json!({}), query)
            .await
    }

    pub(crate) async fn customize_block_page(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "newStyle": query.get_or("new_style", "true") == "true"
        });
        self.post_weapi("/api/pc/customize/block/page", data, query)
            .await
    }

    async fn post_weapi(&self, path: &str, data: Value, query: &Query) -> Result<ApiResponse> {
        self.sdk()?
            .request(
                path,
                data,
                RequestOption {
                    crypto: CryptoType::Weapi,
                    cookie: query.cookie.clone(),
                    ua: query.ua.clone(),
                    proxy: query.proxy.clone(),
                    real_ip: query.real_ip.clone(),
                    random_cn_ip: query.random_cn_ip,
                    e_r: query.e_r,
                    domain: query.domain.clone(),
                    ..RequestOption::default()
                },
            )
            .await
    }
}

pub(super) fn captcha_payload(query: &Query, captcha: &str) -> Value {
    json!({
        "type": "1",
        "https": "true",
        "phone": query.get_or("phone", ""),
        "countrycode": query.get_or("countrycode", "86"),
        "rememberLogin": "true",
        "captcha": captcha,
    })
}

fn recommendation_client_time() -> String {
    let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        now.year(),
        now.month() as u8,
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    )
}
