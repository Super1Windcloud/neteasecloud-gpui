//! 应用使用的接口路由和请求字段。通用接口沿用 ncm-api-rs v0.1.0 的定义。
//! 桌面推荐、消息清零和验证码字段兼容原客户端。

use md5::{Digest, Md5};
use ncm_api_rs::{ApiResponse, Query, error::Result, util::config::RESOURCE_TYPE_MAP};
use serde_json::{Value, json};
use time::OffsetDateTime;

use super::{
    ApiClient,
    client::Protocol::{Eapi, Weapi},
};

impl ApiClient {
    // 账号和登录
    pub(crate) async fn user_account(&self, query: &Query) -> Result<ApiResponse> {
        self.send("/api/nuser/account/get", json!({}), Weapi, query)
            .await
    }

    pub(crate) async fn vip_info(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "userId": query.get_or("uid", "")
        });
        self.send(
            "/api/music-vip-membership/front/vip/info",
            data,
            Weapi,
            query,
        )
        .await
    }

    pub(crate) async fn login_qr_key(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "type": 3
        });
        self.send("/api/login/qrcode/unikey", data, Eapi, query)
            .await
    }

    pub(crate) async fn login_qr_check(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "key": query.get_or("key", ""),
            "type": 3
        });
        self.send("/api/login/qrcode/client/login", data, Eapi, query)
            .await
    }

    pub(crate) async fn captcha_sent(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "ctcode": query.get_or("ctcode", "86"),
            "secrete": "music_middleuser_pclogin",
            "cellphone": query.get("phone").unwrap_or("")
        });
        self.send("/api/sms/captcha/sent", data, Weapi, query).await
    }

    pub(crate) async fn login_cellphone(&self, query: &Query) -> Result<ApiResponse> {
        self.send(
            "/api/w/login/cellphone",
            cellphone_payload(query),
            Weapi,
            query,
        )
        .await
    }

    // 歌曲、搜索和播放
    pub(crate) async fn cloudsearch(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "s": query.get_or("keywords", ""),
            "type": query.get_i64("type", 1),
            "limit": query.get_i64("limit", 30),
            "offset": query.get_i64("offset", 0),
            "total": true
        });
        self.send("/api/cloudsearch/pc", data, Eapi, query).await
    }

    pub(crate) async fn song_detail(&self, query: &Query) -> Result<ApiResponse> {
        let ids = query.get_or("ids", "");
        let c: Vec<serde_json::Value> = ids
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|id| json!({"id": id.parse::<i64>().unwrap_or(0)}))
            .collect();
        let data = json!({
            "c": serde_json::to_string(&c).unwrap_or_default()
        });
        self.send("/api/v3/song/detail", data, Weapi, query).await
    }

    pub(crate) async fn song_url_v1(&self, query: &Query) -> Result<ApiResponse> {
        let id = query.get_or("id", "0");
        let level = query.get_or("level", "standard");
        let mut data = json!({
            "ids": format!("[{}]", id),
            "level": level,
            // macOS 客户端默认使用 MP3 编码偏好，音质仍由 level 指定。
            "encodeType": "mp3",
            "trialMode": -1
        });
        if level == "sky" {
            data["immerseType"] = json!("c51");
        }
        self.send("/api/song/enhance/player/url/v1", data, Eapi, query)
            .await
    }

    pub(crate) async fn song_red_count(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "songId": query.get_or("id", "0"),
        });
        self.send("/api/song/red/count", data, Eapi, query).await
    }

    pub(crate) async fn lyric(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "id": query.get_or("id", "0"),
            "tv": -1,
            "lv": -1,
            "rv": -1,
            "kv": -1,
            "_nmclfl": 1
        });
        self.send("/api/song/lyric", data, Eapi, query).await
    }

    pub(crate) async fn like(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "alg": "itembased",
            "trackId": query.get_or("id", "0"),
            "like": query.get_or("like", "true") == "true",
            "time": "3"
        });
        self.send("/api/radio/like", data, Weapi, query).await
    }

    pub(crate) async fn likelist(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "uid": query.get_or("uid", "0")
        });
        self.send("/api/song/like/get", data, Eapi, query).await
    }

    pub(crate) async fn playmode_intelligence_list(&self, query: &Query) -> Result<ApiResponse> {
        let id = query.get_or("id", "0");
        let data = json!({
            "songId": id,
            "type": "fromPlayOne",
            "playlistId": query.get_or("pid", "0"),
            "startMusicId": query.get_or("sid", &id),
            "count": query.get_i64("count", 1)
        });
        self.send("/api/playmode/intelligence/list", data, Eapi, query)
            .await
    }

    // 歌单
    pub(crate) async fn user_playlist(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "uid": query.get_or("uid", "0"),
            "limit": query.get_i64("limit", 30),
            "offset": query.get_i64("offset", 0),
            "includeVideo": true
        });
        self.send("/api/user/playlist", data, Weapi, query).await
    }

    pub(crate) async fn playlist_detail(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "id": query.get_or("id", "0"),
            "n": 100000,
            "s": query.get_i64("s", 8)
        });
        self.send("/api/v6/playlist/detail", data, Eapi, query)
            .await
    }

    pub(crate) async fn playlist_create(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "name": query.get_or("name", ""),
            "privacy": query.get_or("privacy", "0"),
            "type": query.get_or("type", "NORMAL")
        });
        self.send("/api/playlist/create", data, Weapi, query).await
    }

    pub(crate) async fn playlist_tracks(&self, query: &Query) -> Result<ApiResponse> {
        let tracks: Vec<String> = query
            .get_or("tracks", "")
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let data = json!({
            "op": query.get_or("op", "add"),
            "pid": query.get_or("pid", "0"),
            "trackIds": serde_json::to_string(&tracks).unwrap_or_default(),
            "imme": "true"
        });
        self.send("/api/playlist/manipulate/tracks", data, Eapi, query)
            .await
    }

    // 评论
    pub(crate) async fn comment_music(&self, query: &Query) -> Result<ApiResponse> {
        let id = query.get_or("id", "0");
        let data = json!({
            "rid": id,
            "limit": query.get_i64("limit", 20),
            "offset": query.get_i64("offset", 0),
            "beforeTime": query.get_i64("before", 0)
        });
        self.send(
            &format!("/api/v1/resource/comments/R_SO_4_{}", id),
            data,
            Weapi,
            query,
        )
        .await
    }

    pub(crate) async fn comment_playlist(&self, query: &Query) -> Result<ApiResponse> {
        let id = query.get_or("id", "0");
        let data = json!({
            "rid": id,
            "limit": query.get_i64("limit", 20),
            "offset": query.get_i64("offset", 0),
            "beforeTime": query.get_i64("before", 0)
        });
        self.send(
            &format!("/api/v1/resource/comments/A_PL_0_{}", id),
            data,
            Weapi,
            query,
        )
        .await
    }

    pub(crate) async fn comment(&self, query: &Query) -> Result<ApiResponse> {
        let t = query.get_or("t", "1");
        let action = match t.as_str() {
            "1" => "add",
            "0" => "delete",
            "2" => "reply",
            _ => "add",
        };
        let resource_type = query.get_or("type", "0");
        let thread_id = RESOURCE_TYPE_MAP
            .get(resource_type.as_str())
            .map(|prefix| format!("{}{}", prefix, query.get_or("id", "0")))
            .unwrap_or_default();
        let mut data = json!({
            "threadId": thread_id
        });
        match action {
            "add" => {
                data["content"] = json!(query.get_or("content", ""));
            }
            "delete" => {
                data["commentId"] = json!(query.get_or("commentId", "0"));
            }
            "reply" => {
                data["commentId"] = json!(query.get_or("commentId", "0"));
                data["content"] = json!(query.get_or("content", ""));
            }
            _ => {}
        }
        self.send(
            &format!("/api/resource/comments/{}", action),
            data,
            Weapi,
            query,
        )
        .await
    }

    // 消息
    pub(crate) async fn msg_private(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "offset": query.get_i64("offset", 0),
            "limit": query.get_i64("limit", 30),
            "total": "true"
        });
        self.send("/api/msg/private/users", data, Weapi, query)
            .await
    }

    pub(crate) async fn msg_comments(&self, query: &Query) -> Result<ApiResponse> {
        let uid = query.get_or("uid", "0");
        let data = json!({
            "beforeTime": query.get_or("before", "-1"),
            "limit": query.get_i64("limit", 30),
            "total": "true",
            "uid": uid
        });
        self.send(
            &format!("/api/v1/user/comments/{}", uid),
            data,
            Weapi,
            query,
        )
        .await
    }

    pub(crate) async fn msg_forwards(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "offset": query.get_i64("offset", 0),
            "limit": query.get_i64("limit", 30),
            "total": "true"
        });
        self.send("/api/forwards/get", data, Weapi, query).await
    }

    pub(crate) async fn msg_notices(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "limit": query.get_i64("limit", 30),
            "time": query.get_i64("lasttime", -1)
        });
        self.send("/api/msg/notices", data, Weapi, query).await
    }

    pub(crate) async fn msg_count_clear(&self, query: &Query) -> Result<ApiResponse> {
        self.send("/api/msg/count/clear", json!({}), Weapi, query)
            .await
    }

    // 首页和推荐
    pub(crate) async fn banner(&self, query: &Query) -> Result<ApiResponse> {
        let type_val = query.get_or("type", "0");
        let client_type = match type_val.as_str() {
            "0" => "pc",
            "1" => "android",
            "2" => "iphone",
            "3" => "ipad",
            _ => "pc",
        };
        let data = json!({
            "clientType": client_type
        });
        self.send("/api/v2/banner/get", data, Eapi, query).await
    }

    pub(crate) async fn homepage_block_page(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "refresh": query.get_or("refresh", "false") == "true",
            "cursor": query.get_or("cursor", "")
        });
        self.send("/api/homepage/block/page", data, Weapi, query)
            .await
    }

    pub(crate) async fn recommend_songs(&self, query: &Query) -> Result<ApiResponse> {
        self.send("/api/v3/discovery/recommend/songs", json!({}), Weapi, query)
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
        self.send("/api/pc/page/rcmd/resource/show", data, Weapi, query)
            .await
    }

    pub(crate) async fn personal_page_playlist_rcmd(&self, query: &Query) -> Result<ApiResponse> {
        self.send(
            "/api/pc/personal/page/playlist/rcmd",
            json!({}),
            Weapi,
            query,
        )
        .await
    }

    pub(crate) async fn customize_block_page(&self, query: &Query) -> Result<ApiResponse> {
        let data = json!({
            "newStyle": query.get_or("new_style", "true") == "true"
        });
        self.send("/api/pc/customize/block/page", data, Weapi, query)
            .await
    }
}

pub(super) fn cellphone_payload(query: &Query) -> Value {
    let mut data = json!({
        "type": "1",
        "https": "true",
        "phone": query.get_or("phone", ""),
        "countrycode": query.get_or("countrycode", "86"),
        "rememberLogin": "true",
    });
    // 服务端用 password 字段是否存在来选择登录方式。
    if let Some(captcha) = query.get("captcha") {
        data["captcha"] = json!(captcha);
    } else {
        let password = query.get("md5_password").map_or_else(
            || {
                query
                    .get("password")
                    .map(|password| hex::encode(Md5::digest(password.as_bytes())))
                    .unwrap_or_default()
            },
            str::to_owned,
        );
        data["password"] = json!(password);
    }
    data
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
