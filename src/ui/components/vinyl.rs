mod rotation;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{prelude::FluentBuilder, *};

use super::vinyl_stage::{TONEARM_SCALE, vinyl_stage};
use crate::playback::{PlaybackController, PlaybackEvent};
use crate::ui::assets::{load_track_cover, track_cover_url};
use rotation::RotatedImage;

const LARGE_COVER_RATIO: f32 = 0.63;

/// 大小唱片共用时钟；暂停后保留角度，恢复播放时继续转。
#[derive(Clone, Copy, Default)]
pub(in crate::ui) struct RotationClock {
    elapsed: Duration,
    started: Option<Instant>,
}

impl RotationClock {
    fn sync(&mut self, playing: bool, now: Instant) {
        if playing {
            self.started.get_or_insert(now);
        } else if let Some(started) = self.started.take() {
            self.elapsed += now.duration_since(started);
        }
    }

    fn angle_degrees(self, now: Instant) -> f32 {
        let elapsed = self.elapsed
            + self
                .started
                .map_or(Duration::ZERO, |started| now.duration_since(started));
        (elapsed.as_secs_f64() % 40.) as f32 * 9.
    }
}

/// 唱片播放状态与时钟；动画绘制层挂在窗口根部，不重建缓存页面。
pub(in crate::ui) struct Vinyl {
    clock: Rc<Cell<RotationClock>>,
    disc_path: &'static str,
    cover_url: Option<String>,
    playing: bool,
    placement: Rc<Cell<Option<Placement>>>,
    images: Rc<RefCell<VinylImages>>,
    _playback_subscription: Subscription,
}

#[derive(Default)]
struct VinylImages {
    disc: RotatedImage,
    cover: RotatedImage,
    arm: RotatedImage,
}

#[derive(Clone, Copy)]
struct Placement {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    opacity: f32,
    arm_angle: Option<f32>,
}

impl Vinyl {
    pub(in crate::ui) fn new(
        playback: Entity<PlaybackController>,
        clock: Rc<Cell<RotationClock>>,
        disc_path: &'static str,
        cx: &mut Context<Self>,
    ) -> Self {
        // 黑胶只关心播放态和封面：换歌、播放/暂停都在 SnapshotChanged 里，
        // 100ms 的位置推进不打到这，旋转由时钟自己驱动。
        let subscription = cx.subscribe(&playback, |this, playback, event, cx| {
            if matches!(event, PlaybackEvent::SnapshotChanged) && this.sync(playback.read(cx)) {
                cx.notify();
            }
        });
        let mut this = Self {
            clock,
            disc_path,
            cover_url: None,
            playing: false,
            placement: Rc::default(),
            images: Rc::default(),
            _playback_subscription: subscription,
        };
        this.sync(playback.read(cx));
        this
    }

    pub(in crate::ui) fn clear(&self) {
        self.placement.set(None);
    }

    /// 页面只留下占位；动画绘制层挂在缓存页面旁边。
    pub(in crate::ui) fn placeholder(
        &self,
        side: f32,
        opacity: f32,
        arm_angle: Option<f32>,
    ) -> Div {
        let placement = self.placement.clone();
        div()
            .size(px(side))
            .flex_none()
            .child(div().size_full())
            // 位置依赖每帧 prepaint，不能复用滚动图层中缓存的旧坐标。
            .on_children_prepainted(move |bounds, window, _| {
                placement.set(Some(Placement {
                    bounds: bounds[0],
                    mask: window.content_mask(),
                    opacity,
                    arm_angle,
                }));
            })
    }

    fn sync(&mut self, playback: &PlaybackController) -> bool {
        let snapshot = playback.snapshot();
        let playing_changed = self.playing != snapshot.is_playing;
        self.playing = snapshot.is_playing;
        let mut clock = self.clock.get();
        clock.sync(self.playing, Instant::now());
        self.clock.set(clock);
        let cover_url = snapshot.current_song.as_ref().map(|song| {
            track_cover_url(
                song.al.pic_url.as_deref(),
                if self.disc_path == "images/disc.png" {
                    480
                } else {
                    80
                },
            )
        });
        let cover_changed = self.cover_url != cover_url;
        self.cover_url = cover_url;
        playing_changed || cover_changed
    }
    /// 直接挂到窗口根部，避免独立 Entity 的绘制缓存复用旧的占位坐标。
    pub(in crate::ui) fn overlay(&self) -> AnyElement {
        let placement = self.placement.clone();
        let clock = self.clock.clone();
        let disc_path = self.disc_path;
        let cover_ratio = if disc_path == "images/disc.png" {
            LARGE_COVER_RATIO
        } else {
            2. / 3.
        };
        let cover_url = self.cover_url.clone();
        let images = self.images.clone();
        let playing = self.playing;
        canvas(
            move |_, window, cx| {
                let placement = placement.get()?;
                if placement.opacity <= 0. || !placement.bounds.intersects(&placement.mask.bounds) {
                    return None;
                }
                let side = placement.bounds.size.width;
                let degrees = clock.get().angle_degrees(Instant::now());
                let mut images = images.borrow_mut();
                let disc = window
                    .use_asset::<ImgResourceLoader>(&Resource::Embedded(disc_path.into()), cx)
                    .and_then(|result| result.ok());
                let disc_frame = images.disc.update(disc, side, degrees, window);
                let cover = cover_url
                    .as_deref()
                    .and_then(|url| load_track_cover(url, window, cx))
                    .and_then(|result| result.ok());
                let cover_frame = images
                    .cover
                    .update(cover, side * cover_ratio, degrees, window);
                let disc = div()
                    .size(side)
                    .relative()
                    .children(disc_frame.map(|image| img(image).size_full()))
                    .when_some(cover_frame, |disc, cover| {
                        disc.child(
                            img(cover)
                                .absolute()
                                .left(relative((1. - cover_ratio) / 2.))
                                .top(relative((1. - cover_ratio) / 2.))
                                .size(relative(cover_ratio))
                                .rounded_full(),
                        )
                    });
                let content = match placement.arm_angle {
                    Some(arm_angle) => {
                        let arm = window
                            .use_asset::<ImgResourceLoader>(
                                &Resource::Embedded("images/vinylHandle.svg".into()),
                                cx,
                            )
                            .and_then(|result| result.ok());
                        let arm_frame =
                            images
                                .arm
                                .update(arm, side * TONEARM_SCALE, arm_angle, window);
                        vinyl_stage(side, disc, arm_frame.map(img)).into_any_element()
                    }
                    None => disc.into_any_element(),
                };
                let mut element = div()
                    .size(side)
                    .opacity(placement.opacity)
                    .child(content)
                    .into_any_element();
                window.with_content_mask(Some(placement.mask), |window| {
                    element.layout_as_root(size(side.into(), side.into()), window, cx);
                    element.prepaint_at(placement.bounds.origin, window, cx);
                });
                Some((element, placement.mask, playing && !cx.reduce_motion()))
            },
            |_, frame, window, cx| {
                if let Some((mut element, mask, animate)) = frame {
                    window.with_content_mask(Some(mask), |window| element.paint(window, cx));
                    if animate && window.is_visible() {
                        window.request_animation_frame();
                    }
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element()
    }
}
