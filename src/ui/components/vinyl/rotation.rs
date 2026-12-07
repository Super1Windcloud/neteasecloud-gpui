use std::sync::Arc;

use gpui::{ImageId, Pixels, RenderImage, Window};
use image::{Frame, RgbaImage};
use resvg::tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform};
use smallvec::smallvec;

// 唱片以 9°/秒转动。复用接近的角度，限制高刷新率屏幕的重采样次数。
const ANGLE_STEPS_PER_DEGREE: f32 = 10.;
const MAX_TEXTURE_SIDE: f32 = 768.;

#[derive(Default)]
pub(super) struct RotatedImage {
    source: Option<(ImageId, Pixmap)>,
    frame: Option<((u32, i32), Arc<RenderImage>)>,
}

impl RotatedImage {
    pub(super) fn update(
        &mut self,
        source: Option<Arc<RenderImage>>,
        side: Pixels,
        degrees: f32,
        window: &mut Window,
    ) -> Option<Arc<RenderImage>> {
        let source_id = source.as_ref().map(|image| image.id);
        if self.source.as_ref().map(|(id, _)| *id) != source_id {
            self.clear_frame(window);
            self.source = source
                .as_ref()
                .and_then(|image| premultiplied(image).map(|pixels| (image.id, pixels)));
        }

        let (_, source) = self.source.as_ref()?;
        let side = (f32::from(side) * window.scale_factor())
            .ceil()
            .clamp(1., MAX_TEXTURE_SIDE) as u32;
        let angle = (degrees * ANGLE_STEPS_PER_DEGREE).round() as i32;
        let key = (side, angle);
        if let Some((previous, image)) = &self.frame
            && *previous == key
        {
            return Some(image.clone());
        }

        let pixels = rotate(source, side, angle as f32 / ANGLE_STEPS_PER_DEGREE)?;
        let frame = Arc::new(RenderImage::new(smallvec![Frame::new(pixels)]));
        self.clear_frame(window);
        self.frame = Some((key, frame.clone()));
        Some(frame)
    }

    fn clear_frame(&mut self, window: &mut Window) {
        if let Some((_, image)) = self.frame.take() {
            let _ = window.drop_image(image);
        }
    }
}

fn premultiplied(image: &RenderImage) -> Option<Pixmap> {
    let size = image.size(0);
    let mut bytes = image.as_bytes(0)?.to_vec();
    // GPUI 传入直通 alpha 的 BGRA。采样逐通道进行，可以维持 BGR 顺序。
    for pixel in bytes.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(
        bytes,
        IntSize::from_wh(size.width.0 as u32, size.height.0 as u32)?,
    )
}

fn rotate(source: &Pixmap, side: u32, degrees: f32) -> Option<RgbaImage> {
    let mut target = Pixmap::new(side, side)?;
    let (width, height) = (source.width() as f32, source.height() as f32);
    let center = side as f32 * 0.5;
    let scale = side as f32 / width.min(height);
    let transform = Transform::from_translate(-width * 0.5, -height * 0.5)
        .post_scale(scale, scale)
        .post_rotate(degrees)
        .post_translate(center, center);
    target.draw_pixmap(
        0,
        0,
        source.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        },
        transform,
        None,
    );
    let mut bytes = target.take();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha) as u8;
            }
        }
    }
    RgbaImage::from_raw(side, side, bytes)
}
