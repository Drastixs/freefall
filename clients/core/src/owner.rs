//! The owner proof between a client and a brain it started (the brain's
//! `server/__init__.py`): the client proves it knows the brain's owner token
//! without sending it, and the brain proves the same back.
//!
//! proof = hex(HMAC-SHA256(token, role + nonce)), role "freefall owner app\n"
//! from the client and "freefall owner brain\n" from the brain.

use sha2::{Digest, Sha256};

pub const APP_ROLE: &str = "freefall owner app\n";
pub const BRAIN_ROLE: &str = "freefall owner brain\n";

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let pad = |b: u8| k.map(|x| x ^ b);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(msg).finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

pub fn proof(token: &str, role: &str, nonce: &str) -> String {
    let mac = hmac_sha256(token.as_bytes(), format!("{role}{nonce}").as_bytes());
    mac.iter().map(|b| format!("{b:02x}")).collect()
}

/// 64 hex characters from the OS random source.
pub fn nonce() -> Result<String, String> {
    use std::io::Read;
    let mut b = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| format!("no random source: {e}"))?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// Compare without an early exit.
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231_case_2() {
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn proof_matches_the_brain() {
        // python: hmac.new(b"t"*32, b"freefall owner app\n" + b"n"*32, hashlib.sha256).hexdigest()
        let p = proof(&"t".repeat(32), APP_ROLE, &"n".repeat(32));
        assert_eq!(p, "414478ee5e3b3849c5c20943ae231d5df63f434a806eda17eb925f534425b349");
        assert!(same(&p, &p.clone()));
        assert!(nonce().unwrap().chars().all(|c| c.is_ascii_hexdigit()));
    }
}
