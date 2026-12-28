use chacha20poly1305::{
    aead::{Aead, Payload},
    XChaCha20Poly1305, XNonce,
};
use davey::{DaveSession, MediaType};
use std::collections::HashMap;

struct Speaker {
    user: u64,
    decoder: Option<opus::Decoder>,
    last: Option<u16>,
}

#[derive(Default)]
pub(crate) struct Receiver(HashMap<u32, Speaker>);

impl Receiver {
    pub fn remove(&mut self, user: u64) {
        self.0.retain(|_, s| s.user != user);
    }

    pub fn map(&mut self, data: &[u8]) -> Option<()> {
        let ssrc = u32::from_be_bytes(data.get(..4)?.try_into().ok()?);
        let user = u64::from_be_bytes(data[4..].try_into().ok()?);
        if self.0.get(&ssrc).is_some_and(|s| s.user == user) {
            return Some(());
        }
        self.remove(user);
        if self.0.len() < 256 || self.0.contains_key(&ssrc) {
            self.0.insert(
                ssrc,
                Speaker {
                    user,
                    decoder: None,
                    last: None,
                },
            );
        }
        Some(())
    }

    pub fn decode(
        &mut self,
        dave: &mut DaveSession,
        cipher: &XChaCha20Poly1305,
        packet: &[u8],
    ) -> Option<Vec<u8>> {
        if !(32..=4096).contains(&packet.len()) || packet[0] >> 6 != 2 || packet[1] & 127 != 120 {
            return None;
        }
        let seq = u16::from_be_bytes(packet[2..4].try_into().ok()?);
        let ssrc = u32::from_be_bytes(packet[8..12].try_into().ok()?);
        let speaker = self.0.get_mut(&ssrc)?;
        if speaker
            .last
            .is_some_and(|last| !matches!(seq.wrapping_sub(last), 1..=32767))
        {
            return None;
        }
        let (body, suffix) = packet.split_at(packet.len() - 4);
        let mut nonce = XNonce::default();
        nonce[..4].copy_from_slice(suffix);
        // rtpsize includes CSRCs and the extension preamble in AAD.
        let mut start = 12 + 4 * usize::from(packet[0] & 15);
        let mut extension = 0;
        if packet[0] & 16 != 0 {
            extension = 4 * usize::from(u16::from_be_bytes(
                body.get(start + 2..start + 4)?.try_into().ok()?,
            ));
            start += 4;
        }
        let (aad, msg) = body.split_at_checked(start)?;
        let plain = cipher.decrypt(&nonce, Payload { msg, aad }).ok()?;
        let mut end = plain.len();
        if packet[0] & 32 != 0 {
            let padding = usize::from(*plain.last()?);
            if padding == 0 {
                return None;
            }
            end = end.checked_sub(padding)?;
        }
        let sealed = plain.get(extension..end)?;
        if sealed.is_empty() {
            return None;
        }
        let frame = dave.decrypt(speaker.user, MediaType::AUDIO, sealed).ok()?;
        if frame.is_empty() {
            return None;
        }
        if speaker.decoder.is_none() {
            speaker.decoder = Some(opus::Decoder::new(48000, opus::Channels::Stereo).ok()?);
        }
        let mut samples = [0i16; 5760 * 2];
        let count = speaker
            .decoder
            .as_mut()?
            .decode(&frame, &mut samples, false)
            .ok()?;
        speaker.last = Some(seq);
        let mut out = Vec::with_capacity(8 + count * 4);
        out.extend(speaker.user.to_be_bytes());
        for sample in &samples[..count * 2] {
            out.extend(sample.to_le_bytes());
        }
        Some(out)
    }
}
