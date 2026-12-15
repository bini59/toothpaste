import crypto from "node:crypto";
import fs from "node:fs";

function b64urlJson(obj) {
  return Buffer.from(JSON.stringify(obj), "utf8").toString("base64url");
}

function decodeKeyBytes(raw, expectedLen, label) {
  if (typeof raw !== "string" || !raw) {
    throw new Error(`${label} is required`);
  }
  const buf = Buffer.from(raw, "base64url");
  if (buf.length !== expectedLen) {
    throw new Error(`${label} must be ${expectedLen} bytes, got ${buf.length}`);
  }
  return buf;
}

function buildEcJwk(publicKeyB64, privateKeyB64) {
  const pub = decodeKeyBytes(publicKeyB64, 65, "public_key");
  if (pub[0] !== 0x04) {
    throw new Error("public_key must be uncompressed P-256 point (0x04 prefix)");
  }
  const jwk = {
    kty: "EC",
    crv: "P-256",
    x: pub.subarray(1, 33).toString("base64url"),
    y: pub.subarray(33, 65).toString("base64url"),
  };
  if (privateKeyB64 !== undefined && privateKeyB64 !== null) {
    const priv = decodeKeyBytes(privateKeyB64, 32, "private_key");
    jwk.d = priv.toString("base64url");
  }
  return jwk;
}

function generateVapid() {
  const { privateKey } = crypto.generateKeyPairSync("ec", { namedCurve: "prime256v1" });
  const jwk = privateKey.export({ format: "jwk" });
  const x = decodeKeyBytes(jwk.x, 32, "jwk.x");
  const y = decodeKeyBytes(jwk.y, 32, "jwk.y");
  const d = decodeKeyBytes(jwk.d, 32, "jwk.d");
  const publicKey = Buffer.concat([Buffer.from([0x04]), x, y]).toString("base64url");
  const privKey = d.toString("base64url");
  return { public_key: publicKey, private_key: privKey };
}

function signVapid(input) {
  const endpoint = String(input?.endpoint || "");
  const subject = String(input?.subject || "");
  if (!endpoint) throw new Error("endpoint is required");
  if (!subject) throw new Error("subject is required");
  const aud = new URL(endpoint).origin;
  const exp = Number.isInteger(input.exp) ? input.exp : Math.floor(Date.now() / 1000) + 12 * 3600;
  const jwk = buildEcJwk(input.public_key, input.private_key);
  const privKeyObj = crypto.createPrivateKey({ key: jwk, format: "jwk" });
  const header = b64urlJson({ typ: "JWT", alg: "ES256" });
  const claims = b64urlJson({ aud, exp, sub: subject });
  const signingInput = `${header}.${claims}`;
  const sig = crypto.sign("sha256", Buffer.from(signingInput, "utf8"), {
    key: privKeyObj,
    dsaEncoding: "ieee-p1363",
  });
  if (sig.length !== 64) {
    throw new Error(`unexpected ES256 signature length: ${sig.length}`);
  }
  const jwt = `${signingInput}.${sig.toString("base64url")}`;
  return {
    jwt,
    authorization: `vapid t=${jwt}, k=${input.public_key}`,
    aud,
    exp,
  };
}

function verifyVapid(input) {
  const jwt = String(input?.jwt || "");
  const parts = jwt.split(".");
  if (parts.length !== 3) {
    throw new Error("invalid JWT format");
  }
  const [headerB64, claimsB64, sigB64] = parts;
  const jwk = buildEcJwk(input.public_key);
  const pubKeyObj = crypto.createPublicKey({ key: jwk, format: "jwk" });
  const sig = Buffer.from(sigB64, "base64url");
  const valid =
    sig.length === 64 &&
    crypto.verify(
      "sha256",
      Buffer.from(`${headerB64}.${claimsB64}`, "utf8"),
      { key: pubKeyObj, dsaEncoding: "ieee-p1363" },
      sig,
    );
  let header = null;
  let claims = null;
  try {
    header = JSON.parse(Buffer.from(headerB64, "base64url").toString("utf8"));
    claims = JSON.parse(Buffer.from(claimsB64, "base64url").toString("utf8"));
  } catch {
    return { valid: false, header: null, claims: null };
  }
  return { valid, header, claims };
}

function encryptPayload(input) {
  const payload = String(input?.payload ?? "");
  const uaPublic = decodeKeyBytes(input?.p256dh, 65, "p256dh");
  if (uaPublic[0] !== 0x04) {
    throw new Error("p256dh must be uncompressed P-256 point (0x04 prefix)");
  }
  const authSecret = decodeKeyBytes(input?.auth, 16, "auth");

  const ecdh = crypto.createECDH("prime256v1");
  if (input?.as_private_key) {
    ecdh.setPrivateKey(decodeKeyBytes(input.as_private_key, 32, "as_private_key"));
  } else {
    ecdh.generateKeys();
  }
  const asPublic = ecdh.getPublicKey(null, "uncompressed");
  const sharedSecret = ecdh.computeSecret(uaPublic);
  const salt = input?.salt ? decodeKeyBytes(input.salt, 16, "salt") : crypto.randomBytes(16);

  // RFC 8291 §3.3 & §3.4 (aes128gcm)
  const keyInfo = Buffer.concat([Buffer.from("WebPush: info\x00", "ascii"), uaPublic, asPublic]);
  const ikm = Buffer.from(crypto.hkdfSync("sha256", sharedSecret, authSecret, keyInfo, 32));
  const cek = Buffer.from(
    crypto.hkdfSync("sha256", ikm, salt, Buffer.from("Content-Encoding: aes128gcm\x00", "ascii"), 16),
  );
  const nonce = Buffer.from(
    crypto.hkdfSync("sha256", ikm, salt, Buffer.from("Content-Encoding: nonce\x00", "ascii"), 12),
  );

  const plaintext = Buffer.from(payload, "utf8");
  const padded = Buffer.concat([plaintext, Buffer.from([0x02])]);
  const cipher = crypto.createCipheriv("aes-128-gcm", cek, nonce);
  const ciphertext = Buffer.concat([cipher.update(padded), cipher.final(), cipher.getAuthTag()]);

  const rs = Math.max(4096, padded.length + 16);
  const header = Buffer.alloc(86);
  salt.copy(header, 0);
  header.writeUInt32BE(rs, 16);
  header.writeUInt8(65, 20);
  asPublic.copy(header, 21);

  const body = Buffer.concat([header, ciphertext]);
  return {
    body_b64: body.toString("base64"),
    salt_b64: salt.toString("base64url"),
    as_public_b64: asPublic.toString("base64url"),
  };
}

function decryptPayload(input) {
  const body = Buffer.from(String(input?.body_b64 || ""), "base64");
  if (body.length < 86 + 17) {
    throw new Error("encrypted payload too short");
  }
  const salt = body.subarray(0, 16);
  const rs = body.readUInt32BE(16);
  const idlen = body.readUInt8(20);
  if (idlen !== 65) {
    throw new Error(`unexpected keyid length: ${idlen}`);
  }
  const asPublic = body.subarray(21, 86);
  const ciphertextWithTag = body.subarray(86);
  const tag = ciphertextWithTag.subarray(ciphertextWithTag.length - 16);
  const ciphertext = ciphertextWithTag.subarray(0, ciphertextWithTag.length - 16);

  const uaPrivate = decodeKeyBytes(input?.ua_private_key, 32, "ua_private_key");
  const uaPublic = decodeKeyBytes(input?.ua_public_key, 65, "ua_public_key");
  const authSecret = decodeKeyBytes(input?.auth, 16, "auth");

  const ecdh = crypto.createECDH("prime256v1");
  ecdh.setPrivateKey(uaPrivate);
  const sharedSecret = ecdh.computeSecret(asPublic);

  const keyInfo = Buffer.concat([Buffer.from("WebPush: info\x00", "ascii"), uaPublic, asPublic]);
  const ikm = Buffer.from(crypto.hkdfSync("sha256", sharedSecret, authSecret, keyInfo, 32));
  const cek = Buffer.from(
    crypto.hkdfSync("sha256", ikm, salt, Buffer.from("Content-Encoding: aes128gcm\x00", "ascii"), 16),
  );
  const nonce = Buffer.from(
    crypto.hkdfSync("sha256", ikm, salt, Buffer.from("Content-Encoding: nonce\x00", "ascii"), 12),
  );

  const decipher = crypto.createDecipheriv("aes-128-gcm", cek, nonce);
  decipher.setAuthTag(tag);
  const padded = Buffer.concat([decipher.update(ciphertext), decipher.final()]);

  let end = padded.length;
  while (end > 0 && padded[end - 1] === 0x00) {
    end -= 1;
  }
  if (end === 0 || padded[end - 1] !== 0x02) {
    throw new Error("missing RFC 8188 0x02 record padding delimiter");
  }
  return {
    payload: padded.subarray(0, end - 1).toString("utf8"),
    rs,
  };
}

function prepareBatch(input) {
  const subs = Array.isArray(input?.subscriptions) ? input.subscriptions : [];
  const results = [];
  for (const sub of subs) {
    const endpoint = String(sub?.endpoint || "");
    try {
      const signed = signVapid({
        endpoint,
        subject: input.subject,
        public_key: input.public_key,
        private_key: input.private_key,
        exp: input.exp,
      });
      const encrypted = encryptPayload({
        payload: input.payload,
        p256dh: sub.p256dh,
        auth: sub.auth,
      });
      results.push({
        endpoint,
        ok: true,
        authorization: signed.authorization,
        body_b64: encrypted.body_b64,
      });
    } catch (err) {
      results.push({
        endpoint,
        ok: false,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  }
  return { results };
}

const cmd = process.argv[2];
const rawStdin = fs.readFileSync(0, "utf8").trim();
const input = rawStdin ? JSON.parse(rawStdin) : {};

let out;
if (cmd === "generate-vapid") {
  out = generateVapid();
} else if (cmd === "sign-vapid") {
  out = signVapid(input);
} else if (cmd === "verify-vapid") {
  out = verifyVapid(input);
} else if (cmd === "encrypt-payload") {
  out = encryptPayload(input);
} else if (cmd === "decrypt-payload") {
  out = decryptPayload(input);
} else if (cmd === "prepare-batch") {
  out = prepareBatch(input);
} else {
  throw new Error(`unknown command: ${cmd}`);
}

process.stdout.write(`${JSON.stringify(out)}\n`);
