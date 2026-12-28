use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use davey::DaveSession;
use hound::{SampleFormat, WavReader};
use opus::{Application, Channels, Encoder};
use std::{collections::VecDeque, io::Cursor};

pub(crate) const FRAME: usize = 960;
const SILENCE: &[u8] = &[0xf8, 0xff, 0xfe];
const MAX_BYTES: usize = 64 * 1024 * 1024;

use super::source::{State, Stream};
enum Source {
    Wav(WavReader<Cursor<Vec<u8>>>),
    Stream(Stream),
}
struct Track {
    source: Source,
    size: usize,
}

#[derive(Default)]
pub(crate) struct Player {
    pub receiver: super::receive::Receiver,
    queue: VecDeque<Track>,
    transport: Option<Transport>,
    paused: bool,
    volume: Option<u8>,
    tail: u8,
}

struct Transport {
    cipher: XChaCha20Poly1305,
    encoder: Encoder,
    ssrc: [u8; 4],
    sequence: u16,
    timestamp: u32,
    counter: u32,
}

impl Transport {
    fn new(data: &[u8]) -> Option<Self> {
        if data.len() != 36 {
            return None;
        }
        let mut random = [0u8; 6];
        getrandom::fill(&mut random).ok()?;
        let mut encoder = Encoder::new(48000, Channels::Stereo, Application::Audio).ok()?;
        encoder.set_bitrate(opus::Bitrate::Bits(96000)).ok()?;
        Some(Self {
            cipher: XChaCha20Poly1305::new_from_slice(&data[4..]).ok()?,
            encoder,
            ssrc: data[..4].try_into().ok()?,
            sequence: u16::from_be_bytes(random[..2].try_into().ok()?),
            timestamp: u32::from_be_bytes(random[2..].try_into().ok()?),
            counter: 0,
        })
    }

    // Discord's rtpsize mode authenticates the fixed RTP header as associated data.
    fn packet(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        let mut header = vec![0x80, 0x78];
        header.extend(self.sequence.to_be_bytes());
        header.extend(self.timestamp.to_be_bytes());
        header.extend(self.ssrc);
        let mut nonce = XNonce::default();
        nonce[..4].copy_from_slice(&self.counter.to_be_bytes());
        self.counter = self.counter.checked_add(1)?;
        let body = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: frame,
                    aad: &header,
                },
            )
            .ok()?;
        header.extend(body);
        header.extend(&nonce[..4]);
        self.sequence = self.sequence.wrapping_add(1);
        self.timestamp = self.timestamp.wrapping_add(FRAME as u32);
        Some(header)
    }
}

impl Player {
    fn enqueue(&mut self, data: &[u8]) -> Option<()> {
        let size = data.len();
        if self.queue.len() >= 32
            || self.queue.iter().map(|t| t.size).sum::<usize>() + size > MAX_BYTES
        {
            return None;
        }
        if !data.starts_with(b"RIFF") {
            self.queue.push_back(Track {
                source: Source::Stream(Stream::mp3(data)?),
                size,
            });
            return Some(());
        }
        let wav = WavReader::new(Cursor::new(data.to_vec())).ok()?;
        let spec = wav.spec();
        if spec.sample_rate != 48000
            || spec.bits_per_sample != 16
            || spec.sample_format != SampleFormat::Int
            || !(1..=2).contains(&spec.channels)
            || wav.duration() == 0
            || wav.len() as usize > size / 2
        {
            return None;
        }
        self.queue.push_back(Track {
            source: Source::Wav(wav),
            size,
        });
        Some(())
    }

    fn pcm(&mut self) -> Option<[i16; FRAME * 2]> {
        let mut pcm = [0; FRAME * 2];
        let volume = i32::from(self.volume.unwrap_or(100));
        for pair in pcm.as_chunks_mut::<2>().0 {
            let Some(track) = self.queue.front_mut() else {
                break;
            };
            let Source::Wav(wav) = &mut track.source else {
                break;
            };
            let stereo = wav.spec().channels == 2;
            let mut samples = wav.samples::<i16>();
            let a = samples.next()?.ok()?;
            let b = if stereo { samples.next()?.ok()? } else { a };
            pair[0] = (i32::from(a) * volume / 100) as i16;
            pair[1] = (i32::from(b) * volume / 100) as i16;
            if samples.len() == 0 {
                self.queue.pop_front();
            }
        }
        Some(pcm)
    }

    fn tick(&mut self, dave: &mut DaveSession) -> Option<Vec<u8>> {
        if !dave.can_encrypt() {
            return None;
        }
        let mut block = None;
        let mut buffering = false;
        if !self.paused {
            while let Some(Track {
                source: Source::Stream(stream),
                ..
            }) = self.queue.front_mut()
            {
                match stream.poll() {
                    State::Waiting => {
                        buffering = true;
                        break;
                    }
                    State::End => {
                        self.queue.pop_front();
                    }
                    State::Failed => {
                        self.queue.pop_front();
                        return Some(vec![1]);
                    }
                    State::Data(mut samples) => {
                        let level = i32::from(self.volume.unwrap_or(100));
                        for sample in samples.iter_mut() {
                            *sample = (i32::from(*sample) * level / 100) as i16;
                        }
                        block = Some(samples);
                        break;
                    }
                }
            }
        }
        let frame = if self.paused || buffering || self.queue.is_empty() {
            if self.tail == 0 {
                return Some(Vec::new());
            }
            self.tail -= 1;
            SILENCE.to_vec()
        } else {
            let pcm = match block {
                Some(data) => *data,
                None => self.pcm()?,
            };
            self.tail = 5;
            self.transport
                .as_mut()?
                .encoder
                .encode_vec(&pcm, 1150)
                .ok()?
        };
        let sealed = dave.encrypt_opus(&frame).ok()?;
        self.transport.as_mut()?.packet(&sealed)
    }

    pub(crate) fn command(
        &mut self,
        dave: &mut DaveSession,
        op: u32,
        data: &[u8],
    ) -> Option<Vec<u8>> {
        match op {
            100 if self.transport.is_none() => self.transport = Some(Transport::new(data)?),
            101 => self.enqueue(data)?,
            102 => return self.tick(dave),
            103 => self.paused = true,
            104 => self.paused = false,
            105 => {
                self.queue.pop_front();
            }
            106 => {
                self.queue.clear();
                self.paused = false;
            }
            108 if self.queue.len() < 32 => self.queue.push_back(Track {
                source: Source::Stream(Stream::url(data)?),
                size: 0,
            }),
            109 => self.receiver.map(data)?,
            110 => {
                return Some(
                    self.receiver
                        .decode(dave, &self.transport.as_ref()?.cipher, data)
                        .unwrap_or_default(),
                )
            }
            107 if data.len() == 1 && data[0] <= 100 => self.volume = Some(data[0]),
            _ => return None,
        }
        Some(Vec::new())
    }
}
