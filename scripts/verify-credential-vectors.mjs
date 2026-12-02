import assert from 'node:assert/strict';
import { createDecipheriv, createHash, createCipheriv } from 'node:crypto';
import { readFileSync } from 'node:fs';

const fixture = JSON.parse(readFileSync(new URL('../tests/fixtures/credential-envelope-v1.json', import.meta.url), 'utf8'));
const decode = (value) => Buffer.from(value, 'base64url');
const hex = (value) => createHash('sha256').update(value).digest('hex');
const payload = Buffer.from(fixture.payload_json, 'utf8');
const dek = decode(fixture.dek);
const nonce = decode(fixture.payload_nonce);
const ciphertext = decode(fixture.ciphertext);

assert.equal(fixture.schema_version, 1);
assert.equal(fixture.product, 'kirzner');
assert.equal(dek.length, 32);
assert.equal(nonce.length, 12);
assert.equal(decode(fixture.kek).length, 32);
assert.equal(fixture.kek_id, hex(decode(fixture.kek)));
assert.equal(ciphertext.length, payload.length + 16);

function seal(key, iv, aad, plaintext) {
  const cipher = createCipheriv('aes-256-gcm', key, iv);
  cipher.setAAD(Buffer.from(aad, 'utf8'));
  return Buffer.concat([cipher.update(plaintext), cipher.final(), cipher.getAuthTag()]);
}

function open(key, iv, aad, sealed) {
  assert.equal(key.length, 32);
  assert.equal(iv.length, 12);
  assert.ok(sealed.length >= 16);
  const decipher = createDecipheriv('aes-256-gcm', key, iv);
  decipher.setAAD(Buffer.from(aad, 'utf8'));
  decipher.setAuthTag(sealed.subarray(-16));
  return Buffer.concat([decipher.update(sealed.subarray(0, -16)), decipher.final()]);
}

for (const wrap of [fixture, fixture.rewrap]) {
  const kek = decode(wrap.kek);
  const wrapNonce = decode(wrap.dek_nonce);
  const wrappedDek = decode(wrap.wrapped_dek);
  assert.equal(kek.length, 32);
  assert.equal(wrapNonce.length, 12);
  assert.equal(wrap.kek_id, hex(kek));
  assert.equal(wrap.wrapped_dek, seal(kek, wrapNonce, wrap.wrap_aad, dek).toString('base64url'));
  assert.deepEqual(open(kek, wrapNonce, wrap.wrap_aad, wrappedDek), dek);
  assert.deepEqual(open(dek, nonce, fixture.payload_aad, ciphertext), payload);
  assert.throws(() => open(kek, wrapNonce, wrap.wrap_aad.replace('|wrap|', '|payload|'), wrappedDek));
  assert.throws(() => open(kek, wrapNonce, wrap.wrap_aad, wrappedDek.subarray(0, -1)));
}

assert.equal(fixture.ciphertext, seal(dek, nonce, fixture.payload_aad, payload).toString('base64url'));
assert.ok(fixture.tamper_cases.includes('wrong_aad'));
assert.ok(fixture.tamper_cases.includes('modified_ciphertext'));
assert.ok(fixture.tamper_cases.includes('wrong_key'));
assert.throws(() => open(dek, nonce, fixture.payload_aad.replace('|kirzner|', '|other|'), ciphertext));
const modified = Buffer.from(ciphertext);
modified[modified.length - 1] ^= 1;
assert.throws(() => open(dek, nonce, fixture.payload_aad, modified));
assert.throws(() => open(Buffer.alloc(32), nonce, fixture.payload_aad, ciphertext));

console.log('credential envelope vectors verified: deterministic wraps, payload, rewrap, and tamper rejection');
