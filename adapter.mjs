import { createServer } from 'node:http'
import { createPublicKey, verify } from 'node:crypto'
import { execFile } from 'node:child_process'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const executable = resolve(process.env.BLOOD_BOT || (process.platform === 'win32' ? 'bot.exe' : 'bot'))

// Empty stdin requests the command definition. Otherwise pass exactly one interaction.
export function runBot(body) {
  return new Promise((accept, reject) => {
    const child = execFile(executable, {
      windowsHide: true, timeout: 2000, maxBuffer: 65536,
      env: { SystemRoot: process.env.SystemRoot, PATH: process.env.PATH }
    }, (err, stdout) => {
      if (err) return reject(err)
      try { accept(JSON.parse(stdout)) } catch (error) { reject(error) }
    })
    child.stdin.on('error', reject)
    child.stdin.end(body)
  })
}

export function server(publicKey, handle = runBot) {
  if (!/^[a-f0-9]{64}$/i.test(publicKey ?? '')) throw Error('Set DISCORD_PUBLIC_KEY to the application public key')
  const key = createPublicKey({
    key: { kty: 'OKP', crv: 'Ed25519', x: Buffer.from(publicKey, 'hex').toString('base64url') },
    format: 'jwk'
  })
  let active = 0
  return createServer({ requestTimeout: 10000 }, async (req, res) => {
    const finish = (status, value) => {
      res.writeHead(status, { 'Content-Type': 'application/json' })
      res.end(JSON.stringify(value))
    }
    if (req.method !== 'POST' || req.url !== '/interactions') return finish(404)
    const stamp = req.headers['x-signature-timestamp']
    const sig = req.headers['x-signature-ed25519']
    if (!/^\d{1,12}$/.test(stamp ?? '') || !/^[a-f0-9]{128}$/i.test(sig ?? '')) return finish(401)
    try {
      const chunks = []
      let length = 0
      for await (const chunk of req) {
        length += chunk.length
        if (length > 262144) return finish(413)
        chunks.push(chunk)
      }
      const body = Buffer.concat(chunks)
      if (Math.abs(Date.now()/1000 - Number(stamp)) > 300 ||
          !verify(null, Buffer.concat([Buffer.from(stamp), body]), key, Buffer.from(sig, 'hex'))) return finish(401)
      if (!body.length) return finish(400)
      if (active >= 8) return finish(503)
      active++
      try {
        const reply = await handle(body)
        return reply === null ? finish(400) : finish(200, reply)
      } finally { active-- }
    } catch {
      console.error('Interaction failed. Check the bot executable and response format.')
      finish(500)
    }
  })
}

export async function register(app, guild, token, request = fetch) {
  if (![app, guild].every(id => /^\d{1,20}$/.test(id ?? '')) || !token)
    throw Error('Set DISCORD_APP_ID, DISCORD_GUILD_ID and DISCORD_BOT_TOKEN')
  const definition = await runBot('')
  const url = 'https://discord.com/api/v10/applications/' + app + '/guilds/' + guild + '/commands'
  const response = await request(url, {
    method: 'POST', redirect: 'error', signal: AbortSignal.timeout(10000),
    headers: { Authorization: 'Bot ' + token, 'Content-Type': 'application/json' },
    body: JSON.stringify(definition)
  })
  if (!response.ok) throw Error('Discord registration returned HTTP ' + response.status)
  console.log('Registered /' + definition.name)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const env = process.env
  if (process.argv[2] === 'register') {
    await register(env.DISCORD_APP_ID, env.DISCORD_GUILD_ID, env.DISCORD_BOT_TOKEN)
  } else {
    await runBot('')
    const port = Number(env.PORT || 3000)
    server(env.DISCORD_PUBLIC_KEY).listen(port, '127.0.0.1', () =>
      console.log('Listening on http://127.0.0.1:' + port + '/interactions'))
  }
}
