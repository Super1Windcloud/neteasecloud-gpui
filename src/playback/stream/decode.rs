use super::{
    download::{Cache, CacheReader},
    output::{BUFFER_SECONDS, BufferedSource, Chunk, Pcm},
};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use symphonia::core::{
    codecs::audio::{
        AudioDecoderOptions,
        well_known::{CODEC_ID_FLAC, CODEC_ID_MP3},
    },
    errors::Error,
    formats::{SeekMode, SeekTo, TrackType, probe::Hint},
    io::MediaSourceStream,
    units::{Time, TimeBase},
};

const PCM_CHUNKS: usize = 20;
pub(super) type Ready = tokio::sync::oneshot::Sender<(BufferedSource, Option<Duration>)>;

struct DecodeFailure {
    message: String,
    corrupt: bool,
}

impl DecodeFailure {
    fn operation(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            corrupt: false,
        }
    }

    fn corrupt(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            corrupt: true,
        }
    }

    fn from_error(context: &str, error: Error) -> Self {
        // 网络/取消由 CacheReader 返回 IoError(Other)，不代表文件内容损坏。
        // 不支持的格式、资源限制和解析器重置也不应淘汰可复用的文件。
        let corrupt = matches!(&error, Error::DecodeError(_))
            || matches!(&error, Error::IoError(error) if error.kind() == io::ErrorKind::UnexpectedEof);
        Self {
            message: format!("{context}：{error}"),
            corrupt,
        }
    }
}

fn send_ready(
    ready: &mut Option<Ready>,
    pcm: &Arc<Pcm>,
    spec: Option<(u16, u32)>,
    duration: Option<Duration>,
) {
    if let Some((channels, sample_rate)) = spec
        && let Some(sender) = ready.take()
    {
        let _ = sender.send((
            BufferedSource {
                pcm: pcm.clone(),
                channels,
                sample_rate,
                chunk: None,
                sample_index: 0,
                playback_gain: 1.,
            },
            duration,
        ));
    }
}

/// 每次 seek 重建读取器和解码器；失败和被打断的读取不会留下损坏的解析状态。
pub(super) fn decode(
    cache: Arc<Cache>,
    pcm: Arc<Pcm>,
    ready: Ready,
    source_duration: Option<Duration>,
) {
    let mut ready = Some(ready);
    let mut spec = None;
    let mut target = Duration::ZERO;
    let mut generation = 0;
    loop {
        let result = decode_generation(
            &cache,
            &pcm,
            generation,
            target,
            &mut ready,
            &mut spec,
            source_duration,
        );
        let mut data = pcm.data.lock().unwrap();
        if pcm.control.is_current(generation) {
            match result {
                Ok(()) => data.decode_finished = true,
                Err(error) => {
                    if error.corrupt {
                        // 只有确认内容损坏时淘汰租约，操作失败后仍允许恢复下载并提交。
                        cache.invalidate();
                    }
                    data.error = Some(error.message);
                }
            }
            pcm.changed.notify_all();
            if ready.is_some() {
                return;
            }
        }
        while data.seek.is_none() && !pcm.control.cancelled.load(Ordering::Acquire) {
            data = pcm.changed.wait(data).unwrap();
        }
        if pcm.control.cancelled.load(Ordering::Acquire) {
            return;
        }
        target = data.seek.take().unwrap();
        generation = pcm.control.generation.load(Ordering::Acquire);
    }
}

fn time_duration(time: Time) -> Duration {
    // 编码器的预滚包可带负时间戳，播放进度从零开始。
    let nanos = time.as_nanos().max(0);
    Duration::new(
        (nanos / 1_000_000_000) as u64,
        (nanos % 1_000_000_000) as u32,
    )
}

fn seek_time(position: Duration, native_target: Duration, target: Duration) -> Duration {
    if position >= native_target {
        target + (position - native_target)
    } else {
        target.saturating_sub(native_target - position)
    }
}

fn decode_generation(
    cache: &Arc<Cache>,
    pcm: &Arc<Pcm>,
    generation: u64,
    mut target: Duration,
    ready: &mut Option<Ready>,
    output_spec: &mut Option<(u16, u32)>,
    source_duration: Option<Duration>,
) -> Result<(), DecodeFailure> {
    let eof = Arc::new(AtomicBool::new(false));
    let reader = CacheReader {
        cache: cache.clone(),
        position: 0,
        generation,
        eof: eof.clone(),
    };
    let stream = MediaSourceStream::new(Box::new(reader), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&Hint::new(), stream, Default::default(), Default::default())
        .map_err(|error| DecodeFailure::from_error("音频格式读取失败", error))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| DecodeFailure::operation("音频中没有可播放的轨道"))?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| DecodeFailure::operation("音频缺少解码参数"))?;
    let sample_time_base = params.sample_rate.and_then(TimeBase::try_from_recip);
    let time_base = track
        .time_base
        .or(sample_time_base)
        .ok_or_else(|| DecodeFailure::operation("音频缺少时间基准"))?;
    let native_duration = track
        .duration
        .and_then(|duration| time_base.calc_duration(duration))
        .or_else(|| sample_time_base?.calc_duration(track.num_frames?.into()))
        .map(time_duration);
    let codec = params.codec;
    let sample_rate = params.sample_rate.filter(|rate| *rate > 0).unwrap_or(48000);
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(
            params,
            &AudioDecoderOptions::default().verify(target.is_zero()),
        )
        .map_err(|error| DecodeFailure::from_error("音频解码器初始化失败", error))?;
    let duration = if codec == CODEC_ID_MP3 {
        source_duration.or(native_duration)
    } else {
        native_duration
    };
    if let Some(duration) = duration {
        // 进度条以整数毫秒表示终点；显式跳到终点无需向容器请求不存在的帧。
        // 初次加载仍需解码以创建输出源，结束状态由输出端消费后交给控制器。
        if ready.is_none() && !target.is_zero() && target.as_millis() >= duration.as_millis() {
            return Ok(());
        }
        target = target.min(duration.saturating_sub(Duration::from_micros(1)));
    }
    // MP3 无 Xing 时容器时长是估计。按可信 API 时长换算粗定位的比例，避免提前钳制目标。
    let native_target = if codec == CODEC_ID_MP3
        && let (Some(native), Some(duration)) = (native_duration, duration)
        && !duration.is_zero()
    {
        native.mul_f64(target.as_secs_f64() / duration.as_secs_f64())
    } else {
        target
    };
    let mut expected_position = Duration::ZERO;
    if !target.is_zero() {
        // ponytail: MP3 Coarse 按字节比例定位；VBR 精确跳转需接入 Xing/VBRI 索引。
        // MP3 的 Accurate 模式会从头扫描；FLAC/MP4 使用自身索引。
        let time = Time::try_from_nanos_u128(native_target.as_nanos())
            .ok_or_else(|| DecodeFailure::operation("播放位置超出可跳转范围"))?;
        let seeked = format
            .seek(
                SeekMode::Coarse,
                SeekTo::Time {
                    time,
                    track_id: Some(track_id),
                },
            )
            .map_err(|error| DecodeFailure::operation(format!("无法跳转播放位置：{error}")))?;
        expected_position = seek_time(
            time_duration(time_base.calc_time_saturating(seeked.actual_ts)),
            native_target,
            target,
        );
    }
    let mut decoded_end = expected_position;
    let mut decoded_any = false;
    let mut buffer = Vec::<f32>::new();
    loop {
        if !pcm.control.is_current(generation) {
            return Ok(());
        }
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => {
                // 文件真正读完且时长匹配才算 EOF；文件内部的短读属于损坏。
                let tolerance = Duration::from_secs_f64(2. / f64::from(sample_rate));
                let complete = decoded_any
                    && if codec == CODEC_ID_MP3 {
                        // MP3 缺少 Xing 时，容器时长仅是码率估算，不能据此判定损坏。
                        eof.load(Ordering::Acquire)
                    } else {
                        duration.map_or_else(
                            || eof.load(Ordering::Acquire),
                            |duration| decoded_end + tolerance >= duration,
                        )
                    };
                if !complete {
                    return Err(DecodeFailure::corrupt("音频内容提前结束或已损坏，请重试"));
                }
                if decoder.finalize().verify_ok == Some(false) {
                    return Err(DecodeFailure::corrupt("音频校验失败，文件可能已损坏"));
                }
                // 短于起播门槛的歌曲在正常 EOF 时也必须交出输出源。
                send_ready(ready, pcm, *output_spec, duration);
                return Ok(());
            }
            Err(error) => return Err(DecodeFailure::from_error("音频读取失败", error)),
        };
        if packet.track_id != track_id {
            continue;
        }
        let audio = decoder
            .decode(&packet)
            .map_err(|error| DecodeFailure::from_error("音频解码失败", error))?;
        let spec = audio.spec();
        let channels = u16::try_from(spec.channels().count())
            .map_err(|_| DecodeFailure::operation("音频声道过多"))?;
        let rate = spec.rate();
        if channels == 0 || rate == 0 {
            return Err(DecodeFailure::corrupt("音频声道或采样率无效"));
        }
        if output_spec.is_some_and(|expected| expected != (channels, rate)) {
            return Err(DecodeFailure::operation("歌曲播放期间声道或采样率发生变化"));
        }
        *output_spec = Some((channels, rate));
        audio.copy_to_vec_interleaved(&mut buffer);
        // Symphonia 的解码器已处理 gapless trim，包时间戳对应解码后的有效样本。
        let position = seek_time(
            time_duration(time_base.calc_time_saturating(packet.pts)),
            native_target,
            target,
        );
        if codec == CODEC_ID_FLAC && position > decoded_end + Duration::from_micros(100) {
            return Err(DecodeFailure::corrupt("音频帧缺失或已损坏，请重试"));
        }
        let frames = audio.frames();
        decoded_end = position + Duration::from_secs_f64(frames as f64 / f64::from(rate));
        decoded_any |= frames > 0;
        let skip = ((target.saturating_sub(position).as_secs_f64() * f64::from(rate)).ceil()
            as usize)
            .min(frames);
        let samples = &buffer[skip * channels as usize..];
        if samples.is_empty() {
            continue;
        }
        let chunk_samples = (rate as usize / 20).max(1) * channels as usize;
        for (index, samples) in samples.chunks(chunk_samples).enumerate() {
            // 分配和复制放在锁外，音频回调换块时只需与短暂的队列操作竞争。
            let chunk = Chunk {
                samples: samples.to_vec(),
                generation,
                position: position
                    + Duration::from_secs_f64(
                        (skip + index * chunk_samples / channels as usize) as f64 / f64::from(rate),
                    ),
            };
            let mut data = pcm.data.lock().unwrap();
            // 按样本量限制约 1 s，而不是按包数。
            while data.queued_samples >= chunk_samples * PCM_CHUNKS
                && pcm.control.is_current(generation)
            {
                data = pcm.changed.wait(data).unwrap();
            }
            if !pcm.control.is_current(generation) {
                return Ok(());
            }
            data.queued_samples += samples.len();
            data.chunks.push_back(chunk);
            let buffered = data.queued_samples
                >= (f64::from(rate) * f64::from(channels) * BUFFER_SECONDS) as usize;
            drop(data);
            pcm.changed.notify_all();
            if buffered {
                send_ready(ready, pcm, *output_spec, duration);
            }
        }
    }
}
