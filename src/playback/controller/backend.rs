use super::{CliRelay, PlaybackController};
use crate::{
    api::MusicApi,
    persistence::{MusicBackendPreference, PlaybackBackend},
    playback::PlaybackEvent,
    ui::components::Toast,
};
use gpui::{Context, ReadGlobal};

impl PlaybackController {
    pub(crate) fn backend(&self) -> PlaybackBackend {
        self.preference.backend()
    }

    pub(crate) fn cli_path(&self) -> &str {
        &self.preference.cli_path
    }

    pub(crate) fn preference_saving(&self) -> bool {
        self.preference_saving
    }

    pub(crate) fn select_backend(&mut self, backend: PlaybackBackend, cx: &mut Context<Self>) {
        if self.backend() != backend {
            let mut preference = self.preference.clone();
            preference.set_backend(backend);
            self.save_preference(preference, cx);
        }
    }

    pub(crate) fn set_cli_path(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.cli_path() != path {
            let mut preference = self.preference.clone();
            preference.cli_path = path.into();
            self.save_preference(preference, cx);
        }
    }

    fn save_preference(&mut self, preference: MusicBackendPreference, cx: &mut Context<Self>) {
        if self.preference_saving {
            return;
        }
        self.preference_saving = true;
        let persistence = self.persistence.clone();
        let save = MusicApi::global(cx).runtime.spawn_blocking(move || {
            persistence.save_music_backend(&preference)?;
            Ok::<_, std::io::Error>(preference)
        });
        cx.spawn(async move |this, cx| {
            let result = save.await;
            let _ = this.update(cx, |this, cx| {
                this.preference_saving = false;
                match result {
                    Ok(Ok(preference)) => this.apply_preference(preference, cx),
                    Ok(Err(error)) => {
                        log::warn!("保存播放器设置失败：{error}");
                        Toast::show(cx, "保存播放器设置失败");
                    }
                    Err(error) => {
                        log::warn!("播放器设置保存任务失败：{error}");
                        Toast::show(cx, "保存播放器设置失败");
                    }
                }
                this.publish(cx, PlaybackEvent::SnapshotChanged);
            });
        })
        .detach();
        self.publish(cx, PlaybackEvent::SnapshotChanged);
    }

    fn apply_preference(&mut self, preference: MusicBackendPreference, cx: &mut Context<Self>) {
        let backend = preference.backend();
        if backend != self.backend() || backend == PlaybackBackend::Cli {
            let position = if self.engine.has_source() {
                self.engine.position().min(self.state.duration)
            } else {
                self.state.position
            };
            self.cancel_heart_request();
            self.stop_cli_playback(cx);
            self.stop_audio();
            self.state.position = position;
            self.state.actual_quality = None;
            self.relay =
                (backend == PlaybackBackend::Cli).then(|| CliRelay::new(&preference.cli_path));
            self.save_cache();
        }
        self.preference = preference;
    }

    pub(super) fn handoff_to_netease(&self, song_id: u64, cx: &mut Context<Self>) {
        let revision = self.state.revision;
        let stopping = self.cli_stopping.clone();
        cx.spawn(async move |this, cx| {
            Self::wait_for_cli_stop(stopping).await;
            let _ = this.update(cx, |this, cx| {
                if this.state.revision == revision {
                    crate::desktop::open_official_song(song_id, cx);
                }
            });
        })
        .detach();
    }
}
