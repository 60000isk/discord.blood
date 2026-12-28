# discord.blood

Build Discord bots in Blood. Alpha 2 connects to the Discord Gateway over TLS and sends replies over HTTPS. No Node.js, npm, public web server or tunnel is required.

```blood
fn command(event: discord.Event) -> discord.Action {
    if event.command_name() == "ping" {
        return .Reply(discord.Reply { content: "Pong!" })
    }
    .Ignore
}
```

Inside your entry point, register listeners and start a session.

```blood
let client = discord.Client.new(1)
client.on(.Ready, ready)
client.on(.InteractionCreate, command)
client.login(token)?
```

See the [complete bot](example/main.blood) for service requirements, environment setup and an optional message listener.

## Run the example

Use [Blood 0.0.25](https://github.com/anomalyco/blood/releases/tag/v0.0.25) and its native toolchain. Tested on Windows x64. Run from the repo root.

```sh
git clone https://github.com/loserxxxxx/discord.blood.git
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
4. Run `./bot.exe register` to create or update the guild's `/ping` command. Run `./bot.exe` to connect, then try `/ping`.
5. Optional: enable Message Content Intent in the Portal and set `DISCORD_MESSAGES=1` before launching to try `!ping`. This opts into Guilds, Guild Messages and Message Content (33281). Default intents are Guilds only (1).

## Add to another project

For a standalone project, use this `package.blood` with [main.blood](example/main.blood) and run `blood pkg lock`. Adjust the package name and entry for existing projects. In a workspace move the grants to `workspace.blood`. Blood requires explicit permissions for the native HTTP dependency tree.

```blood
Package {
    name: "ping"
    entry: "ping.main"
    deps: [
        Dep { name: "discord", source: .Git { url: "https://github.com/loserxxxxx/discord.blood.git", tag: "v1.0.0-alpha.2" }, caps: [.Clock, .Fs, .Net, .Process, .Random, .Scheduler, .Stdio] }
    ]
    grants: [
        Grant { via: ["discord", "http"], caps: [.Clock, .Fs, .Net, .Process, .Random, .Scheduler] }
        Grant { via: ["discord", "http", "schedule"], caps: [.Clock] }
        Grant { via: ["discord", "http", "tls"], caps: [.Fs] }
        Grant { via: ["discord", "http", "tls.io"], caps: [.Fs, .Net] }
    ]
}
```

## Events and actions

Listeners are named Blood functions of type `fn(discord.Event) -> discord.Action`. Matching callbacks run in registration order. They can read the raw Gateway data through `event.data`. Treat interaction tokens and member information as private.

| Event | Useful fields | Action |
| --- | --- | --- |
| `.Ready` | `event.data` | `.Log("Connected")` |
| `.InteractionCreate` | `event.command_name()` | `.Reply(discord.Reply { content: "Hi", ephemeral: true })` |
| `.MessageCreate` | `event.text("content")` | `.Send("Hi")` |

All listeners can return `.Ignore` or `.Log(text)`. Only the first interaction reply is sent. Message events from bots are filtered. Replies and sends disable automatic mentions. Text helpers return an empty string for missing fields.

## Alpha limits

One blocking session per login. The client identifies, schedules heartbeats, tracks sequence numbers and checks acknowledgements. A disconnect, invalid session or missed acknowledgement ends the session. Automatic resume, retries, rate-limit queues, sharding and deferred interaction responses are pending. REST actions run synchronously. Use small test servers and keep handlers short.

The [Blood toolchain and TLS library](https://github.com/anomalyco/blood/blob/dev/.github/SECURITY.md) are pre-alpha and unaudited. Use a dedicated test bot. Live Gateway Hello verified on Windows. Authenticated operations tested with fixtures and HTTP stubs only.

[Discord Gateway](https://docs.discord.com/developers/events/gateway) · [Interaction responses](https://docs.discord.com/developers/interactions/receiving-and-responding) · [MIT](LICENSE)
