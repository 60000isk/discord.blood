//! Small C ABI around Davey. Sessions stay on the synchronous Blood voice loop's thread.
use davey::{DaveSession, ProposalsOperationType, DAVE_PROTOCOL_VERSION};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    num::NonZeroU16,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::atomic::{AtomicU64, Ordering},
};

struct Session {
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
            11 | 13 => {
                let user = u64::from_be_bytes(data.try_into().ok()?);
                if op == 11 {
                    self.peers.insert(user);
                } else if user != d.user_id() {
                    self.peers.remove(&user);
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
    if (src.is_null() && len != 0) || dst.is_null() || len > 4 * 1024 * 1024 {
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
        db_close(a);
        db_close(b);
    }
}
