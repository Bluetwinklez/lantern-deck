//! Native offline export of the slide timeline to H.264 with optional AAC narration.

use lantern_deck_media::movie::{AUDIO_RATE, Movie};
use lantern_deck_media::{ClipParams, Pcm, audio};
use lantern_deck_model::{MediaClip, Presentation, ShapeKind};
use serde_json::Value;

use crate::gif_export::{GifOptions, SlideTiming, frame_count, frame_size, on_white, render_frames, timeline};
use crate::{EngineError, Result, cmd::bad};

#[path = "video_export/locales/en.rs"]
mod en;
use en::{Message, tr};

const MAX_DURATION_CS: u64 = 20 * 60 * 100;
const MAX_PIXEL_WORK: u64 = 1_000_000_000;
const MAX_CLIP_SAMPLES: usize = 32 * 1024 * 1024;
const AUDIO_PER_CS: usize = AUDIO_RATE as usize / 100;

pub(crate) fn encode(doc: &Presentation, params: &Value, mov: bool, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    let mut options = GifOptions::from_params(params)?;
    if params.get("width").is_none_or(Value::is_null) {
        options.width = 1280;
    }
    if params.get("animateTransitions").is_none_or(Value::is_null) {
        options.animate_transitions = true;
    }
    if params.get("useSlideTimings").is_none_or(Value::is_null) {
        options.use_slide_timings = doc.show.use_timings;
    }
    let timing = timeline(doc, &options, options.delay_cs()?)?;
    let size = video_size(doc, options.width);
    let duration: u64 = timing.iter().map(|slide| u64::from(slide.duration_cs())).sum();
    let frames = frame_count(&timing);
    if duration > MAX_DURATION_CS || frames.saturating_mul(u64::from(size.0) * u64::from(size.1)) > MAX_PIXEL_WORK {
        return Err(bad("file.export", tr(Message::VideoTooLarge)));
    }
    let has_audio = !doc.show.without_narration && timing.iter().any(|t| clips(doc, t.slide).next().is_some());
    let mut movie = Movie::new(size, mov, has_audio.then_some(duration)).map_err(codec_error)?;
    render_frames(doc, &timing, size, cancelled, |_, img, delay| {
        movie.frame(&on_white(img, size.0, size.1), delay).map_err(codec_error)
    })?;
    if has_audio {
        for slide in &timing {
            write_audio(&mut movie, doc, slide, cancelled)?;
        }
    }
    crate::cmd::file::check_cancelled(cancelled)?;
    movie.finish().map_err(codec_error)
}

fn video_size(doc: &Presentation, edge: u32) -> (u32, u32) {
    let (w, h) = frame_size(doc, edge);
    // Fit the slide in the selected 16:9 resolution, rotated for portrait slides.
    let short = edge * 9 / 16;
    let (max_w, max_h) = if doc.slide_size.height > doc.slide_size.width { (short, edge) } else { (edge, short) };
    let scale = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h));
    // Round down to even dimensions for 4:2:0, keeping the frame within the preset.
    let side = |size| ((f64::from(size) * scale).round() as u32 & !1).max(2);
    (side(w), side(h))
}

fn codec_error(detail: String) -> EngineError {
    log::warn!("video export: {detail}");
    EngineError::Other(tr(Message::EncodingFailed).into())
}

fn clips(doc: &Presentation, slide: usize) -> impl Iterator<Item = &MediaClip> {
    doc.slides[slide].shapes.iter().filter_map(|shape| match &shape.kind {
        ShapeKind::Media(clip) if !clip.video && clip.autoplay => Some(clip),
        _ => None,
    })
}

struct Voice {
    pcm: Pcm,
    params: ClipParams,
    duration: f64,
    start: f64,
    end: f64,
    looping: bool,
}

impl Voice {
    fn new(doc: &Presentation, clip: &MediaClip) -> Result<Self> {
        let item = doc.media(clip.media).ok_or_else(|| bad("file.export", tr(Message::MissingAudio)))?;
        let pcm = audio::decode(&item.data).map_err(|e| EngineError::Other(e.to_string()))?;
        let params = ClipParams::from_ms(clip.trim_start_ms, clip.trim_end_ms, clip.fade_in_ms, clip.fade_out_ms, clip.volume);
        let duration = pcm.duration();
        let (start, end) = params.range(duration);
        Ok(Self { pcm, params, duration, start, end, looping: clip.loop_play })
    }

    fn mix(&self, offset: usize, left: &mut [f32], right: &mut [f32]) {
        let len = self.end - self.start;
        if self.pcm.rate == 0 || self.pcm.channels == 0 || len <= 0.0 || !len.is_finite() {
            return;
        }
        for (i, (left, right)) in left.iter_mut().zip(right).enumerate() {
            let elapsed = (offset + i) as f64 / f64::from(AUDIO_RATE);
            if !self.looping && elapsed >= len {
                break;
            }
            let time = self.start + if self.looping { elapsed % len } else { elapsed };
            let pos = time * f64::from(self.pcm.rate);
            let frame = pos as usize;
            let mix = pos.fract() as f32;
            let gain = self.params.gain(time, self.duration);
            let sample = |ch| (self.pcm.at(frame, ch) * (1.0 - mix) + self.pcm.at(frame + 1, ch) * mix) * gain;
            *left += finite_sample(sample(0));
            *right += finite_sample(sample(1));
        }
    }
}

fn finite_sample(value: f32) -> f32 {
    if value.is_finite() { value.clamp(-1.0, 1.0) } else { 0.0 }
}

fn write_audio(movie: &mut Movie, doc: &Presentation, slide: &SlideTiming, cancelled: &dyn Fn() -> bool) -> Result<()> {
    let mut voices = Vec::new();
    let mut samples = 0;
    for clip in clips(doc, slide.slide) {
        crate::cmd::file::check_cancelled(cancelled)?;
        let voice = Voice::new(doc, clip)?;
        samples += voice.pcm.samples.len();
        if samples > MAX_CLIP_SAMPLES || voices.len() >= 16 {
            return Err(bad("file.export", tr(Message::TooMuchAudio)));
        }
        voices.push(voice);
    }
    let frames = slide.duration_cs() as usize * AUDIO_PER_CS;
    let mut left = [0.0; 1024];
    let mut right = [0.0; 1024];
    for offset in (0..frames).step_by(left.len()) {
        crate::cmd::file::check_cancelled(cancelled)?;
        let len = (frames - offset).min(left.len());
        let (left, right) = (&mut left[..len], &mut right[..len]);
        left.fill(0.0);
        right.fill(0.0);
        for voice in &voices {
            voice.mix(offset, left, right);
        }
        left.iter_mut().chain(right.iter_mut()).for_each(|v| *v = finite_sample(*v));
        movie.audio(left, right).map_err(codec_error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use lantern_deck_model::{MediaClip, Presentation, ShapeKind};
    use serde_json::json;

    use crate::Session;
    use crate::cmd::file::export_snapshot;

    #[test]
    fn movie_export_writes_h264_and_mixes_autoplay_audio() {
        let mut session = Session::with_new();
        session.execute("slide.new", &json!({})).unwrap();
        session.execute("transition.set", &json!({"index": 1, "kind": "fade", "duration": 100})).unwrap();
        let st = session.doc().unwrap();
        let mut doc = Presentation::clone(&st.doc);
        let wav = wav();
        let media = doc.add_media("narration.wav", "audio/wav", wav).unwrap();
        let id = lantern_deck_model::ShapeId(doc.alloc_id().unwrap());
        Arc::make_mut(&mut doc.slides[0]).shapes.push(lantern_deck_model::Shape {
            id,
            kind: ShapeKind::Media(MediaClip { media, autoplay: true, volume: 1.0, ..Default::default() }),
            ..Default::default()
        });
        for brand in ["mp4", "mov"] {
            let path = std::env::temp_dir().join(format!("lantern-deck-movie-{}.{brand}", std::process::id()));
            let params = json!({"path": path.to_string_lossy(), "width": 64, "secondsPerSlide": 0.2});
            export_snapshot(&doc, 0, &params).unwrap();
            let bytes = Arc::new(std::fs::read(&path).unwrap());
            std::fs::remove_file(path).unwrap();
            let info = lantern_deck_media::probe(&bytes).unwrap();
            assert_eq!(info.container, brand);
            let video = info.video.unwrap();
            assert_eq!((video.width, video.height, video.frames), (64, 36, 4));
            let audio = info.audio.unwrap();
            assert_eq!((audio.sample_rate, audio.channels), (48_000, 2));
        }
    }

    fn wav() -> Vec<u8> {
        let samples = [4096_i16; 800];
        let len = (samples.len() * 2) as u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(36 + len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        for header in [16u32.to_le_bytes(), [1, 0, 1, 0], 8000u32.to_le_bytes(), 16000u32.to_le_bytes(), [2, 0, 16, 0]] {
            bytes.extend_from_slice(&header);
        }
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&len.to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }
}
