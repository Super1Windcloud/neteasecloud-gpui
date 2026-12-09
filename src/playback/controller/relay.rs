use super::PlaybackController;
use crate::{
    api::{MusicApi, official::OfficialCli},
    models::Song,
    playback::{PlaybackError, PlaybackEvent},
};
use gpui::{Context, ReadGlobal};
use std::time::Duration;
use tokio::sync::watch;

pub(super) struct CliRelay {
    cli: Result<OfficialCli, String>,
    has_track: bool,
    stopping: Option<watch::Receiver<bool>>,
}

impl CliRelay {
    pub(super) fn new(path: &str) -> Self {
        Self {
            cli: OfficialCli::new(path),
            has_track: false,
            stopping: None,
        }
    }
}

pub(super) enum RelayCommand {
    Play(Box<Song>),
    SetPlaying(bool),
}

impl PlaybackController {
    pub(crate) fn uses_cli_playback(&self) -> bool {
        self.relay.is_some()
    }

    pub(super) fn cli_has_track(&self) -> bool {
        self.relay.as_ref().is_some_and(|relay| relay.has_track)
    }

    pub(crate) fn set_cli_relay(&mut self, path: Option<&str>) {
        if let (Some(relay), Some(path)) = (&mut self.relay, path) {
            relay.cli = OfficialCli::new(path);
        } else {
            self.relay = path.map(CliRelay::new);
        }
    }

    pub(super) fn request_cli_play_state(&mut self, playing: bool, cx: &mut Context<Self>) {
        self.play_when_ready = playing;
        if self.request.is_some() {
            return;
        }
        if self.cli_has_track() {
            if self.state.is_playing != playing {
                self.dispatch_cli(RelayCommand::SetPlaying(playing), cx);
            }
        } else if playing && let Some(song) = self.state.current_song.clone() {
            self.load_song(song, Duration::ZERO, true, cx);
        }
    }

    pub(super) fn dispatch_cli(&mut self, command: RelayCommand, cx: &mut Context<Self>) {
        let Some(relay) = &self.relay else {
            return;
        };
        let cli = relay.cli.clone();
        let mut stopping = relay.stopping.clone();
        let revision = self.state.revision;
        let starting = matches!(command, RelayCommand::Play(_));
        let playing = !matches!(command, RelayCommand::SetPlaying(false));
        let task = MusicApi::global(cx).runtime.spawn(async move {
            if let Some(stopping) = &mut stopping {
                let _ = stopping.wait_for(|stopped| *stopped).await;
            }
            let cli = cli?;
            match command {
                RelayCommand::Play(song) => cli.play_song(&song).await,
                RelayCommand::SetPlaying(playing) => {
                    cli.control(&[if playing { "resume" } else { "pause" }.into()])
                        .await
                }
            }
        });
        self.request = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let result = task
                .await
                .unwrap_or_else(|_| Err("官方 CLI 播放任务失败".into()));
            let _ = this.update(cx, |this, cx| {
                if this.state.revision != revision {
                    return;
                }
                this.request = None;
                this.state.loading = false;
                match result {
                    Ok(()) => {
                        if let Some(relay) = &mut this.relay {
                            relay.has_track = true;
                        }
                        if starting {
                            this.state.position = Duration::ZERO;
                        }
                        this.state.is_playing = playing;
                        this.state.error = None;
                        this.save_cache();
                        if this.play_when_ready != playing {
                            this.request_cli_play_state(this.play_when_ready, cx);
                        }
                    }
                    Err(error) if starting => {
                        this.play_when_ready = false;
                        this.fail(PlaybackError::Other(error));
                    }
                    Err(error) => {
                        this.play_when_ready = this.state.is_playing;
                        this.state.error = Some(PlaybackError::Other(error));
                    }
                }
                this.publish(cx, PlaybackEvent::SnapshotChanged);
            });
        })
        .detach();
    }

    pub(super) fn stop_cli_playback(&mut self, cx: &mut Context<Self>) {
        let Some(relay) = &mut self.relay else {
            return;
        };
        if !std::mem::take(&mut relay.has_track) && !self.state.loading {
            return;
        }
        if let Some(request) = self.request.take() {
            request.abort();
        }
        let cli = relay.cli.clone();
        let (done, stopped) = watch::channel(false);
        let previous = relay.stopping.replace(stopped);
        MusicApi::global(cx).runtime.spawn(async move {
            if let Some(mut previous) = previous {
                let _ = previous.wait_for(|stopped| *stopped).await;
            }
            if let Ok(cli) = cli {
                let _ = cli.control(&["stop".into()]).await;
            }
            let _ = done.send(true);
        });
    }
}
