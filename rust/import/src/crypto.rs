//! v1.9.1 local EKM and Better Auth 1.6.33. Keys come from a separate private file.
use super::*;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as URL},
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, aead::Aead};
use ring::{aead, hkdf, hmac};
use subtle::ConstantTimeEq;
use unicode_normalization::UnicodeNormalization;

pub fn password(stored: &str, candidate: &str) -> Result<bool> {
    let (salt, hash) = stored.split_once(':').context("invalid credential")?;
    ensure!(salt.len() == 32 && hash.len() == 128);
    let params = scrypt::Params::new(14, 16, 1, 64)
        .ok()
        .context("scrypt params")?;
    let mut derived = [0u8; 64];
    let candidate: String = candidate.nfkc().collect();
    scrypt::scrypt(candidate.as_bytes(), salt.as_bytes(), &params, &mut derived)
        .ok()
        .context("scrypt length")?;
    Ok(bool::from(derived.ct_eq(&hex::decode(hash)?)))
}

fn open_factor(auth: &str, data: &str) -> Result<Vec<u8>> {
    let raw = hex::decode(data)?;
    ensure!(raw.len() >= 40);
    let cipher = XChaCha20Poly1305::new(&Sha256::digest(auth));
    cipher
        .decrypt((&raw[..24]).into(), &raw[24..])
        .map_err(|_| anyhow::anyhow!("factor authentication"))
}

fn totp(key: &[u8], ms: u64) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key);
    let mac = hmac::sign(&key, &(ms / 30000).to_be_bytes());
    let offset = (mac.as_ref()[19] & 15) as usize;
    let n = u32::from_be_bytes(mac.as_ref()[offset..offset + 4].try_into().unwrap());
    format!("{:06}", (n & 0x7fffffff) % 1_000_000)
}

pub fn factor(keys: &V, proof: &V, row: &V, ms: u64) -> Result<()> {
    let auth = text(keys, "auth")?;
    let secret = open_factor(auth, text(row, "secret")?)?;
    let generated = totp(&secret, ms);
    ensure!(
        bool::from(generated.as_bytes().ct_eq(text(proof, "otp")?.as_bytes())),
        "TOTP mismatch"
    );
    let bytes = open_factor(auth, text(row, "backup_codes")?)?;
    let codes: Vec<String> = serde_json::from_slice(&bytes)?;
    if let Some(spent) = proof.get("spent") {
        ensure!(codes.len() == 9 && !codes.iter().any(|c| c == spent));
    } else {
        ensure!(codes.len() == 10 && proof["pending"] == true);
    }
    ensure!(codes.iter().any(|c| c == &proof["unused"]));
    Ok(())
}

fn derive(input: &[u8], salt: &str, info: &str) -> Result<[u8; 32]> {
    let key = hkdf::Salt::new(hkdf::HKDF_SHA256, salt.as_bytes()).extract(input);
    let mut bytes = [0; 32];
    key.expand(&[info.as_bytes()], hkdf::HKDF_SHA256)
        .ok()
        .context("HKDF")?
        .fill(&mut bytes)
        .ok()
        .context("HKDF length")?;
    Ok(bytes)
}

struct Envelope<'a> {
    scope: &'static str,
    record: &'a str,
    version: &'a str,
    iv: Vec<u8>,
    payload: Vec<u8>,
}

fn parse(data: &V) -> Result<Envelope<'_>> {
    if let Some(body) = data["ciphertext"].as_str() {
        let segments: Vec<_> = body.split('.').collect();
        ensure!(segments.len() == 4 && segments[0] == "aulora-sse-v1");
        return Ok(Envelope {
            scope: "message",
            record: text(data, "channelId")?,
            version: segments[1],
            iv: URL.decode(segments[2])?,
            payload: URL.decode(segments[3])?,
        });
    }
    parse_upload(data)
}

fn parse_upload(data: &V) -> Result<Envelope<'_>> {
    let raw = STANDARD.decode(text(data, "bytes")?)?;
    ensure!(raw.len() >= 4);
    let n = u32::from_be_bytes(raw[..4].try_into()?) as usize;
    ensure!(n <= raw.len() - 4);
    let header: V = serde_json::from_slice(&raw[4..4 + n])?;
    let version = text(data, "keyVersion")?;
    ensure!(header["v"] == 1 && header["kv"] == version && header["a"] == "AES-256-GCM");
    Ok(Envelope {
        scope: "file.bytes",
        record: text(data, "sealedStorageId")?,
        version,
        iv: URL.decode(text(&header, "i")?)?,
        payload: raw[4 + n..].to_vec(),
    })
}

pub fn open(keys: &V, data: &V) -> Result<V> {
    let Envelope {
        scope,
        record,
        version,
        iv,
        mut payload,
    } = parse(data)?;
    let input = STANDARD.decode(text(keys, "kek")?)?;
    ensure!(input.len() == 32 && matches!(version, "1" | "2"));
    let root = derive(&input, "aulora/ekm/local", "aulora/ekm/master/v1")?;
    let bytes = derive(
        &root,
        "default",
        &format!("aulora/sse/v1/{version}/{scope}"),
    )?;
    let aad = aead::Aad::from(format!("aulora-sse-v1|{scope}|{version}|{record}").into_bytes());
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, &bytes)
        .ok()
        .context("invalid key")?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&iv)
        .ok()
        .context("invalid nonce")?;
    let plain = aead::LessSafeKey::new(key)
        .open_in_place(nonce, aad, &mut payload)
        .ok()
        .context("invalid envelope")?;
    if scope == "file.bytes" {
        ensure!(data["sizeBytes"] == plain.len());
    }
    Ok(json!({"version":version,"digest":digest(plain)}))
}

pub async fn redeem(db: &mut PgConnection, id: &str, auth: &str, code: &str) -> Result<bool> {
    use ring::rand::{SecureRandom, SystemRandom};
    let payload: String =
        query_scalar("SELECT backup_codes FROM factors WHERE account=$1 FOR UPDATE")
            .bind(id)
            .fetch_one(&mut *db)
            .await?;
    let mut codes: Vec<String> = serde_json::from_slice(&open_factor(auth, &payload)?)?;
    let before = codes.len();
    codes.retain(|c| !bool::from(c.as_bytes().ct_eq(code.as_bytes())));
    if codes.len() == before {
        return Ok(false);
    }
    let mut nonce = [0; 24];
    SystemRandom::new().fill(&mut nonce).ok().context("nonce")?;
    let cipher = XChaCha20Poly1305::new(&Sha256::digest(auth));
    let sealed = cipher
        .encrypt((&nonce).into(), serde_json::to_vec(&codes)?.as_slice())
        .map_err(|_| anyhow::anyhow!("recovery encryption"))?;
    let updated = hex::encode([nonce.as_slice(), &sealed].concat());
    query("UPDATE factors SET backup_codes=$2 WHERE account=$1")
        .bind(id)
        .bind(updated)
        .execute(db)
        .await?;
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rfc6238_truncated() {
        assert_eq!(totp(b"12345678901234567890", 59000), "287082");
    }

    #[test]
    fn malformed_envelopes_fail_closed() {
        for value in [
            json!({"bytes":"/////w=="}),
            json!({"ciphertext":"other.1.a.b"}),
        ] {
            assert!(parse(&value).is_err());
        }
        assert!(open_factor("", "00").is_err());
    }
}
