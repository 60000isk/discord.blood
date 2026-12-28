# discord.blood voice

Experimental Discord voice connections for Blood 0.0.25. This optional workspace package uses [Davey 0.2.1](https://docs.rs/davey/0.2.1/davey/), a Rust implementation of [Discord DAVE](https://daveprotocol.com/). The core Discord package has no dependency on this package or Rust.

**Alpha 8** adds local MP3 playback, streaming from direct audio URLs and opt-in audio receive. One regular guild voice connection per login supports playback, listening or both. The optional driver uses Symphonia, libopus and Davey. Live Discord calls remain unverified. Use a dedicated test bot.

## Windows x64 quickstart

From the repo root, install Blood's Windows build tools, a current stable Rust MSVC toolchain and CMake on PATH (tested with 3.31.8). Then run

```powershell
blood pkg fetch
./voice/build.ps1
```

The script tests and builds the locked Rust dependencies, links the Blood example and runs `./voice_bot.exe check` without credentials. Keep `discord_blood_dave.dll` beside the executable. Rebuild both together when upgrading. There is no Node.js or Python dependency.

Check your files offline before connecting. The check validates WAV headers, probes the first MP3 packet and checks URL syntax offline. It never fetches the URL or joins Discord.

```powershell
./voice_bot.exe check first.wav second.mp3
```

To try a live join, set `DISCORD_BOT_TOKEN`, `DISCORD_GUILD_ID` and `DISCORD_VOICE_ID` in your environment. Use a regular guild voice channel (type 2). Grant View Channel, Connect and Speak. Join the channel from a test account so Davey can establish a shared encryption key. Start a queue with the command below. Running without a playlist or `DISCORD_AUDIO_FILE` keeps the bot muted. Do not commit or log tokens. Stage channels use the separate core example.

```powershell
./voice_bot.exe play first.wav second.mp3 "https://example.org/audio.mp3"
```

The alternative `DISCORD_AUDIO_FILE` environment variable accepts one local path. Use files you have permission to play. Replace the example URL with a trusted direct link. Queue up to 32 sources with at most 64 MiB of local files combined. Local WAV files must be 48 kHz signed 16-bit PCM, mono or stereo. MP3 decoding supports mono and stereo, with linear resampling to 48 kHz.

### Streaming

Use `player.enqueue_url(url)?` for a direct HTTP or HTTPS MP3 or PCM WAV response. Prefer HTTPS. A worker opens the URL only when playback reaches it and buffers up to 12 decoded 20 ms blocks alongside decoder and network buffers. A failed connection or decoder error emits `.AudioError` and skips that source. Stopping or skipping drops buffered data. A pending read may take up to the 10-second read timeout to exit.

Use trusted URLs only. Never pass arbitrary chat input to the player. The driver filters local and private addresses and rejects embedded credentials and redirects. It expects HTTP 200 and does not extract media from webpages, playlists or HLS.

### Receiving audio

Tell participants and obtain consent before enabling receive. The default and `play` modes stay deafened. Run one of these commands to listen while muted or to listen during playback.

```powershell
./voice_bot.exe listen
./voice_bot.exe duplex first.mp3
```

The demo logs the speaker ID and byte count for each received frame. It never writes audio to disk. To handle frames in your own bot, register a callback before login or player connection.

```blood
client.receive_audio = true
client.on(.AudioReceived, on_audio)
```

```blood
fn on_audio(event: discord.Event) -> discord.Action {
    let user = event.text("user_id")
    let size = event.audio.len()
    .Log("Received $size PCM bytes from $user")
}
```

Each event contains `guild_id`, `channel_id`, `user_id` and a separate `event.audio` vector of interleaved 48 kHz signed 16-bit little-endian stereo PCM. Frame lengths vary. Keep callbacks short. The driver authenticates the transport, decrypts with Davey and decodes Opus separately for each speaker. It drops unknown, late and duplicate packets. There is no jitter buffer, packet loss repair, mixing or Stage audio.

On Linux and macOS, `sh voice/build.sh` is provided for testing and has not been verified. For later runs use `LD_LIBRARY_PATH="$PWD/voice/lib" ./voice_bot` on Linux or `DYLD_LIBRARY_PATH="$PWD/voice/lib" ./voice_bot` on macOS.

## Develop a voice bot

Start with [demo.blood](demo.blood) in this workspace. The following runs in a Blood entry point with the host services shown in the demo.

```blood
let client = discord.Client.new(1)
client.join_voice(discord.VoiceTarget { guild, channel })?
client.on(.VoiceConnected, status)
client.on(.DaveReady, status)
client.on(.VoiceDisconnected, status)
provide { Native } { login(client, token)? }
```

`join_voice` enables the voice state intent. The initial request runs on READY. A regular listener can also return `.JoinVoice { guild, channel }` with intent 128 enabled or `.LeaveVoice`. Use the voice login wrapper to supply Davey. The core login refuses a configured regular voice target. A Stage and a regular connection cannot coexist. Rejoining after a Gateway resume is manual.

For a separate application in this workspace, depend on both `discord` and `voice`, allow FFI on the voice dependency, and write `provide { voice.Native } { voice.login(client, token)? }`. The Rust bridge is built from source separately. A Git dependency alone does not run Cargo.

## Audio player

In the voice workspace, start with the client and listeners above. Replace the login call with the following block. File reading requires `std.sys.Fs`.

```blood
let player = AudioPlayer.new()
let first = std.sys.Fs.read("first.wav")?
let second = std.sys.Fs.read("second.mp3")?
player.play(move first)?
player.enqueue(move second)?
player.set_volume(75)?
provide { Native } {
    player.validate()?
    player.connect(client, token)?
}
```

`play` replaces the queue. `enqueue` appends to it. Set initial state with `pause()`, `resume()`, `stop()` or `set_volume(0..100)`. Connecting consumes the player. Queue loading is static for this release. A new voice session reloads the initial queue.

During playback, return a control from a trusted Gateway listener. For example, `return .Audio(.Pause)`. Other controls are `.Audio(.Resume)`, `.Audio(.Skip)`, `.Audio(.Stop)` and `.Audio(.Volume(50))`. Stop clears the queue. These actions do not acknowledge interactions. Check caller permissions before allowing remote commands. The demo does not expose chat controls.

Register `.AudioPlaying`, `.AudioPaused` and `.AudioIdle` with `client.on`. They describe transmission changes, so pauses and stops take effect after the five closing silence frames. The synchronous loop targets 20 ms per frame. Heavy REST calls or handlers may cause gaps. The player waits for DAVE readiness and sends no microphone input.

## Events and verification

- `.VoiceConnected` signals transport negotiation and key package submission. Other participants may not have joined yet.
- `.DaveReady` signals that Davey reports encryption is available after an MLS transition.
- `.VoiceDisconnected` signals teardown, which can include a failed join.

The bridge uses per-thread session handles. Keep calls on the synchronous voice loop. The Blood client negotiates DAVE version 1 for regular voice and rejects an unencrypted session description. It processes peer announcements, external senders, proposals, commits, welcomes, epoch resets and transition acknowledgements. It does not implement participant identity verification or persistent voice resumption.

Native tests cover packet framing and failure handling. The Rust interoperability test uses an OpenMLS test sender and two Davey peers to exchange synthetic PCM encoded with libopus. It checks RTP sequencing, authenticated transport, DAVE decryption and Opus decoding. Set `DISCORD_TEST_LOOPBACK=1` before running the voice build to include localhost UDP and progressive HTTP streaming tests. The executable check exercises Blood-to-Rust key package creation. These tests do not validate a live Discord call. Blood's TLS implementation remains pre-alpha and unaudited.
