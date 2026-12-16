//! Offline H.264/AAC movie writer. The caller supplies rendered frames and mixed PCM.

use std::{collections::VecDeque, io::Cursor};

use lantern_audio::aac;
use lantern_media::isobmff::{AvcConfig, Brand, CodecConfig, Edit, FourCc, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
use lantern_video::h264::{Encoder, EncoderConfig, Packet, PacketFormat, Preset, YuvFrame};

const VIDEO_TIMESCALE: u32 = 100;
pub const AUDIO_RATE: u32 = 48_000;

pub struct Movie {
    writer: Mp4Writer<Cursor<Vec<u8>>>,
    video_track: usize,
    video: Encoder,
    audio: Option<(usize, aac::Encoder)>,
    time: i64,
    pending: VecDeque<(i64, u16)>,
    size: (usize, usize),
}

impl Movie {
    pub fn new(size: (u32, u32), mov: bool, audio_duration_cs: Option<u64>) -> Result<Self, String> {
        let (width, height) = size;
        if [width, height].into_iter().any(|side| !(2..=3840).contains(&side) || side % 2 != 0) {
            return Err("H.264: expected even frame dimensions within 2–3840 pixels".into());
        }
        let mut config = EncoderConfig::new(width, height, 20, 1);
        config.bframes = 0;
        config.preset = Preset::Speed;
        config.threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
        config.format = PacketFormat::LengthPrefixed;
        let video = Encoder::new(config).map_err(detail)?;
        let avc = AvcConfig::parse(&video.avcc()).map_err(detail)?;
        let entry = SampleEntry::video(FourCc(*b"avc1"), CodecConfig::Avc(avc), width as u16, height as u16);
        let brand = if mov { Brand::Mov } else { Brand::Mp4 };
        let mut writer = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(brand)).map_err(detail)?;
        let video_track = writer.add_track(TrackConfig::new(entry, VIDEO_TIMESCALE)).map_err(detail)?;
        let audio = if let Some(duration) = audio_duration_cs {
            let encoder = aac::Encoder::new(aac::EncoderConfig::cbr(AUDIO_RATE, 2, 128_000)).map_err(detail)?;
            let mut track = TrackConfig::new(SampleEntry::aac(encoder.audio_specific_config(), 2, AUDIO_RATE), AUDIO_RATE);
            track.roll_distance = Some(-1);
            track.edits.push(Edit {
                segment_duration: duration.saturating_mul(10),
                media_time: i64::from(encoder.priming_samples()),
                media_rate: 0x10000,
            });
            Some((writer.add_track(track).map_err(detail)?, encoder))
        } else {
            None
        };
        Ok(Self { writer, video_track, video, audio, time: 0, pending: VecDeque::new(), size: (width as usize, height as usize) })
    }

    /// Opaque RGBA pixels. The dimensions must match the configured, even frame size.
    pub fn frame(&mut self, rgba: &[u8], duration_cs: u16) -> Result<(), String> {
        let (width, height) = self.size;
        if rgba.len() != width * height * 4 || duration_cs == 0 {
            return Err("H.264: invalid input frame".into());
        }
        let (y, u, v) = yuv420(rgba, width, height);
        let frame = YuvFrame { y: &y, u: &u, v: &v, y_stride: width, uv_stride: width / 2 };
        let packets = self.video.encode(&frame, self.time).map_err(detail)?;
        self.pending.push_back((self.time, duration_cs));
        self.time += i64::from(duration_cs);
        self.video_packets(packets)
    }

    pub fn audio(&mut self, left: &[f32], right: &[f32]) -> Result<(), String> {
        if let Some((track, encoder)) = &mut self.audio {
            let packets = encoder.encode(&[left, right]);
            audio_packets(&mut self.writer, *track, packets)?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        let packets = self.video.flush();
        self.video_packets(packets)?;
        if !self.pending.is_empty() {
            return Err("H.264: missing packets".into());
        }
        if let Some((track, encoder)) = &mut self.audio {
            audio_packets(&mut self.writer, *track, encoder.flush())?;
        }
        self.writer.finish().map(Cursor::into_inner).map_err(detail)
    }

    fn video_packets(&mut self, packets: Vec<Packet>) -> Result<(), String> {
        for packet in packets {
            let Some((_, duration)) = self.pending.pop_front().filter(|(time, _)| *time == packet.pts) else {
                return Err("H.264: unexpected packet timestamp".into());
            };
            self.writer
                .write_sample(self.video_track, WriteSample {
                    data: &packet.data,
                    duration: u32::from(duration),
                    composition_offset: 0,
                    is_sync: packet.keyframe,
                })
                .map_err(detail)?;
        }
        Ok(())
    }
}

fn detail(err: impl std::fmt::Display) -> String {
    err.to_string()
}

fn audio_packets(writer: &mut Mp4Writer<Cursor<Vec<u8>>>, track: usize, packets: Vec<Vec<u8>>) -> Result<(), String> {
    for packet in &packets {
        writer
            .write_sample(track, WriteSample { data: packet, duration: aac::FRAME_LEN as u32, composition_offset: 0, is_sync: true })
            .map_err(detail)?;
    }
    Ok(())
}

/// BT.709 limited range, with each chroma sample averaging a 2×2 block.
fn yuv420(rgba: &[u8], w: usize, h: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let rgb = |i: usize| {
        let i = i * 4;
        (i32::from(rgba[i]), i32::from(rgba[i + 1]), i32::from(rgba[i + 2]))
    };
    let y = (0..w * h)
        .map(|i| {
            let (r, g, b) = rgb(i);
            (16 + ((47 * r + 157 * g + 16 * b + 128) >> 8)).clamp(16, 235) as u8
        })
        .collect();
    let mut u = Vec::with_capacity(w * h / 4);
    let mut v = Vec::with_capacity(w * h / 4);
    for row in (0..h).step_by(2) {
        for col in (0..w).step_by(2) {
            let i = row * w + col;
            let (r, g, b) = [i, i + 1, i + w, i + w + 1]
                .map(rgb)
                .into_iter()
                .fold((0, 0, 0), |(r, g, b), (rr, gg, bb)| (r + rr, g + gg, b + bb));
            u.push((128 + ((-26 * r - 87 * g + 113 * b + 512) >> 10)).clamp(16, 240) as u8);
            v.push((128 + ((112 * r - 102 * g - 10 * b + 512) >> 10)).clamp(16, 240) as u8);
        }
    }
    (y, u, v)
}
