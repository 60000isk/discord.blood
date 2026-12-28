# discord.blood voice

Experimental Discord voice connections for Blood 0.0.25. This optional workspace package uses [Davey 0.2.1](https://docs.rs/davey/0.2.1/davey/), a Rust implementation of [Discord DAVE](https://daveprotocol.com/). The core Discord package has no dependency on this package or Rust.

**Scope** — One muted, deafened voice connection per login. The bot negotiates the voice transport and DAVE group state. It does not send, play, record or decode audio. A real Discord voice join has not been verified. Use a dedicated test bot.

## Windows x64 quickstart

From the repo root, install Blood's Windows build tools and a current stable Rust MSVC toolchain. Then run

```powershell
blood pkg fetch
./voice/build.ps1
```

The script tests and builds the locked Rust dependencies, links the Blood example and runs `./voice_bot.exe check` without credentials. Keep `discord_blood_dave.dll` beside the executable. Rebuild both together when upgrading. There is no Node.js or Python dependency.

To try a live join, set `DISCORD_BOT_TOKEN`, `DISCORD_GUILD_ID` and `DISCORD_VOICE_ID` in your environment. Use a regular guild voice channel (type 2). Grant the bot View Channel and Connect. Run `./voice_bot.exe`. Do not commit or log tokens. Stage channels use the separate core example.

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

## Events and verification

- `.VoiceConnected` signals transport negotiation and key package submission. Other participants may not have joined yet.
- `.DaveReady` signals that Davey reports encryption is available after an MLS transition.
- `.VoiceDisconnected` signals teardown, which can include a failed join.

The bridge uses per-thread session handles. Keep calls on the synchronous voice loop. The Blood client negotiates DAVE version 1 for regular voice and rejects an unencrypted session description. It processes peer announcements, external senders, proposals, commits, welcomes, epoch resets and transition acknowledgements. It does not implement participant identity verification or persistent voice resumption.

Native tests cover packet framing and failure handling. The Rust interoperability test uses an OpenMLS test sender and two Davey peers to exchange a synthetic frame locally. The executable check exercises Blood-to-Rust key package creation. These tests do not validate a live Discord call. Blood's TLS implementation remains pre-alpha and unaudited.
