import { test } from 'node:test'
import assert from 'node:assert/strict'
import { generateKeyPairSync, sign } from 'node:crypto'
import { once } from 'node:events'
import { server, register } from './adapter.mjs'

test('signed requests through the native Blood executable', async t => {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const x = publicKey.export({ format: 'jwk' }).x
  const app = server(Buffer.from(x, 'base64url').toString('hex'))
  app.listen(0, '127.0.0.1')
  await once(app, 'listening')
  t.after(() => app.close())
  const url = 'http://127.0.0.1:' + app.address().port + '/interactions'
  function send(body, original = body, age = 0) {
    const stamp = String(Math.floor(Date.now()/1000) - age)
    const signature = sign(null, Buffer.from(stamp + original), privateKey)
    return fetch(url, { method: 'POST', body, headers: {
      'x-signature-timestamp': stamp, 'x-signature-ed25519': signature.toString('hex')
    } })
  }
  const ping = '{ "type": 1 }'
  assert.equal((await fetch(url, { method: 'POST', body: ping })).status, 401)
  assert.equal((await send(ping, ping + ' ')).status, 401)
  assert.equal((await send(ping, ping, 600)).status, 401)
  assert.deepEqual(await (await send(ping)).json(), { type: 1 })
  const body = JSON.stringify({ type: 2, data: { name: 'ping', type: 1 }, locale: 'en-US' })
  assert.deepEqual(await (await send(body)).json(), {
    type: 4, data: { content: 'Pong!', flags: 0, allowed_mentions: { parse: [] } }
  })
  assert.equal((await send('{"type":3}')).status, 400)
})

test('registers one guild command without replacing other commands', async () => {
  await register('123', '456', 'fake', async (url, init) => {
    assert.equal(url, 'https://discord.com/api/v10/applications/123/guilds/456/commands')
    assert.equal(init.method, 'POST')
    assert.equal(init.headers.Authorization, 'Bot fake')
    assert.deepEqual(JSON.parse(init.body), { name: 'ping', description: 'Check the bot', type: 1 })
    return { ok: true }
  })
})
