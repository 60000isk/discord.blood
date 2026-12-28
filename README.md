# discord.blood

Build Discord bots in Blood. Alpha 8 adds MP3 playback, direct HTTP(S) audio streaming and opt-in per-speaker audio receive in the optional [voice package](voice/README.md). The core package is 100% Blood and builds without Rust. The client uses Blood’s native WebSocket and HTTPS libraries. No Node.js, npm, public web server or tunnel is required.

```blood
fn command(event: discord.Event) -> discord.Action {
    if event.custom_id() == "ping:again" {
        return .Reply(discord.Reply { content: "Pong again!", ephemeral: true })
    }
    if event.command_name() == "ping" {
        let embed = discord.Embed { title: "Pong!", description: "Connected" }
        let button = discord.Button { custom_id: "ping:again", label: "Ping again" }
        return .Reply(discord.Reply { embeds: [embed], buttons: [button] })
    }
    .Ignore
}
```

Inside your entry point, register listeners and start a session.

```blood
let client = discord.Client.new(1)
client.on(.Ready, ready)
client.on(.Resumed, ready)
client.on(.InteractionCreate, command)
client.login(token)?
```

See the [complete bot](example/main.blood) for service requirements, environment setup and an optional message listener.

## Choose a build

| Target | Requirements | Example |
| --- | --- | --- |
| Core bot, REST, commands and Stage signaling | Blood and its native toolchain | `blood build ping.main -o bot.exe` |
| Experimental voice playback and receive | Blood, Rust/Cargo and CMake for Davey and libopus | `./voice/build.ps1` on Windows |

Both packages ship from this repo. The voice demo stays muted unless you opt into playback. Run `./voice_bot.exe check clip.wav` offline, then `./voice_bot.exe play clip.wav` with your test bot configured. See the [voice quickstart](voice/README.md).

## Run the example

Use [Blood 0.0.25](https://github.com/anomalyco/blood/releases/tag/v0.0.25) and its native toolchain. Tested on Windows x64. Run from the repo root.

```sh
git clone https://github.com/60000isk/discord.blood.git
cd discord.blood
blood pkg fetch
blood check
blood test
blood build ping.main -o bot.exe
```

For macOS or Linux, change the output to `bot` and use `./bot`. Tests use native execution because the HTTP stub requires host services.

1. Create an app in the [Developer Portal](https://discord.com/developers/applications). Install it in a test server with the `bot` and `applications.commands` scopes. For channel messages grant View Channel and Send Messages.
2. Leave the Interactions Endpoint URL empty for Gateway interaction delivery. **Migrating from alpha 1?** Clearing an existing endpoint switches the app away from webhooks. Stop the old adapter and coordinate that switch before using this bot.
3. Provide `DISCORD_BOT_TOKEN` via a secret manager or the environment. Use the raw token without the Bot prefix. Never commit it. Set `DISCORD_APP_ID` and `DISCORD_GUILD_ID` to the application and test server IDs for registration.
4. Run `./bot.exe register` to create or update the guild's `/ping` command. Run `./bot.exe` to connect, then try `/ping note:hello` and click **Ping again** for a private reply. Re-register after upgrading to enable autocomplete. Try typing `he` in the note option. The menu under the reply opens a note form or runs a deferred ping.
5. Optional: enable Message Content Intent in the Portal and set `DISCORD_MESSAGES=1` before launching to try `!ping`. This opts into Guilds, Guild Messages and Message Content (33281). Default intents are Guilds only (1).

Run `./bot.exe whoami` with just the token to check the authenticated bot name. With message mode enabled, try `!react` to add a thumbs-up. Grant Read Message History and Add Reactions for that example. Stage participation is opt-in as described below.

## Add to another project

For a standalone project, use this `package.blood` with [main.blood](example/main.blood) and run `blood pkg lock`. Adjust the package name and entry for existing projects. In a workspace move the grants to `workspace.blood`. Blood requires explicit permissions for the native HTTP dependency tree.

```blood
Package {
    name: "ping"
    entry: "ping.main"
    deps: [
        Dep { name: "discord", source: .Git { url: "https://github.com/60000isk/discord.blood.git", tag: "v1.0.0-alpha.8" }, caps: [.Clock, .Fs, .Net, .Process, .Random, .Scheduler, .Stdio] }
    ]
    grants: [
        Grant { via: ["discord", "http"], caps: [.Clock, .Fs, .Net, .Process, .Random, .Scheduler] }
        Grant { via: ["discord", "http", "schedule"], caps: [.Clock] }
        Grant { via: ["discord", "http", "tls"], caps: [.Fs] }
        Grant { via: ["discord", "http", "tls.io"], caps: [.Fs, .Net] }
    ]
}
```

## Commands and components

```blood
let builder = discord.CommandBuilder.new("ping", "Check the bot")
builder.add_autocomplete("note", "Optional text for the embed", false)?
let definition = builder.build()?
```

Pass the resulting JSON to `discord.Registration.definition`. The builder accepts up to 25 unique top-level options of type `.Text`, `.Integer`, `.Boolean`, `.User`, `.Channel` or `.Role`. Add required options first. Names use lowercase ASCII letters, numbers, hyphens and underscores. `event.option("note")` returns an optional JSON value.

Use `embed.add_field(discord.Field { name: "Status", value: "Online" })` for fields. Interaction replies support up to ten embeds and one row of five buttons. Button styles 1–4 map to primary, secondary, success and danger. Use unique custom IDs. A click arrives as `.InteractionCreate` with `event.custom_id()`. Check permissions in your handler before performing privileged actions.

`reply.valid()` checks common payload limits before sending. Length checks count UTF-8 bytes conservatively. The low-level `discord.message` function only serializes. Channel `.Send` remains text-only. Use `.Rest(.Create { channel, reply })` for rich channel messages.

### Autocomplete, menus and modals

The [example handler](example/main.blood) routes all of these through `.InteractionCreate`. Check autocomplete before your normal command branch because both carry the command name.

- **Autocomplete** uses `add_autocomplete` for top-level text arguments. When `event.interaction_type() == 4`, read `event.focused()` and `event.option(name)`. Return `.Choices([discord.Choice { name: "Hello", value: "hello" }])` with up to 25 results. An empty list is valid.
- **Select menus** go in `Reply.menus`. For strings, set `custom_id` and up to 25 `discord.SelectOption { label, value }` entries. For auto-populated menus use `discord.SelectMenu.picker(.User, "owner", "Pick a user")`. The other picker types are `.Role`, `.Mentionable` and `.Channel`. Read `event.custom_id()` and `event.selected()` for selected values or IDs. Each menu takes one row. Messages allow five rows total, including any button row.
- **Modals** open from commands or components. Return `.Modal(discord.Modal { custom_id: "form", title: "Feedback", inputs: [discord.TextInput { custom_id: "note", label: "Your note" }] })`. Set `paragraph: true` for multiline input. On submission (type 5), use `event.input("note")`. Each modal supports one to five labeled text inputs.

### Deferred replies

```blood
fn finish(event: discord.Event) -> discord.Reply {
    discord.Reply { content: "Done" }
}

fn later(event: discord.Event) -> discord.Action {
    .Defer { ephemeral: true, finish }
}
```

The client posts a type 5 acknowledgement, calls `finish` only after success and edits the original response with PATCH. Visibility is fixed by the acknowledgement. Keep the initial listener short. Completion runs synchronously on the Gateway loop, so long-running work can still delay heartbeats. This release has no background worker or persistent job queue.

## Events and actions

Listeners are named Blood functions of type `fn(discord.Event) -> discord.Action`. Matching callbacks run in registration order. They can read the raw Gateway data through `event.data`. Treat interaction tokens and member information as private.

| Event | Useful fields | Action |
| --- | --- | --- |
| `.Ready` | `event.data` | `.Log("Connected")` |
| `.Resumed` | Reconnected session | `.Log("Resumed")` |
| `.InteractionCreate` | `event.command_name()` | `.Reply(discord.Reply { content: "Hi", ephemeral: true })` |
| `.MessageCreate` | `event.text("content")` | `.Send("Hi")` |

All listeners can return `.Ignore` or `.Log(text)`. Only the first interaction reply is sent. Message events from bots are filtered. Replies and sends disable automatic mentions. Text helpers return an empty string for missing fields.

## Native REST operations

Use a single `discord.Rest` per caller to retain cooldowns. The [example entry point](example/main.blood) shows the required services. `execute` returns a JSON value, including JSON null for empty responses. A non-success status raises `discord.Error.Status(code)`. The client validates IDs, chooses the route and HTTP method, and adds the bot authorization header.

```blood
let rest = discord.Rest {}
let me = rest.execute(token, .Me)?
let recent = rest.execute(token, .Messages { channel: channel_id, limit: 10 })?
```

To run an operation inside a listener, return `.Rest(operation)`. This shares the client's limiter and discards the response body. It does not acknowledge an interaction. Use a separate reply listener for interactions, and register that listener first.

```blood
fn react(event: discord.Event) -> discord.Action {
    if event.text("content") == "!react" {
        return .Rest(.React {
            channel: event.text("channel_id"),
            id: event.text("id"),
            emoji: "👍",
        })
    }
    .Ignore
}
```

See [the operation definitions](operations.blood) for every argument and [request tests](operations_tests.blood) for examples.

| Area | Operations |
| --- | --- |
| Lookups | Me, User, Guild, Channels, Channel, Roles, Member, Messages, Message |
| Messages | Create, Edit, Delete |
| Reactions | React, Unreact, RemoveReaction, ClearReactions |
| Moderation | Kick, Ban, Unban, Timeout, ClearTimeout |
| Roles and channel overrides | AddRole, RemoveRole, SetPermissions, ClearPermissions |
| Member voice controls | MoveMember, Mute, Deafen |

Create and Edit accept `discord.Reply` with automatic mentions disabled. Channel messages cannot be ephemeral. Pass raw Unicode or `name:id` for emoji. Ban accepts `prune_seconds` from 0 to 604800. A timeout lasts 1 second to 28 days. MoveMember with `channel: .None` disconnects the member. All changes affect real Discord resources when executed with credentials. The example enables no moderation commands.

### Permissions

For guild interactions, check both `event.member_can(.BanMembers)` and `event.app_can(.BanMembers)` before authorizing a ban. Missing permission fields fail closed. The framework does not automatically authorize commands on behalf of their callers. Check role hierarchy, target and server policy separately. Discord enforces its own permissions.

Use `discord.has_permission(bits, permission)` for a mask, or `discord.channel_permissions(base, everyone, roles, member)` to apply channel overrides to combined guild role bits. Supply only applicable role overrides. Administrator bypasses overrides. These helpers cover bit masks, not ownership, hierarchy, timeouts or implicit channel restrictions. SetPermissions replaces a target's override with decimal allow and deny masks. See [Discord permissions](https://docs.discord.com/developers/topics/permissions).

### Gateway events and Stage connections

The client emits `.MessageUpdate`, `.MessageDelete`, `.ReactionAdd`, `.ReactionRemove` and `.VoiceStateUpdate` in addition to the events above. Use the Guild Messages (512), Guild Message Reactions (1024) and Guild Voice States (128) intent bits as appropriate. Update payloads may be partial.

**Experimental Stage support only.** Set `DISCORD_GUILD_ID` and `DISCORD_STAGE_ID` before launching the example. Use a test Stage channel and grant View Channel and Connect. Leave the Stage variable unset to disable the feature.

```blood
client.join_stage(discord.StageTarget { guild: guild_id, channel: stage_id })?
```

This enables the voice state intent and requests a join on READY. Alternatively, with that intent enabled, return `.JoinStage { guild, channel }` or `.LeaveStage` from a regular event listener. The client checks the channel type, waits for both Gateway voice events, opens the voice WebSocket, performs IPv4 UDP discovery and negotiates a session. It emits `.StageConnected` upon receiving the session description and `.StageDisconnected` on teardown, including failed joins. One Stage per login. Voice sessions do not automatically resume.

The Stage example stays muted and deafened. No audio is sent, recorded or decoded in Stage mode. Regular voice connections use the [optional Davey adapter](voice/README.md). Stage packet tests and a Windows loopback UDP check passed. A live Stage join has not been verified.

## Gateway caches

Use `client.on_cached(.InteractionCreate, command)` with a handler that accepts a second parameter, `cache: discord.Cache`. Existing `client.on` listeners work unchanged. Lookups return optional records populated before listener dispatch.

| Lookup | Available fields |
| --- | --- |
| `cache.guild(id)` | id, name |
| `cache.channel(id)` | id, guild_id, name |
| `cache.member(guild_id, user_id)` | id, guild_id, username, nick |

Caches keep observed records only. Missing entries do not trigger REST requests. Enable the Guild Members intent in the Developer Portal and add its bit (2) to your intents for member lifecycle events. Without it, only members seen in available payloads can be cached. Do not rely on these records for authorization.

The client handles guild snapshots, channel and thread changes, member chunks, updates and removals. Guild deletion or unavailability purges associated records. RESUMED preserves the caches and a new READY clears them. Each login holds at most 2,500 guilds, 10,000 channels and 50,000 members. At capacity, existing records update and new IDs are skipped until space is available.

## Recovery and rate limits

- The client saves the session ID, resume URL and sequence in memory. Recoverable closes, missed acknowledgements and network errors trigger up to eight reconnect attempts with exponential backoff and jitter. READY or RESUMED resets the counter. An expired session starts fresh. Invalid credentials and fatal intent or configuration errors stop login.
- One login tracks a global cooldown plus separate cooldowns for bot REST requests and interaction callbacks. Bot-authenticated sends are spaced at least 21 ms apart. The client reads rate-limit reset headers and retries HTTP 429 up to twice when Discord supplies a delay that fits the 2.5-second request budget.
- Long waits fail the current action and preserve its cooldown. Requests run synchronously. There is no durable queue, per-channel bucket isolation, cross-process coordination, or sharding. Keep handlers short.

The [Blood toolchain and TLS library](https://github.com/anomalyco/blood/blob/dev/.github/SECURITY.md) are pre-alpha and unaudited. Use a dedicated test bot. Live Gateway Hello verified on Windows. Authenticated operations tested with fixtures and HTTP stubs only.

[Discord Gateway](https://docs.discord.com/developers/events/gateway) · [Interaction responses](https://docs.discord.com/developers/interactions/receiving-and-responding) · [MIT](LICENSE)
