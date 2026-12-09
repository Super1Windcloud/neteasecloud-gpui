use gpui::prelude::{FluentBuilder, StatefulInteractiveElement};
use gpui::*;
use gpui_kit::base::input::{Input, InputEvent, InputState};
use gpui_kit::base::{Button, ColorTokens, Theme};

use crate::{
    api::official::{LoginStatus, OfficialCli},
    playback::{PlaybackController, PlaybackEvent},
    state::resource::Resource,
};

const CLI_GUIDE: &str =
    "https://developer.music.163.com/st/developer/document?docId=2327e302009c437eb02af48f63d6e514";

pub(crate) struct OfficialPage {
    playback: Entity<PlaybackController>,
    settings_open: bool,
    cli_path: Entity<InputState>,
    login: Resource<LoginStatus>,
    authorization: Resource<Arc<Image>>,
    settings_message: Option<String>,
    _input_subscription: Subscription,
    _playback_subscription: Subscription,
}

impl OfficialPage {
    pub(crate) fn new(
        playback: Entity<PlaybackController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cli_path = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("留空优先使用内置 ncm-cli");
            let path = playback.read(cx).cli_path().to_owned();
            input.set_value(path, window, cx);
            input
        });
        let input_subscription = cx.subscribe(&cli_path, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.login.reset();
                this.authorization.reset();
                this.settings_message = None;
                cx.notify();
            }
        });
        let playback_subscription = cx.subscribe(&playback, |_, _, event, cx| {
            if matches!(event, PlaybackEvent::SnapshotChanged) {
                cx.notify();
            }
        });
        Self {
            playback,
            settings_open: false,
            cli_path,
            login: Resource::new(),
            authorization: Resource::new(),
            settings_message: None,
            _input_subscription: input_subscription,
            _playback_subscription: playback_subscription,
        }
    }

    pub(super) fn settings_open(&self) -> bool {
        self.settings_open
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

    fn settings(&self, colors: ColorTokens, cx: &mut Context<Self>) -> impl IntoElement {
        let playback = self.playback.read(cx);
        let saving = playback.preference_saving();
        let path_changed = self.cli_path.read(cx).value().trim() != playback.cli_path();
        let busy = self.login.is_loading() || self.authorization.is_loading();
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
                            .child("设置 · ncm-cli"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_sm().child("自定义 CLI 路径（可选）"))
                            .child(Input::new(&self.cli_path)),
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
                            .child(
                                button("ncm-cli-save-path", "保存路径", colors)
                                    .disabled(saving || !path_changed)
                                    .on_click(cx.listener(|page, _, _, cx| {
                                        let path = page.cli_path.read(cx).value();
                                        page.playback.update(cx, |playback, cx| {
                                            playback.set_cli_path(path.trim(), cx);
                                        });
                                    })),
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
}

impl Render for OfficialPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::global(cx).tokens.colors;
        self.settings(colors, cx)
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
