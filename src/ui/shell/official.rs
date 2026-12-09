use gpui::prelude::{FluentBuilder, StatefulInteractiveElement};
use gpui::*;
use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::base::{Button, ColorTokens, Theme};

use crate::{
    api::{
        MusicApi,
        official::{Item, Kind, LoginStatus, OfficialCli},
    },
    persistence::{MusicBackendPreference, Persistence},
    state::resource::Resource,
};

const CLI_GUIDE: &str =
    "https://developer.music.163.com/st/developer/document?docId=2327e302009c437eb02af48f63d6e514";

pub(super) struct BackendChanged;

#[derive(Clone, Copy, Eq, PartialEq)]
enum MusicMode {
    Builtin,
    CliPlayback,
    Official,
}

pub(crate) struct OfficialPage {
    persistence: Persistence,
    preference: MusicBackendPreference,
    settings_open: bool,
    cli_path: Entity<InputState>,
    keyword: Entity<InputState>,
    results: Resource<Vec<Item>>,
    login: Resource<LoginStatus>,
    authorization: Resource<Arc<Image>>,
    control: Resource<()>,
    switching: bool,
    settings_message: Option<String>,
    heading: String,
    player_message: Option<String>,
    scroll: ScrollHandle,
    _input_subscriptions: [Subscription; 2],
}

impl EventEmitter<BackendChanged> for OfficialPage {}

impl OfficialPage {
    pub(crate) fn new(
        persistence: Persistence,
        preference: MusicBackendPreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cli_path = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("留空优先使用内置 ncm-cli");
            input.set_value(preference.cli_path.as_str(), window, cx);
            input
        });
        let keyword = cx.new(|cx| InputState::new(window, cx).placeholder("搜索歌曲或歌单"));
        let input_subscriptions = [
            cx.subscribe(&cli_path, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.login.reset();
                    this.authorization.reset();
                    this.settings_message = None;
                    cx.notify();
                }
            }),
            cx.subscribe(&keyword, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.search(Kind::Song, cx);
                }
            }),
        ];
        let mut this = Self {
            persistence,
            preference,
            settings_open: false,
            cli_path,
            keyword,
            results: Resource::new(),
            login: Resource::new(),
            authorization: Resource::new(),
            control: Resource::new(),
            switching: false,
            settings_message: None,
            heading: String::new(),
            player_message: None,
            scroll: ScrollHandle::new(),
            _input_subscriptions: input_subscriptions,
        };
        if this.preference.official_enabled {
            this.check_login(cx);
        }
        this
    }

    pub(super) fn settings_open(&self) -> bool {
        self.settings_open
            || (self.preference.official_enabled && self.login.value() != Some(&LoginStatus::Ready))
    }

    pub(super) fn relay_path(&self) -> Option<&str> {
        self.preference.relay_path()
    }

    pub(super) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        if self.settings_open && !self.login.is_loading() && self.login.value().is_none() {
            self.check_login(cx);
        }
        cx.notify();
    }

    fn check_login(&mut self, cx: &mut Context<Self>) {
        let cli = OfficialCli::new(self.cli_path.read(cx).value().as_ref());
        self.settings_message = None;
        self.login.reset();
        self.login.fetch(
            "official CLI login check",
            cx,
            |page| &mut page.login,
            async move { cli?.login_status().await },
        );
    }

    fn copy_configuration_command(&mut self, cx: &mut Context<Self>) {
        let command = OfficialCli::new(self.cli_path.read(cx).value().as_ref())
            .and_then(|cli| cli.configure_command());
        self.settings_message = Some(match command {
            Ok(command) => {
                cx.write_to_clipboard(ClipboardItem::new_string(command));
                "已复制配置命令，请粘贴到终端运行".into()
            }
            Err(error) => error,
        });
        cx.notify();
    }

    fn request_login(&mut self, cx: &mut Context<Self>) {
        let cli = OfficialCli::new(self.cli_path.read(cx).value().as_ref());
        self.settings_message = None;
        self.authorization.reset();
        self.authorization.fetch(
            "official CLI request authorization",
            cx,
            |page| &mut page.authorization,
            async move { crate::ui::login::login_qr(&cli?.login_url().await?) },
        );
    }

    fn switch_backend(&mut self, mode: MusicMode, cx: &mut Context<Self>) {
        if self.switching || self.control.is_loading() {
            return;
        }
        let uses_cli = mode != MusicMode::Builtin;
        let path = if uses_cli {
            self.cli_path.read(cx).value().trim().to_owned()
        } else {
            self.preference.cli_path.clone()
        };
        let next = MusicBackendPreference {
            official_enabled: mode == MusicMode::Official,
            cli_playback: mode == MusicMode::CliPlayback,
            cli_path: path,
        };
        let persistence = self.persistence.clone();
        self.switching = true;
        self.settings_message = None;
        let worker = MusicApi::global(cx).runtime.spawn(async move {
            if uses_cli {
                let status = OfficialCli::new(&next.cli_path)?.login_status().await?;
                if status != LoginStatus::Ready {
                    return Err(status.label().to_owned());
                }
            }
            tokio::task::spawn_blocking(move || {
                persistence
                    .save_music_backend(&next)
                    .map_err(|_| "保存音乐接口设置失败".to_owned())?;
                Ok(next)
            })
            .await
            .map_err(|_| "保存音乐接口设置失败".to_owned())?
        });
        cx.spawn(async move |this, cx| {
            let result = worker
                .await
                .unwrap_or_else(|_| Err("切换音乐接口失败".into()));
            let _ = this.update(cx, |page, cx| {
                page.switching = false;
                match result {
                    Ok(preference) => {
                        cx.global_mut::<MusicApi>()
                            .set_official_enabled(preference.official_enabled);
                        page.preference = preference;
                        page.results.reset();
                        page.control.reset();
                        page.player_message = None;
                        page.heading.clear();
                        page.settings_open = false;
                        cx.emit(BackendChanged);
                    }
                    Err(error) => page.settings_message = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn search(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let text = self.keyword.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let cli = OfficialCli::new(&self.preference.cli_path);
        self.begin_results(format!(
            "{} · {text}",
            if kind == Kind::Song {
                "单曲"
            } else {
                "歌单"
            }
        ));
        self.results.fetch(
            "official CLI search",
            cx,
            |page| &mut page.results,
            async move { cli?.search(kind, &text).await },
        );
    }

    fn browse(
        &mut self,
        title: &'static str,
        kind: Kind,
        category: &'static str,
        command: &'static str,
        cx: &mut Context<Self>,
    ) {
        let cli = OfficialCli::new(&self.preference.cli_path);
        self.begin_results(title.to_owned());
        self.results.fetch(
            "official CLI library",
            cx,
            |page| &mut page.results,
            async move {
                cli?.browse(kind, &[category, command, "--userInput", title])
                    .await
            },
        );
    }

    fn begin_results(&mut self, heading: String) {
        self.heading = heading;
        self.results.reset();
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn control(&mut self, args: Vec<String>, message: String, cx: &mut Context<Self>) {
        if self.switching || self.control.is_loading() {
            return;
        }
        let cli = OfficialCli::new(&self.preference.cli_path);
        self.player_message = Some(message);
        self.control.reset();
        self.control.fetch(
            "official CLI playback",
            cx,
            |page| &mut page.control,
            async move { cli?.control(&args).await },
        );
    }

    fn settings(&self, colors: ColorTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.switching || self.login.is_loading() || self.authorization.is_loading();
        let active = self.preference.official_enabled;
        let mode = if active {
            MusicMode::Official
        } else if self.preference.relay_path().is_some() {
            MusicMode::CliPlayback
        } else {
            MusicMode::Builtin
        };
        let login_status = self.login.value().copied();
        let manual_setup = !OfficialCli::has_embedded_credentials()
            || login_status == Some(LoginStatus::NeedsConfiguration);
        let setup_instructions = if manual_setup {
            "首次使用请复制配置命令到终端，填写开放平台 AppID 和私钥，再检测登录。"
        } else {
            "本应用已内置开放平台凭据。首次使用请检测登录，并按提示扫码。"
        };
        let authorization = if login_status == Some(LoginStatus::NotSignedIn) {
            self.authorization.value().cloned()
        } else {
            None
        };
        let check_status = if self.login.is_loading() {
            "正在检测官方 CLI…"
        } else {
            self.settings_message
                .as_deref()
                .or_else(|| self.authorization.error())
                .or_else(|| self.login.error())
                .or_else(|| login_status.map(LoginStatus::label))
                .unwrap_or("")
        };
        div()
            .id("music-backend-settings")
            .size_full()
            .overflow_y_scroll()
            .px_10()
            .py_6()
            .child(
                div()
                    .max_w(px(620.))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("设置 · 音乐接口"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(colors.secondary_foreground)
                            .child(match mode {
                                MusicMode::Builtin => "当前使用 ncm-api-rs 与内置播放器",
                                MusicMode::CliPlayback => "当前使用内置曲库与官方 CLI 播放",
                                MusicMode::Official => "当前使用网易云官方 CLI",
                            }),
                    )
                    .child(div().text_sm().child(
                        "官方模式使用随应用提供的 ncm-cli，音频由配置的 mpv 或网易云客户端播放。",
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_sm().child("自定义 CLI 路径（可选）"))
                            .when(active || self.switching, |row| {
                                let path = self.cli_path.read(cx).value();
                                row.child(div().text_sm().child(if path.is_empty() {
                                    "优先使用内置 ncm-cli".into()
                                } else {
                                    path
                                }))
                            })
                            .when(!active && !self.switching, |row| {
                                row.child(Input::new(&self.cli_path))
                            }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(colors.secondary_foreground)
                            .child(setup_instructions),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .when(manual_setup, |row| {
                                row.child(
                                    button("ncm-cli-configure", "复制配置命令", colors)
                                        .disabled(busy)
                                        .on_click(cx.listener(|page, _, _, cx| {
                                            page.copy_configuration_command(cx)
                                        })),
                                )
                            })
                            .child(
                                button("ncm-cli-guide", "授权说明", colors)
                                    .on_click(|_, _, cx| cx.open_url(CLI_GUIDE)),
                            )
                            .child(
                                button("ncm-cli-check", "检测登录", colors)
                                    .disabled(busy)
                                    .on_click(cx.listener(|page, _, _, cx| page.check_login(cx))),
                            )
                            .when(login_status == Some(LoginStatus::NotSignedIn), |row| {
                                row.child(
                                    button("ncm-cli-login", "生成登录二维码", colors)
                                        .disabled(busy)
                                        .on_click(
                                            cx.listener(|page, _, _, cx| page.request_login(cx)),
                                        ),
                                )
                            })
                            .children(
                                [
                                    ("ncm-sdk-mode", "使用内置模式", MusicMode::Builtin),
                                    ("ncm-cli-relay", "仅用 CLI 播放", MusicMode::CliPlayback),
                                    ("ncm-cli-toggle", "启用官方模式", MusicMode::Official),
                                ]
                                .into_iter()
                                .filter(|(_, _, target)| *target != mode)
                                .map(|(id, label, target)| {
                                    button(id, label, colors)
                                        .disabled(busy || self.control.is_loading())
                                        .on_click(cx.listener(move |page, _, _, cx| {
                                            page.switch_backend(target, cx)
                                        }))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(colors.secondary_foreground)
                            .child(check_status.to_owned()),
                    )
                    .when_some(authorization, |panel, qr| {
                        panel
                            .child(img(qr).size(px(160.)).bg(white()).rounded_md())
                            .child(
                                div()
                                    .text_sm()
                                    .child("请用网易云音乐 App 扫码，确认后点击「检测登录」。"),
                            )
                    }),
            )
    }

    fn library(&self, colors: ColorTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let control_busy = self.control.is_loading();
        div()
            .size_full()
            .min_h_0()
            .px_10()
            .py_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("网易云官方 CLI"),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(250.)).child(Input::new(&self.keyword)))
                    .child(
                        button("official-search-song", "搜单曲", colors)
                            .on_click(cx.listener(|page, _, _, cx| page.search(Kind::Song, cx))),
                    )
                    .child(
                        button("official-search-playlist", "搜歌单", colors).on_click(
                            cx.listener(|page, _, _, cx| page.search(Kind::Playlist, cx)),
                        ),
                    ),
            )
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        (
                            "official-daily",
                            "每日推荐",
                            Kind::Song,
                            "recommend",
                            "daily",
                        ),
                        (
                            "official-created",
                            "我创建的歌单",
                            Kind::Playlist,
                            "playlist",
                            "created",
                        ),
                        (
                            "official-collected",
                            "我收藏的歌单",
                            Kind::Playlist,
                            "playlist",
                            "collected",
                        ),
                    ]
                    .map(|(id, label, kind, category, action)| {
                        button(id, label, colors).on_click(cx.listener(move |page, _, _, cx| {
                            page.browse(label, kind, category, action, cx)
                        }))
                    }),
                ),
            )
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        ("prev", "上一首"),
                        ("pause", "暂停"),
                        ("resume", "继续"),
                        ("next", "下一首"),
                        ("stop", "停止"),
                    ]
                    .map(|(command, label)| {
                        button(command, label, colors)
                            .disabled(control_busy)
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.control(vec![command.into()], format!("已发送{label}指令"), cx)
                            }))
                    }),
                ),
            )
            .when_some(self.playback_status(), |pane, status| {
                pane.child(
                    div()
                        .text_sm()
                        .text_color(colors.secondary_foreground)
                        .child(status.to_owned()),
                )
            })
            .when(!self.heading.is_empty(), |pane| {
                pane.child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.heading.clone()),
                )
            })
            .child(
                div()
                    .id("official-results")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(self.result_rows(colors, cx)),
            )
    }

    fn playback_status(&self) -> Option<&str> {
        if self.control.is_loading() {
            Some("正在请求外部播放器…")
        } else {
            self.control
                .error()
                .or(self.player_message.as_deref())
                .or(self.login.error())
                .or_else(|| {
                    self.login
                        .value()
                        .filter(|status| **status != LoginStatus::Ready)
                        .map(|status| status.label())
                })
        }
    }

    fn result_rows(&self, colors: ColorTokens, cx: &mut Context<Self>) -> AnyElement {
        if self.results.is_loading() {
            return div().text_sm().child("加载中…").into_any_element();
        }
        if let Some(error) = self.results.error() {
            return div().text_sm().child(error.to_owned()).into_any_element();
        }
        let Some(items) = self.results.value() else {
            return div().into_any_element();
        };
        if items.is_empty() {
            return div().text_sm().child("没有结果").into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .children(items.iter().enumerate().map(|(index, item)| {
                let play = item.play_command();
                let label = if play.is_some() {
                    "播放"
                } else {
                    "不可播放"
                };
                let title = item.name.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_h(px(48.))
                    .border_b_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(title.clone()))
                            .when(!item.subtitle.is_empty(), |row| {
                                row.child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .text_color(colors.secondary_foreground)
                                        .child(item.subtitle.clone()),
                                )
                            }),
                    )
                    .child(
                        button(("official-play", index), label, colors)
                            .disabled(play.is_none() || self.control.is_loading())
                            .on_click(cx.listener(move |page, _, _, cx| {
                                if let Some(args) = &play {
                                    page.control(args.clone(), format!("已提交播放 · {title}"), cx);
                                }
                            })),
                    )
            }))
            .into_any_element()
    }
}

impl Render for OfficialPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::global(cx).tokens.colors;
        if self.settings_open() {
            self.settings(colors, cx).into_any_element()
        } else {
            self.library(colors, cx).into_any_element()
        }
    }
}

fn button(id: impl Into<ElementId>, label: &str, colors: ColorTokens) -> Button {
    Button::new(id)
        .h(px(30.))
        .px_3()
        .rounded_md()
        .border_1()
        .border_color(colors.border)
        .text_size(px(13.))
        .text_color(colors.foreground)
        .hover(|style| style.bg(colors.accent))
        .child(label.to_owned())
}
use std::sync::Arc;
