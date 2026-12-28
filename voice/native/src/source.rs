//! Lazy HTTP and MP3 decoding. Only the front track can have an active worker.
use super::audio::FRAME;
use std::{
    io::{self, Cursor, Read},
    net::{SocketAddr, ToSocketAddrs},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender, TryRecvError},
        Arc,
    },
    time::Duration,
};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{Decoder, CODEC_TYPE_MP3},
    errors::Error,
    formats::FormatReader,
    io::{MediaSourceStream, ReadOnlySource},
    probe::Hint,
};
use url::Url;

type Decoded = (u32, usize, SampleBuffer<i16>);
type Block = Box<[i16; FRAME * 2]>;
enum Input {
    Local(Vec<u8>),
    Remote(Url),
}
pub enum State {
    Data(Block),
    Waiting,
    End,
    Failed,
}
pub struct Stream {
    input: Option<Input>,
    rx: Option<mpsc::Receiver<State>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

// A skipped source stops reading even during format probing.
struct Cancellable(Box<dyn Read + Send + Sync>, Arc<AtomicBool>);
impl Read for Cancellable {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.1.load(Ordering::Relaxed) {
            return Ok(0);
        }
        self.0.read(out)
    }
}

fn public(addr: &SocketAddr) -> bool {
    match addr.ip().to_canonical() {
        std::net::IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && a != 0
                && a < 224
                && !(a == 100 && (64..128).contains(&b))
                && !(a == 198 && (18..=19).contains(&b))
                && !(a == 192 && b == 0 && c == 0)
        }
        std::net::IpAddr::V6(ip) => {
            (ip.segments()[0] & 0xe000) == 0x2000 && ip.segments()[0] != 0x2002
        }
    }
}

fn fetch(url: &Url, local_test: bool) -> Option<Box<dyn Read + Send + Sync>> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(10))
        .resolver(move |host: &str| {
            Ok(host
                .to_socket_addrs()?
                .filter(|a| public(a) || (cfg!(test) && local_test && a.ip().is_loopback()))
                .collect())
        })
        .build();
    let response = agent.request_url("GET", url).call().ok()?;
    if response.status() != 200 {
        return None;
    }
    Some(response.into_reader())
}

impl Stream {
    pub fn url(data: &[u8]) -> Option<Self> {
        if data.len() > 4096 {
            return None;
        }
        let url = Url::parse(std::str::from_utf8(data).ok()?).ok()?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.host().is_none()
        {
            return None;
        }
        if let Ok(ip) = url.host_str()?.trim_matches(['[', ']']).parse() {
            if !public(&SocketAddr::new(ip, 0)) {
                return None;
            }
        }
        Some(Self {
            input: Some(Input::Remote(url)),
            rx: None,
            cancelled: Arc::default(),
        })
    }

    pub fn mp3(data: &[u8]) -> Option<Self> {
        // Probe one packet offline. The playback worker restarts at byte zero.
        let mut audio = Audio::open(
            Cursor::new(data[..data.len().min(1024 * 1024)].to_vec()),
            true,
        )?;
        audio.next()??;
        Some(Self {
            input: Some(Input::Local(data.to_vec())),
            rx: None,
            cancelled: Arc::default(),
        })
    }

    pub fn poll(&mut self) -> State {
        if let Some(input) = self.input.take() {
            let (tx, rx) = mpsc::sync_channel(12);
            self.rx = Some(rx);
            let cancelled = self.cancelled.clone();
            let worker = std::thread::Builder::new().spawn(move || {
                let audio = match input {
                    Input::Local(bytes) => Audio::open(Cursor::new(bytes), true),
                    Input::Remote(url) => {
                        fetch(&url, cfg!(test) && url.host_str() == Some("127.0.0.1"))
                            .and_then(|r| Audio::open(Cancellable(r, cancelled), false))
                    }
                };
                let ok = audio.and_then(|mut a| a.run(&tx));
                let _ = tx.send(if ok.is_some() {
                    State::End
                } else {
                    State::Failed
                });
            });
            if worker.is_err() {
                return State::Failed;
            }
        }
        match self.rx.as_ref().unwrap().try_recv() {
            Ok(state) => state,
            Err(TryRecvError::Empty) => State::Waiting,
            Err(TryRecvError::Disconnected) => State::Failed,
        }
    }
}

struct Audio {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    id: u32,
}
impl Audio {
    fn open(input: impl Read + Send + Sync + 'static, mp3: bool) -> Option<Self> {
        let stream =
            MediaSourceStream::new(Box::new(ReadOnlySource::new(input)), Default::default());
        let reader = symphonia::default::get_probe()
            .format(
                &Hint::new(),
                stream,
                &Default::default(),
                &Default::default(),
            )
            .ok()?
            .format;
        let track = reader.default_track()?;
        if mp3 && track.codec_params.codec != CODEC_TYPE_MP3 {
            return None;
        }
        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &Default::default())
            .ok()?;
        Some(Self {
            id: track.id,
            reader,
            decoder,
        })
    }

    fn next(&mut self) -> Option<Option<Decoded>> {
        let packet = match self.reader.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                return Some(None)
            }
            _ => return None,
        };
        if packet.track_id() != self.id {
            return None;
        }
        let data = self.decoder.decode(&packet).ok()?;
        let spec = *data.spec();
        let channels = spec.channels.count();
        if !(1..=2).contains(&channels)
            || !(8000..=96000).contains(&spec.rate)
            || data.capacity() > 96000
        {
            return None;
        }
        let mut pcm = SampleBuffer::new(data.capacity() as u64, spec);
        pcm.copy_interleaved_ref(data);
        Some(Some((spec.rate, channels, pcm)))
    }

    fn run(&mut self, tx: &SyncSender<State>) -> Option<()> {
        let mut block = Box::new([0; FRAME * 2]);
        let mut pos = 0;
        let mut phase = 0i64;
        let mut prev = None;
        while let Some((rate, ch, pcm)) = self.next()? {
            // Keep fractional sample position across MP3 packet boundaries.
            for pair in pcm.samples().chunks_exact(ch) {
                let current = [pair[0], pair[ch - 1]];
                let prior = prev.replace(current).unwrap_or(current);
                while phase < 48000 {
                    for side in 0..2 {
                        block[pos] = ((i64::from(prior[side]) * (48000 - phase)
                            + i64::from(current[side]) * phase)
                            / 48000) as i16;
                        pos += 1;
                    }
                    if pos == FRAME * 2 {
                        tx.send(State::Data(block)).ok()?;
                        block = Box::new([0; FRAME * 2]);
                        pos = 0;
                    }
                    phase += i64::from(rate);
                }
                phase -= 48000;
            }
        }
        prev?;
        if pos != 0 {
            tx.send(State::Data(block)).ok()?;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener, thread, time::Instant};

    // MPEG-1 Layer III, 128 kbit/s, 44.1 kHz. Empty granules encode silence.
    fn silence() -> Vec<u8> {
        let mut frame = [0; 417];
        frame[..4].copy_from_slice(&[255, 251, 144, 0]);
        frame.repeat(32)
    }

    fn drain(stream: &mut Stream, release: Option<SyncSender<()>>) -> usize {
        let end = Instant::now() + Duration::from_secs(4);
        let mut n = 0;
        loop {
            assert!(Instant::now() < end);
            match stream.poll() {
                State::Waiting => thread::sleep(Duration::from_millis(2)),
                State::Data(samples) => {
                    if n == 0 {
                        if let Some(tx) = &release {
                            tx.send(()).unwrap();
                        }
                    }
                    assert!(samples.iter().all(|s| *s == 0));
                    n += 1;
                }
                State::End => return n,
                State::Failed => panic!("stream failed"),
            }
        }
    }

    #[test]
    fn mp3_resamples_to_48k() {
        let mut stream = Stream::mp3(&silence()).unwrap();
        assert_eq!(drain(&mut stream, None), 42);
    }

    #[test]
    fn addresses_and_schemes() {
        for url in [
            "file:///something",
            "http://localhost:80@127.0.0.1",
            "http://[::1]",
            "http://10.1.2.3",
            "http://169.254.169.254",
            "http://127.1",
            "https://user:pass@example.com",
        ] {
            assert!(Stream::url(url.as_bytes()).is_none());
        }
        assert!(Stream::url(b"https://example.com/audio.mp3").is_some());
    }

    #[test]
    fn http_plays_before_eof() {
        if std::env::var_os("DISCORD_TEST_LOOPBACK").is_none() {
            return;
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/sample", listener.local_addr().unwrap())).unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        let server = thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            assert!(client.read(&mut buf).unwrap() > 0);
            let body = silence().repeat(8);
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).unwrap();
            client.write_all(&body[..81920]).unwrap();
            rx.recv_timeout(Duration::from_secs(3)).unwrap();
            client.write_all(&body[81920..]).unwrap();
        });
        let mut stream = Stream {
            input: Some(Input::Remote(url)),
            rx: None,
            cancelled: Arc::default(),
        };
        assert_eq!(drain(&mut stream, Some(tx)), 335);
        server.join().unwrap();
    }
}
