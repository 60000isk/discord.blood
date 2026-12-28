# discord.blood

Build Discord slash commands in [Blood](https://blood-lang.org/). The first alpha ships a working `/ping` handler, JSON responses with mentions disabled, and an optional Node.js adapter for signed HTTP requests and guild registration.

```blood
fn route(cmd: discord.Command) -> discord.Reply {
    if cmd.name == "ping" {
        return discord.Reply { content: "Pong!" }
    }
    discord.Reply { content: "Unknown command", ephemeral: true }
}
```

## Install the Blood library

From an existing Blood project, run

```sh
blood pkg add github:loserxxxxx/discord.blood@v1.0.0-alpha.1 --name discord
```

The library itself has no third-party dependencies. See [the example](example/main.blood) for an entry point and [the tests](interaction_tests.blood) for payloads.

## Try the bot locally

Use Blood 0.0.25 with its native build tools and Node.js 24. No npm install or Discord credentials are needed for the tests.

```sh
git clone https://github.com/loserxxxxx/discord.blood.git
cd discord.blood
blood check
blood test --engine vm
blood build ping.main -o bot.exe
node --test adapter.test.mjs
```

On macOS and Linux, use `-o bot` instead of `-o bot.exe`. The adapter looks for the executable in the working directory or at `BLOOD_BOT`. The tests sign local requests with a temporary key and mock the Discord registration API.

## Connect a test server

1. Create an application in the [Discord Developer Portal](https://discord.com/developers/applications) and install it in your test server with the applications.commands scope.
2. Set `DISCORD_PUBLIC_KEY` to the application's public key. Run `node adapter.mjs`. The adapter listens on `127.0.0.1:3000` by default. Set `PORT` to change it.
3. Forward a public HTTPS endpoint to the local adapter with a reverse proxy or tunnel. Preserve the original body and signature headers. Set the application's Interactions Endpoint URL to the public URL ending in `/interactions`. Discord verifies the endpoint with a signed PING.
4. In a separate shell, set `DISCORD_APP_ID`, `DISCORD_GUILD_ID` (server ID), and `DISCORD_BOT_TOKEN` via your environment or secret manager. Run `node adapter.mjs register` once. This creates or updates the guild's chat command named `ping`. Keep the token out of source control and the serving process.
5. Try `/ping` in that server. Expect **Pong!** Edit [example/main.blood](example/main.blood) and rebuild to change the reply.

## API and limits

- `discord.dispatch(body, route)?` accepts authenticated JSON. It returns a PONG for endpoint verification, routes chat commands by name, and returns `.None` for unsupported interaction types. Invalid payloads can raise `std.json.Bad`. Your own HTTP server must [verify signatures](https://docs.discord.com/developers/interactions/overview) before calling dispatch.
- `discord.message(reply)` serializes a text response. Set `ephemeral: true` to show it only to the caller.
- `discord.slash_command(name, description)` builds a [command definition](https://docs.discord.com/developers/interactions/application-commands). Empty stdin asks the example executable for this definition.
- The example adapter starts a process for each verified request, with a two-second timeout and up to eight simultaneous handlers. It targets small test bots. The timestamp check limits replay to five minutes. Use idempotency checks before adding side effects.
- This alpha handles immediate responses to simple slash commands. Options, Gateway events, deferred replies, and general REST rate-limit handling remain open work. Tested locally on Windows, pending live Discord validation.

[MIT license](LICENSE)
