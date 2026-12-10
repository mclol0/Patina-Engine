//! Vorbis music keeps compressed packets and decodes only the current packet. Loop seeks
//! re-prime the Vorbis overlap window from the preceding packet, even for a mid-packet loop.

use engine_assets::AudioLoopMeta;
use lewton::{
    audio::{PreviousWindowRight, read_audio_packet_generic},
    header::{IdentHeader, SetupHeader, read_header_comment, read_header_ident, read_header_setup},
    samples::InterleavedSamples,
};
use ogg::PacketReader;
use std::{fmt, io::Cursor, sync::Arc};

use crate::sound::{AudioError, loop_metadata};

struct Section {
    ident: IdentHeader,
    setup: SetupHeader,
    packets: Vec<Vec<u8>>,
    start: u64,
}

/// Encoded music plus its frame count and loop metadata. Multiple voices can share it.
pub struct VorbisMusic {
    sections: Vec<Section>,
    pub(crate) frames: u64,
    pub(crate) rate: u32,
    pub(crate) looping: Option<(u64, u64)>,
    pub(crate) gain: f32,
}

impl fmt::Debug for VorbisMusic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VorbisMusic")
            .field("frames", &self.frames)
            .field("rate", &self.rate)
            .finish_non_exhaustive()
    }
}

fn ogg_error(e: impl fmt::Debug) -> AudioError {
    AudioError::Ogg(format!("{e:?}"))
}

impl VorbisMusic {
    /// Demuxes and validates the container and codec headers without allocating track-length PCM.
    pub fn from_bytes(bytes: &[u8], meta: Option<&AudioLoopMeta>) -> Result<Self, AudioError> {
        let mut reader = PacketReader::new(Cursor::new(bytes));
        let mut sections = Vec::new();
        let mut frames = 0u64;
        let mut rate = 0;
        while let Some(first) = reader.read_packet().map_err(ogg_error)? {
            let serial = first.stream_serial();
            let ident = read_header_ident(&first.data).map_err(ogg_error)?;
            if rate != 0 && ident.audio_sample_rate != rate {
                return Err(ogg_error("sample rate changed in chained music"));
            }
            rate = ident.audio_sample_rate;
            let mut next = || {
                let packet = reader.read_packet_expected().map_err(ogg_error)?;
                if packet.stream_serial() != serial {
                    return Err(ogg_error("unexpected multiplexed stream"));
                }
                Ok(packet)
            };
            read_header_comment(&next()?.data).map_err(ogg_error)?;
            let setup = read_header_setup(
                &next()?.data,
                ident.audio_channels,
                (ident.blocksize_0, ident.blocksize_1),
            )
            .map_err(ogg_error)?;
            let start = frames;
            let mut packets = Vec::new();
            loop {
                let packet = next()?;
                let end = packet.last_in_stream();
                let granule = packet.absgp_page();
                packets.push(packet.data);
                if end {
                    if granule == u64::MAX {
                        return Err(ogg_error("missing end granule"));
                    }
                    frames = frames
                        .checked_add(granule)
                        .ok_or_else(|| ogg_error("duration overflow"))?;
                    break;
                }
            }
            if frames > start {
                sections.push(Section {
                    ident,
                    setup,
                    packets,
                    start,
                });
            }
        }
        if frames == 0 || rate == 0 {
            return Err(AudioError::Empty);
        }
        let (looping, gain) = loop_metadata(meta, frames, rate);
        Ok(Self {
            sections,
            frames,
            rate,
            looping,
            gain,
        })
    }
}

/// Decoder state for a single voice. The offset index grows by one integer per visited
/// packet. Each side of an interpolated sample can read a different packet.
pub(crate) struct MusicCursor {
    track: Arc<VorbisMusic>,
    section: usize,
    offsets: Vec<Vec<u64>>,
    previous: PreviousWindowRight,
    next_packet: usize,
    blocks: [Block; 2],
}

#[derive(Default)]
struct Block {
    start: u64,
    channels: usize,
    samples: Vec<i16>,
}
impl Block {
    fn frame(&self, index: u64) -> Option<(f32, f32)> {
        let local = usize::try_from(index.checked_sub(self.start)?).ok()?;
        let i = local.checked_mul(self.channels)?;
        let left = *self.samples.get(i)?;
        let right = if self.channels > 1 {
            self.samples[i + 1]
        } else {
            left
        };
        Some((f32::from(left) / 32768.0, f32::from(right) / 32768.0))
    }
}
impl fmt::Debug for MusicCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.track.fmt(f)
    }
}

impl MusicCursor {
    pub(crate) fn track(&self) -> &VorbisMusic {
        &self.track
    }

    pub(crate) fn new(track: Arc<VorbisMusic>) -> Self {
        let offsets = track.sections.iter().map(|s| vec![s.start]).collect();
        Self {
            track,
            section: 0,
            offsets,
            previous: PreviousWindowRight::new(),
            next_packet: 0,
            blocks: Default::default(),
        }
    }

    pub(crate) fn frame(&mut self, frame: u64) -> Result<(f32, f32), AudioError> {
        if let Some(v) = self.blocks.iter().find_map(|b| b.frame(frame)) {
            return Ok(v);
        }
        let section = self.track.sections.partition_point(|s| s.start <= frame) - 1;
        let s = &self.track.sections[section];
        let offsets = &mut self.offsets[section];
        let mut index = offsets.partition_point(|&start| start <= frame) - 1;
        let decode = |idx: usize,
                      window: &mut PreviousWindowRight|
         -> Result<InterleavedSamples<i16>, AudioError> {
            let packet = s
                .packets
                .get(idx)
                .ok_or_else(|| ogg_error("track shorter than end granule"))?;
            read_audio_packet_generic(&s.ident, &s.setup, packet, window).map_err(ogg_error)
        };
        if section != self.section || index != self.next_packet {
            self.previous = PreviousWindowRight::new();
            if index > 0 {
                decode(index - 1, &mut self.previous)?;
            }
        }
        self.section = section;
        loop {
            let block = decode(index, &mut self.previous)?;
            let start = offsets[index];
            let section_end = self
                .track
                .sections
                .get(section + 1)
                .map_or(self.track.frames, |s| s.start);
            let mut samples = block.samples;
            let channels = block.channel_count;
            let n = ((samples.len() / channels) as u64).min(section_end - start);
            samples.truncate(n as usize * channels);
            index += 1;
            if offsets.len() == index {
                offsets.push(start + n);
            }
            self.next_packet = index;
            self.blocks.swap(0, 1);
            self.blocks[0] = Block {
                start,
                channels,
                samples,
            };
            if let Some(v) = self.blocks[0].frame(frame) {
                return Ok(v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mixer, MixerCommand, decode_audio};
    use engine_assets::AudioFormat;
    const TONE: &[u8] = include_bytes!("../tests/fixtures/tone.ogg");

    #[test]
    fn packet_cursor_matches_reference_on_seek_and_at_resampled_loop_seam() {
        let meta = AudioLoopMeta {
            loop_start_samples: Some(14001),
            loop_end_samples: Some(31719),
            volume_db: Some(-3.0),
            ..Default::default()
        };
        let pcm = Arc::new(decode_audio(TONE, AudioFormat::OggVorbis, Some(&meta)).unwrap());
        let track = Arc::new(VorbisMusic::from_bytes(TONE, Some(&meta)).unwrap());
        assert_eq!(track.frames, pcm.frames());
        let mut cursor = MusicCursor::new(track.clone());
        for i in (0..track.frames).chain([16300, 3, 22031, 150, 19]) {
            assert_eq!(
                cursor.frame(i).unwrap().0,
                pcm.samples[i as usize],
                "frame {i}"
            );
        }
        assert!(
            cursor
                .blocks
                .iter()
                .map(|b| b.samples.capacity())
                .sum::<usize>()
                < 8192
        );
        let mut reference = Mixer::new(44100, 2, 4);
        let mut streamed = Mixer::new(44100, 2, 4);
        reference.apply(MixerCommand::PlayMusic {
            sound: pcm,
            fade_secs: 0.02,
            gain: 1.0,
        });
        streamed.apply(MixerCommand::PlayVorbisMusic {
            track,
            fade_secs: 0.02,
        });
        for _ in 0..200 {
            let mut a = [0.; 1024];
            let mut b = [0.; 1024];
            reference.render(&mut a);
            streamed.render(&mut b);
            assert_eq!(a, b);
        }
        assert!(VorbisMusic::from_bytes(&TONE[..TONE.len() / 2], None).is_err());
    }
}
