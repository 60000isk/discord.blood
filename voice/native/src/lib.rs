//! Small C ABI around Davey. Sessions stay on the synchronous Blood voice loop's thread.
mod audio;
mod receive;
mod source;
use davey::{DaveSession, ProposalsOperationType, DAVE_PROTOCOL_VERSION};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    num::NonZeroU16,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::atomic::{AtomicU64, Ordering},
};

struct Session {
    player: audio::Player,
    dave: DaveSession,
    peers: HashSet<u64>,
}
thread_local! {
    static SESSIONS: RefCell<HashMap<u64,Session>> = RefCell::new(HashMap::new());
}
static NEXT: AtomicU64 = AtomicU64::new(1);

#[no_mangle]
pub extern "C" fn db_open(user: u64, channel: u64) -> u64 {
    catch_unwind(|| {
        if user == 0 || channel == 0 {
            return 0;
        }
        let version = NonZeroU16::new(DAVE_PROTOCOL_VERSION).unwrap();
        let Ok(dave) = DaveSession::new(version, user, channel, None) else {
            return 0;
        };
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        SESSIONS.with(|store| {
            store.borrow_mut().insert(
                id,
                Session {
                    player: audio::Player::default(),
                    dave,
                    peers: HashSet::from([user]),
                },
            )
        });
        id
    })
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn db_close(id: u64) {
    let _ = catch_unwind(|| {
        SESSIONS.with(|store| {
            store.borrow_mut().remove(&id);
        })
    });
}

impl Session {
    fn step(&mut self, op: u32, data: &[u8]) -> Option<Vec<u8>> {
        let d = &mut self.dave;
        match op {
            100..=110 => return self.player.command(d, op, data),
            11 | 13 => {
                let user = u64::from_be_bytes(data.try_into().ok()?);
                if op == 11 {
                    self.peers.insert(user);
                } else if user != d.user_id() {
                    self.peers.remove(&user);
                    self.player.receiver.remove(user);
                }
            }
            21 | 22 => {
                let transition = u16::from_be_bytes(data.try_into().ok()?);
                if op == 21 {
                    d.prepare_transition(transition, DAVE_PROTOCOL_VERSION)
                        .ok()?;
                } else if !d.execute_transition(transition).ok()? {
                    return None;
                }
                return Some(vec![u8::from(d.can_encrypt())]);
            }
            24 => {
                d.reinit(d.protocol_version(), d.user_id(), d.channel_id(), None)
                    .ok()?;

                return d.create_key_package().ok();
            }
            25 => {
                d.set_external_sender(data).ok()?;
            }
            26 => return d.create_key_package().ok(),
            27 => {
                let (kind, proposals) = data.split_first()?;
                let operation = match kind {
                    0 => ProposalsOperationType::APPEND,
                    1 => ProposalsOperationType::REVOKE,
                    _ => return None,
                };
                let users: Vec<_> = self.peers.iter().copied().collect();
                if let Some(result) = d
                    .process_proposals(operation, proposals, Some(&users))
                    .ok()?
                {
                    let mut out = result.commit;
                    if let Some(welcome) = result.welcome {
                        out.extend(welcome);
                    }
                    return Some(out);
                }
            }
            29 => return Some(vec![u8::from(d.process_commit(data).ok()?)]),
            30 => {
                let users: Vec<_> = self.peers.iter().copied().collect();
                d.process_welcome(data, Some(&users)).ok()?;
                return Some(vec![1]);
            }
            _ => return None,
        }
        Some(Vec::new())
    }
}

/// # Safety
/// Blood provides a readable input slice and a separate writable output slice
/// for this call only. Neither pointer is retained.
#[no_mangle]
pub unsafe extern "C" fn db_step(
    id: u64,
    op: u32,
    src: *const u8,
    len: usize,
    dst: *mut u8,
    cap: usize,
) -> i64 {
    if (src.is_null() && len != 0)
        || dst.is_null()
        || len > (if op == 101 { 64 } else { 4 }) * 1024 * 1024
    {
        return -1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let input = if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(src, len) }
        };
        SESSIONS.with(|store| store.borrow_mut().get_mut(&id)?.step(op, input))
    }));
    match result {
        Ok(Some(bytes)) if bytes.len() <= cap => {
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
            }
            bytes.len() as i64
        }
        Err(_) => {
            db_close(id);
            -1
        }
        _ => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_lifecycle() {
        assert_eq!(db_open(0, 1), 0);
        let id = db_open(100, 200);
        assert_ne!(id, 0);
        let mut out = vec![0; 65536];
        let mut step =
            |op| unsafe { db_step(id, op, std::ptr::null(), 0, out.as_mut_ptr(), out.len()) };
        assert!(step(26) > 0);
        assert!(step(24) > 0);
        assert_eq!(step(27), -1);
        db_close(id);
        assert_eq!(step(26), -1);
    }
}

#[cfg(test)]
mod interop {
    use super::*;
    use openmls::prelude::{
        tls_codec::{Deserialize, Serialize},
        *,
    };
    use openmls_basic_credential::SignatureKeyPair;
    use openmls_rust_crypto::OpenMlsRustCrypto;

    fn packet(id: u64, op: u32, data: &[u8]) -> Vec<u8> {
        let mut buffer = vec![0; 65536];
        let n = unsafe {
            db_step(
                id,
                op,
                data.as_ptr(),
                data.len(),
                buffer.as_mut_ptr(),
                buffer.len(),
            )
        };
        assert!(n >= 0, "Davey rejected opcode {op}");
        buffer.truncate(n as usize);
        buffer
    }

    fn wav(channels: u16, rate: u32, frames: usize) -> Vec<u8> {
        let mut data = std::io::Cursor::new(Vec::new());
        let format = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::new(&mut data, format).unwrap();
        for i in 0..frames * usize::from(channels) {
            // Short deterministic test impulses, no external audio.
            w.write_sample(if i % 127 == 0 { 16000i16 } else { 0i16 })
                .unwrap();
        }
        w.finalize().unwrap();
        data.into_inner()
    }

    #[test]
    fn rejects_invalid_sources_and_levels() {
        let id = db_open(111, 222);
        let mut out = [0u8; 8];
        for (op, data) in [
            (101, vec![0; 128]),
            (101, wav(1, 44100, 960)),
            (107, vec![101]),
            (100, vec![1; 35]),
            (102, vec![]),
        ] {
            assert_eq!(
                unsafe {
                    db_step(
                        id,
                        op,
                        data.as_ptr(),
                        data.len(),
                        out.as_mut_ptr(),
                        out.len(),
                    )
                },
                -1
            );
        }
        db_close(id);
    }

    #[test]
    fn two_peers_exchange_frames() {
        // Act as the external sender, following the Davey session test protocol.
        let suite = Ciphersuite::MLS_128_DHKEMP256_AES128GCM_SHA256_P256;
        let gateway = SignatureKeyPair::new(suite.signature_algorithm()).unwrap();
        let credential = BasicCredential::new(vec![0, 1, 1, 0]);
        let sender = ExternalSender::new(gateway.public().into(), credential.into())
            .tls_serialize_detached()
            .unwrap();
        let channel = 12345u64;
        let a = db_open(100, channel);
        let b = db_open(200, channel);
        for (peer, other) in [(a, 200u64), (b, 100u64)] {
            packet(peer, 11, &other.to_be_bytes());
            packet(peer, 25, &sender);
        }
        let provider = OpenMlsRustCrypto::default();
        let kp = KeyPackageIn::tls_deserialize_exact_bytes(&packet(b, 26, &[]))
            .unwrap()
            .validate(provider.crypto(), ProtocolVersion::Mls10)
            .unwrap();
        let request = ExternalProposal::new_add::<OpenMlsRustCrypto>(
            kp,
            GroupId::from_slice(&channel.to_be_bytes()),
            0u64.into(),
            &gateway,
            SenderExtensionIndex::new(0),
        )
        .unwrap();
        let mut proposals = vec![0];
        VLBytes::new(request.tls_serialize_detached().unwrap())
            .tls_serialize(&mut proposals)
            .unwrap();
        let response = packet(a, 27, &proposals);
        let mut welcome = response.as_slice();
        MlsMessageIn::tls_deserialize(&mut welcome).unwrap();
        let commit = &response[..response.len() - welcome.len()];
        assert_eq!(packet(a, 29, commit), [1]);
        assert_eq!(packet(b, 30, welcome), [1]);
        for peer in [a, b] {
            packet(peer, 21, &[0, 7]);
            assert_eq!(packet(peer, 22, &[0, 7]), [1]);
        }
        SESSIONS.with(|sessions| {
            let mut s = sessions.borrow_mut();
            let frame = [0x78, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77];
            let encrypted = s
                .get_mut(&a)
                .unwrap()
                .dave
                .encrypt_opus(&frame)
                .unwrap()
                .into_owned();
            assert_ne!(encrypted, frame);
            let decoded = s
                .get_mut(&b)
                .unwrap()
                .dave
                .decrypt(100, davey::MediaType::AUDIO, &encrypted)
                .unwrap();
            assert_eq!(decoded, frame);
        });
        exercise_player(a, b);
        db_close(a);
        db_close(b);
    }

    fn exercise_player(a: u64, b: u64) {
        use chacha20poly1305::{
            aead::{Aead, Payload},
            KeyInit, XChaCha20Poly1305, XNonce,
        };
        use std::net::UdpSocket;
        let mut info = [0u8; 36];
        info[..4].copy_from_slice(&987u32.to_be_bytes());
        getrandom::fill(&mut info[4..]).unwrap();
        packet(a, 100, &info);
        packet(b, 100, &info);
        let mut mapping = info[..4].to_vec();
        mapping.extend(100u64.to_be_bytes());
        packet(a, 101, &wav(1, 48000, 1920));
        packet(a, 101, &wav(2, 48000, 400));
        packet(a, 107, &[80]);
        packet(a, 103, &[]);
        assert!(packet(a, 102, &[]).is_empty());
        packet(a, 104, &[]);
        let transport = XChaCha20Poly1305::new_from_slice(&info[4..]).unwrap();

        let sockets = std::env::var_os("DISCORD_TEST_LOOPBACK").map(|_| {
            let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
            let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
            rx.set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            (tx, rx)
        });
        let mut previous: Option<(u16, u32)> = None;
        for index in 0..8u32 {
            let mut data = packet(a, 102, &[]);
            if let Some((tx, rx)) = &sockets {
                tx.send_to(&data, rx.local_addr().unwrap()).unwrap();
                let mut buf = [0u8; 2048];
                let (n, from) = rx.recv_from(&mut buf).unwrap();
                assert_eq!(from, tx.local_addr().unwrap());
                data = buf[..n].to_vec();
            }
            assert_eq!(&data[..2], &[0x80, 0x78]);
            assert_eq!(&data[8..12], &info[..4]);
            let seq = u16::from_be_bytes(data[2..4].try_into().unwrap());
            let ts = u32::from_be_bytes(data[4..8].try_into().unwrap());
            if let Some((s, t)) = previous {
                assert_eq!(seq, s.wrapping_add(1));
                assert_eq!(ts, t.wrapping_add(960));
            }
            previous = Some((seq, ts));
            let last = data.len() - 4;
            let mut nonce = XNonce::default();
            nonce[..4].copy_from_slice(&data[last..]);
            assert_eq!(&nonce[..4], &index.to_be_bytes());
            let sealed = transport
                .decrypt(
                    &nonce,
                    Payload {
                        msg: &data[12..last],
                        aad: &data[..12],
                    },
                )
                .unwrap();
            if index >= 3 {
                assert_eq!(sealed, [0xf8, 0xff, 0xfe]);
            }
            if index == 0 {
                assert!(packet(b, 110, &data).is_empty());
                packet(b, 109, &mapping);
                let mut damaged = data.clone();
                damaged[12] ^= 1;
                assert!(packet(b, 110, &damaged).is_empty());
            }
            if index == 1 {
                // One encrypted extension word and four bytes of RTP padding.
                data.truncate(12);
                data[0] |= 0x30;
                data.extend([0xbe, 0xde, 0, 1]);
                let mut plain = vec![0x10, 0x80, 0, 0];
                plain.extend(sealed);
                plain.extend([0, 0, 0, 4]);
                nonce[0] = 1;
                let encrypted = transport
                    .encrypt(
                        &nonce,
                        Payload {
                            msg: &plain,
                            aad: &data,
                        },
                    )
                    .unwrap();
                data.extend(encrypted);
                data.extend(&nonce[..4]);
            }
            let decoded = packet(b, 110, &data);
            assert_eq!(&decoded[..8], &100u64.to_be_bytes());
            assert_eq!(decoded.len(), 3848);
            if index == 0 {
                assert!(decoded[8..].iter().any(|s| *s != 0));
            }
            assert!(packet(b, 110, &data).is_empty());
        }
        assert!(packet(a, 102, &[]).is_empty());
        packet(a, 101, &wav(1, 48000, 960));
        packet(a, 105, &[]);
        assert!(packet(a, 102, &[]).is_empty());
        packet(a, 101, &wav(1, 48000, 960));
        packet(a, 106, &[]);
        assert!(packet(a, 102, &[]).is_empty());
    }
}
