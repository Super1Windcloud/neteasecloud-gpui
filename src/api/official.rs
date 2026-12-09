//! 网易云个人开放平台使用官方 CLI 管理授权、资源 ID 和外部播放器。

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde_json::Value;
use tokio::{process::Command, sync::Mutex, time::timeout};

use crate::models::Song;

const CLI_TIMEOUT: Duration = Duration::from_secs(25);
const EMBEDDED_CREDENTIALS: Option<(&str, &str)> =
    include!(concat!(env!("OUT_DIR"), "/official_credentials.rs"));
// 0.1.7 的登录入口先检查 CLI 凭据存储。用官方 config set 初始化，
// 在 Node 内部构造参数，避免把私钥放到操作系统记录的命令行上。
const CONFIGURE_FROM_ENV: &str = r#"
const [entry, field, variable] = process.argv.slice(1);
process.argv = [process.execPath, entry, 'config', 'set', field, process.env[variable]];
require(entry);
"#;
// CLI 子进程共用配置和令牌文件。串行运行，避免同时刷新同一份会话。
static CLI_PROCESS: Mutex<()> = Mutex::const_new(());

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Kind {
    Song,
    Playlist,
}

impl Kind {
    fn command(self) -> &'static str {
        match self {
            Self::Song => "song",
            Self::Playlist => "playlist",
        }
    }
}

pub(crate) struct Item {
    pub name: String,
    pub subtitle: String,
    kind: Kind,
    encrypted_id: Option<String>,
    original_id: Option<String>,
    playable: bool,
}

impl Item {
    pub fn play_command(&self) -> Option<Vec<String>> {
        if !self.playable {
            return None;
        }
        let original_id = self.original_id.as_ref()?;
        let encrypted_id = self.encrypted_id.as_ref()?;
        Some(vec![
            "play".into(),
            format!("--{}", self.kind.command()),
            "--encrypted-id".into(),
            encrypted_id.clone(),
            "--original-id".into(),
            original_id.clone(),
        ])
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginStatus {
    Ready,
    NotSignedIn,
    NeedsConfiguration,
}

impl LoginStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "官方 CLI 已登录",
            Self::NotSignedIn => "请通过官方 CLI 扫码登录",
            Self::NeedsConfiguration => "请先配置网易云开放平台的 AppID 和 PrivateKey",
        }
    }
}

#[derive(Clone)]
pub(crate) struct OfficialCli(String);

impl OfficialCli {
    pub(crate) fn has_embedded_credentials() -> bool {
        EMBEDDED_CREDENTIALS.is_some()
    }

    pub fn new(path: &str) -> Result<Self, String> {
        let path = path.trim();
        if !path.is_empty() && !Path::new(path).is_absolute() {
            return Err("请输入 ncm-cli 的绝对路径，或留空使用系统 PATH".into());
        }
        Ok(Self(path.to_owned()))
    }

    pub async fn login_status(&self) -> Result<LoginStatus, String> {
        let output = self
            .output(&["login", "--check", "--output", "json"])
            .await?;
        if missing_credentials(&output) {
            return Ok(LoginStatus::NeedsConfiguration);
        }
        let body = parse_json(&output.stdout)?;
        match body["success"].as_bool() {
            Some(true) if output.status.success() => Ok(LoginStatus::Ready),
            Some(false) if body["message"].as_str().is_some_and(login_required) => {
                Ok(LoginStatus::NotSignedIn)
            }
            _ => Err(cli_failure(&body)),
        }
    }

    pub async fn login_url(&self) -> Result<String, String> {
        let body = self
            .json(&["login", "--background", "--output", "json"])
            .await?;
        ["qrCodeUrl", "clickableUrl"]
            .into_iter()
            .filter_map(|key| body[key].as_str())
            .find(|url| reqwest::Url::parse(url).is_ok_and(|url| url.scheme() == "https"))
            .map(str::to_owned)
            .ok_or_else(|| "官方 CLI 未返回扫码链接，请重新检测登录状态".into())
    }

    pub async fn search(&self, kind: Kind, keyword: &str) -> Result<Vec<Item>, String> {
        self.browse(
            kind,
            &[
                "search",
                kind.command(),
                "--keyword",
                keyword,
                "--limit",
                "30",
                "--userInput",
                &format!(
                    "搜索{}：{keyword}",
                    if kind == Kind::Song {
                        "单曲"
                    } else {
                        "歌单"
                    }
                ),
            ],
        )
        .await
    }

    pub(crate) async fn play_song(&self, song: &Song) -> Result<(), String> {
        let keyword = match song.ar.first().and_then(|artist| artist.name.as_deref()) {
            Some(artist) => format!("{} {artist}", song.name),
            None => song.name.clone(),
        };
        let original_id = song.id.to_string();
        let items = self.search(Kind::Song, &keyword).await?;
        let item = items
            .iter()
            .find(|item| item.original_id.as_deref() == Some(original_id.as_str()))
            .ok_or("官方 CLI 未找到这首歌的对应版本")?;
        let command = item
            .play_command()
            .ok_or("官方 CLI 返回的这首歌不可播放或缺少加密 ID")?;
        self.control(&command).await
    }

    pub async fn browse(&self, kind: Kind, args: &[&str]) -> Result<Vec<Item>, String> {
        // 在动态命令前指定全局输出格式，兼容带有自身选项的子命令。
        let mut command = vec!["--output", "json"];
        command.extend_from_slice(args);
        let json = self.json(&command).await?;
        parse_items(kind, &json)
    }

    pub async fn control(&self, args: &[String]) -> Result<(), String> {
        let mut command = vec!["--output", "json"];
        command.extend(args.iter().map(String::as_str));
        self.json(&command).await.map(drop)
    }

    async fn json(&self, args: &[&str]) -> Result<Value, String> {
        let output = self.output(args).await?;
        let parsed = parse_json(&output.stdout);
        if !output.status.success() {
            return Err(match parsed {
                Ok(body) => cli_failure(&body),
                Err(_) if missing_credentials(&output) => {
                    LoginStatus::NeedsConfiguration.label().into()
                }
                Err(_) => "官方 CLI 命令执行失败。请检查 CLI 登录、版本和播放器配置".into(),
            });
        }
        let body = parsed?;
        let bad_code = body
            .get("code")
            .is_some_and(|code| code.as_i64() != Some(200) && code.as_str() != Some("200"));
        if body["success"].as_bool() == Some(false) || bad_code {
            return Err(cli_failure(&body));
        }
        Ok(body)
    }

    async fn output(&self, args: &[&str]) -> Result<std::process::Output, String> {
        timeout(CLI_TIMEOUT, async {
            let _process = CLI_PROCESS.lock().await;
            self.output_with_credentials(args, EMBEDDED_CREDENTIALS)
                .await
        })
        .await
        .map_err(|_| "官方 CLI 请求超时，请重试".to_owned())?
    }

    async fn output_with_credentials(
        &self,
        args: &[&str],
        credentials: Option<(&str, &str)>,
    ) -> Result<std::process::Output, String> {
        let output = run_cli(self.command(None)?, args, credentials).await?;
        if credentials.is_none() || output.status.success() || !missing_credentials(&output) {
            return Ok(output);
        }
        let Ok(app_id) = self.command(Some(("appId", "NETEASE_APP_ID"))) else {
            // 其他可执行文件可以使用凭据环境变量或自己的配置向导。
            return Ok(output);
        };
        let private_key = self.command(Some(("privateKey", "NETEASE_PRIVATE_KEY")))?;
        for command in [app_id, private_key] {
            if !run_cli(command, &[], credentials).await?.status.success() {
                return Err("初始化官方 CLI 凭据失败，请检查 CLI 版本和本地配置权限".into());
            }
        }
        run_cli(self.command(None)?, args, credentials).await
    }

    pub fn configure_command(&self) -> Result<String, String> {
        let command = self.command(None)?;
        let command = command.as_std();
        let args = std::iter::once(command.get_program())
            .chain(command.get_args())
            .map(|arg| {
                let arg = arg.to_str().ok_or("CLI 路径包含终端无法使用的字符")?;
                let escaped = if cfg!(windows) {
                    arg.replace('\'', "''")
                } else {
                    arg.replace('\'', "'\\''")
                };
                Ok(format!("'{escaped}'"))
            })
            .collect::<Result<Vec<_>, &str>>()?
            .join(" ");
        let prefix = if cfg!(windows) { "& " } else { "" };
        Ok(format!("{prefix}{args} configure"))
    }

    fn command(&self, configure: Option<(&str, &str)>) -> Result<Command, String> {
        if self.0.is_empty()
            && let Some((node, entry)) = std::env::current_exe()
                .ok()
                .as_deref()
                .and_then(bundled_cli)
        {
            let mut command = Command::new(&node);
            node_cli_args(&mut command, &entry, configure);
            if let Some(directory) = entry.parent() {
                command.current_dir(directory);
            }
            command.env_remove("NODE_OPTIONS").env_remove("NODE_PATH");
            configure_process(&mut command, node.parent());
            return Ok(command);
        }
        let path = Path::new(&self.0);
        let mut path = path.to_path_buf();
        #[cfg(windows)]
        if self.0.is_empty() {
            path = std::env::var_os("APPDATA").map_or_else(
                || "ncm-cli.exe".into(),
                |app_data| {
                    Path::new(&app_data).join("npm/node_modules/@music163/ncm-cli/dist/index.js")
                },
            );
        }
        if path.as_os_str().is_empty() {
            path = "ncm-cli".into();
        }
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        // npm 在 Windows 的 .cmd 包装器会经 cmd.exe 解释参数，直接调用 Node 入口。
        if cfg!(windows)
            && !["js", "exe"]
                .iter()
                .any(|valid| extension.eq_ignore_ascii_case(valid))
        {
            return Err("Windows 请选择 ncm-cli 的 dist/index.js 或 ncm-cli.exe".into());
        }
        let mut command = if extension.eq_ignore_ascii_case("js") {
            let mut node = Command::new("node");
            node_cli_args(&mut node, &path, configure);
            node
        } else {
            if configure.is_some() {
                return Err("自动初始化需要内置 CLI 或自定义 CLI 的 dist/index.js".into());
            }
            Command::new(&path)
        };
        configure_process(&mut command, path.parent());
        Ok(command)
    }
}

fn node_cli_args(command: &mut Command, entry: &Path, configure: Option<(&str, &str)>) {
    if let Some((field, variable)) = configure {
        command.args(["-e", CONFIGURE_FROM_ENV, "--"]);
        command.arg(entry).args([field, variable]);
    } else {
        command.arg(entry);
    }
}

async fn run_cli(
    mut command: Command,
    args: &[&str],
    credentials: Option<(&str, &str)>,
) -> Result<std::process::Output, String> {
    command
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .env("NO_COLOR", "1");
    if let Some((app_id, private_key)) = credentials {
        command
            .env("NETEASE_APP_ID", app_id)
            .env("NETEASE_PRIVATE_KEY", private_key);
    }
    command.output().await.map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            "找不到 ncm-cli 或 Node.js。请确认应用包完整，或填写自定义 CLI 的绝对路径".into()
        }
        std::io::ErrorKind::PermissionDenied => "无法执行 ncm-cli，请检查文件权限".into(),
        _ => "启动官方 CLI 失败".into(),
    })
}

fn missing_credentials(output: &std::process::Output) -> bool {
    String::from_utf8_lossy(&output.stderr).contains("API key 未设置")
}

fn bundled_cli(executable: &Path) -> Option<(PathBuf, PathBuf)> {
    let directory = executable.parent()?;
    let bundle = directory
        .parent()
        .filter(|parent| parent.file_name() == Some(OsStr::new("Contents")))
        .filter(|_| directory.file_name() == Some(OsStr::new("MacOS")));
    let cli = bundle.map_or_else(
        || directory.join("ncm-cli"),
        |contents| contents.join("Resources/ncm-cli"),
    );
    let node = bundle.map_or_else(
        || cli.join(if cfg!(windows) { "node.exe" } else { "node" }),
        |contents| contents.join("Helpers/node"),
    );
    let entry = cli.join("node_modules/@music163/ncm-cli/dist/index.js");
    (node.is_file() && entry.is_file()).then_some((node, entry))
}

fn configure_process(command: &mut Command, directory: Option<&Path>) {
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    let paths = directory
        .filter(|path| path.is_absolute())
        .into_iter()
        .map(Path::to_path_buf)
        .chain(std::env::split_paths(&search_path));
    #[cfg(target_os = "macos")]
    // Finder 的 PATH 通常不包含 Homebrew，CLI 可能需要从那里启动 mpv。
    let paths = paths.chain([
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/usr/bin".into(),
    ]);
    if let Ok(search_path) = std::env::join_paths(paths) {
        command.env("PATH", search_path);
    }
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
}

fn parse_json(stdout: &[u8]) -> Result<Value, String> {
    // 部分版本在 JSON 前打印日志。逐行尝试对象起点，避免把日志拼进响应。
    let output = std::str::from_utf8(stdout).map_err(|_| "官方 CLI 返回的内容不是 UTF-8")?;
    std::iter::once(output)
        .chain(
            output
                .match_indices('\n')
                .map(|(offset, _)| &output[offset + 1..]),
        )
        .filter_map(|tail| serde_json::from_str(tail.trim()).ok())
        .find(|value: &Value| value.is_object() || value.is_array())
        .ok_or_else(|| "官方 CLI 未返回 JSON。请确认版本与登录状态".into())
}

fn login_required(message: &str) -> bool {
    ["未登录", "请先登录", "登录已过期", "重新登录", "完成登录"]
        .iter()
        .any(|text| message.contains(text))
}

fn cli_failure(body: &Value) -> String {
    let message = body["message"]
        .as_str()
        .or_else(|| body["msg"].as_str())
        .unwrap_or_default();
    if login_required(message) {
        LoginStatus::NotSignedIn.label().into()
    } else if message.contains("请求总量超限") || message.contains("限流") {
        "官方开放平台调用额度已用完或请求过于频繁".into()
    } else if message.contains("mpv") {
        "官方 CLI 无法使用 mpv。请安装或检查 CLI 的播放器设置".into()
    } else if message.contains("版权") || message.contains("不可播") || message.contains("无法播放")
    {
        "官方 CLI 未能播放此内容，请检查版权和账号权限".into()
    } else {
        // CLI 输出可能包含授权地址、请求参数或音源链接，界面与日志只传递固定文案。
        "官方 CLI 操作失败，请在终端检查 CLI 登录与命令状态".into()
    }
}

fn parse_items(kind: Kind, json: &Value) -> Result<Vec<Item>, String> {
    let field = match kind {
        Kind::Song => "songs",
        Kind::Playlist => "playlists",
    };
    let mut node = json;
    for _ in 0..5 {
        if let Some(items) = node.as_array() {
            let parsed: Vec<_> = items
                .iter()
                .filter_map(|row| parse_item(kind, row))
                .collect();
            if parsed.is_empty() && !items.is_empty() {
                return Err("官方 CLI 返回了无法识别的曲目或歌单".into());
            }
            return Ok(parsed);
        }
        let Some(next) = [field, "records", "items", "list", "data", "result"]
            .into_iter()
            .find_map(|key| {
                node.get(key)
                    .filter(|value| value.is_array() || value.is_object())
            })
        else {
            break;
        };
        node = next;
    }
    Err("官方 CLI 返回的列表格式无法识别".into())
}

fn parse_item(kind: Kind, row: &Value) -> Option<Item> {
    let name = row["name"]
        .as_str()
        .or_else(|| row["title"].as_str())?
        .trim();
    if name.is_empty() {
        return None;
    }
    let original_id = [
        &row["originalId"],
        &row["original_id"],
        &row["originId"],
        &row["id"],
    ]
    .into_iter()
    .find_map(|id| {
        id.as_u64()
            .or_else(|| id.as_str()?.parse().ok())
            .filter(|id| *id > 0)
            .map(|id| id.to_string())
    });
    let encrypted_id = [&row["encryptedId"], &row["encrypted_id"], &row["id"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(str::to_owned)
        .or_else(|| match kind {
            Kind::Playlist => original_id.clone(),
            Kind::Song => None,
        });
    let subtitle = row["artists"]
        .as_array()
        .map(|artists| {
            artists
                .iter()
                .filter_map(|artist| artist.as_str().or_else(|| artist["name"].as_str()))
                .collect::<Vec<_>>()
                .join(" / ")
        })
        .or_else(|| {
            row["artist"]
                .as_str()
                .or_else(|| row["artists"].as_str())
                .or_else(|| row["creator"]["nickname"].as_str())
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let playable = row["visible"].as_bool() != Some(false)
        && row["plLevel"].as_str() != Some("none")
        && row["playFlag"].as_bool() != Some(false);
    Some(Item {
        name: name.to_owned(),
        subtitle,
        kind,
        encrypted_id,
        original_id,
        playable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bundled_cli_uses_the_app_installation_layout() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let portable = root.join("portable/ncm-cli");
        let contents = root.join("网易云音乐.app/Contents");
        for (executable, node, cli) in [
            (
                root.join("portable/music"),
                portable.join(if cfg!(windows) { "node.exe" } else { "node" }),
                portable,
            ),
            (
                contents.join("MacOS/music"),
                contents.join("Helpers/node"),
                contents.join("Resources/ncm-cli"),
            ),
        ] {
            let entry = cli.join("node_modules/@music163/ncm-cli/dist/index.js");
            std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
            std::fs::write(&entry, "").unwrap();
            assert!(bundled_cli(&executable).is_none());
            std::fs::create_dir_all(node.parent().unwrap()).unwrap();
            std::fs::write(&node, "").unwrap();
            assert_eq!(bundled_cli(&executable), Some((node, entry)));
        }
    }

    #[test]
    fn cli_initialization_arguments_only_identify_the_credential_field() {
        let mut command = Command::new("node");
        let entry = Path::new("/path with space/dist/index.js");
        node_cli_args(
            &mut command,
            entry,
            Some(("privateKey", "NETEASE_PRIVATE_KEY")),
        );
        let arguments: Vec<_> = command.as_std().get_args().collect();
        assert_eq!(
            arguments,
            [
                OsStr::new("-e"),
                OsStr::new(CONFIGURE_FROM_ENV),
                OsStr::new("--"),
                entry.as_os_str(),
                OsStr::new("privateKey"),
                OsStr::new("NETEASE_PRIVATE_KEY"),
            ]
        );
    }

    #[test]
    fn official_playback_requires_a_playable_song_and_both_ids() {
        let response = json!({"success": true, "data": {"records": [
            {"id": "1CE4E2A5D6869390649E6FF192436A5F", "originalId": "731", "name": "单曲", "artists": [{"name": "艺人"}]},
            {"id": "1CE4E2A5D6869390649E6FF192436A5F", "originalId": 732, "name": "下架", "visible": false},
            {"id": 733, "name": "缺加密 ID"}
        ]}});
        let items = parse_items(Kind::Song, &response).unwrap();
        assert_eq!(items[0].subtitle, "艺人");
        assert_eq!(
            items[0].play_command().unwrap(),
            [
                "play",
                "--song",
                "--encrypted-id",
                "1CE4E2A5D6869390649E6FF192436A5F",
                "--original-id",
                "731"
            ]
        );
        assert!(items[1].play_command().is_none());
        assert!(items[2].play_command().is_none());

        let playlists = parse_items(
            Kind::Playlist,
            &json!({"playlists": [{"id": 879, "name": "歌单"}]}),
        )
        .unwrap();
        assert_eq!(
            playlists[0].play_command().unwrap(),
            [
                "play",
                "--playlist",
                "--encrypted-id",
                "879",
                "--original-id",
                "879"
            ]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn library_playback_matches_the_original_song_id() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fake ncm-cli");
        fs::write(
            &path,
            r#"#!/bin/sh
if [ "$3" = search ] && [ "$6" = '同名歌曲 歌手' ]; then
    printf '%s\n' '{"success":true,"data":{"songs":[
        {"originalId":"92","encryptedId":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","name":"同名歌曲"},
        {"originalId":"91","encryptedId":"BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB","name":"同名歌曲"},
        {"originalId":"93","encryptedId":"CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC","name":"同名歌曲","visible":false}
    ]}}'
    exit
fi
if [ "$3" = play ] && [ "$4" = --song ] && [ "$5" = --encrypted-id ] &&
   [ "$6" = BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB ] && [ "$7" = --original-id ] && [ "$8" = 91 ]; then
    printf '%s\n' '{"success":true}'
    exit
fi
exit 1
"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let cli = OfficialCli::new(path.to_str().unwrap()).unwrap();
        let mut song = Song {
            id: 91,
            name: "同名歌曲".into(),
            ar: serde_json::from_value(json!([{"id": 1, "name": "歌手"}])).unwrap(),
            ..Song::default()
        };
        cli.play_song(&song).await.unwrap();
        song.id = 93;
        assert_eq!(
            cli.play_song(&song).await.unwrap_err(),
            "官方 CLI 返回的这首歌不可播放或缺少加密 ID"
        );
        song.id = 94;
        assert_eq!(
            cli.play_song(&song).await.unwrap_err(),
            "官方 CLI 未找到这首歌的对应版本"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn official_cli_passes_literal_arguments_and_checks_json_business_status() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fake ncm-cli");
        fs::write(
            &path,
            r#"#!/bin/sh
if [ "$1" = login ]; then
    printf '%s\n' '{"success":true}'
    exit
fi
if [ "$1" = credential-probe ]; then
    [ "$#" -eq 1 ] && [ "$NETEASE_APP_ID" = fixture-app-id ] && [ "$NETEASE_PRIVATE_KEY" = fixture-private-key ]
    exit $?
fi
if [ "$3" = search ] && [ "$6" = '中 文 ; $HOME' ]; then
    printf '%s\n' 'CLI startup info' '{"success":true,"data":{"songs":[]}}'
    exit
fi
printf '%s\n' '{"success":false,"message":"请求总量超限"}'
"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let cli = OfficialCli::new(path.to_str().unwrap()).unwrap();
        let output = run_cli(
            cli.command(None).unwrap(),
            &["credential-probe"],
            Some(("fixture-app-id", "fixture-private-key")),
        )
        .await
        .unwrap();
        assert!(output.status.success());
        assert!(cli.login_status().await.unwrap() == LoginStatus::Ready);
        assert!(
            cli.search(Kind::Song, "中 文 ; $HOME")
                .await
                .unwrap()
                .is_empty()
        );
        let error = cli.control(&["pause".into()]).await.unwrap_err();
        assert!(error.contains("额度"));
    }
}
