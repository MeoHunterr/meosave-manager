use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use rand::RngCore;
use rand::rngs::OsRng;
use zeroize::Zeroize;

use crate::error::{Result, SaveManagerError};

/// Magic header identifying Save Manager AES-256-GCM encrypted payloads.
pub const MAGIC_HEADER: &[u8; 7] = b"SMENC01";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const HEADER_LEN: usize = MAGIC_HEADER.len() + SALT_LEN + NONCE_LEN;

/// Returns `true` if `data` starts with the Save Manager encryption header.
pub fn is_encrypted_payload(data: &[u8]) -> bool {
    data.len() >= HEADER_LEN && &data[..MAGIC_HEADER.len()] == MAGIC_HEADER
}

/// Encrypt arbitrary bytes using Argon2id key derivation and AES-256-GCM AEAD.
/// Header bytes (magic + salt + nonce) are authenticated as AAD.
pub fn encrypt_bytes(plaintext: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    if passphrase.is_empty() {
        return Err(SaveManagerError::Crypto(
            "Encryption passphrase must not be empty".to_string(),
        ));
    }

    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce_bytes);

    let mut key = derive_key(passphrase, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key);
    key.zeroize();
    let cipher = cipher
        .map_err(|e| SaveManagerError::Crypto(format!("Failed initializing AES-256-GCM: {e}")))?;

    let mut header = Vec::with_capacity(HEADER_LEN);
    header.extend_from_slice(MAGIC_HEADER);
    header.extend_from_slice(&salt);
    header.extend_from_slice(&nonce_bytes);

    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad: &header,
            },
        )
        .map_err(|_| SaveManagerError::Crypto("AES-256-GCM encryption failed".to_string()))?;

    let mut out = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypt bytes previously produced by [`encrypt_bytes`].
pub fn decrypt_bytes(data: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    if passphrase.is_empty() {
        return Err(SaveManagerError::Crypto(
            "Decryption passphrase must not be empty".to_string(),
        ));
    }
    if data.len() < HEADER_LEN + 16 {
        return Err(SaveManagerError::Crypto(
            "Encrypted payload is truncated or invalid".to_string(),
        ));
    }
    if &data[..MAGIC_HEADER.len()] != MAGIC_HEADER {
        return Err(SaveManagerError::Crypto(
            "Invalid encryption magic header".to_string(),
        ));
    }

    let header = &data[..HEADER_LEN];
    let salt = &data[MAGIC_HEADER.len()..MAGIC_HEADER.len() + SALT_LEN];
    let nonce_bytes = &data[MAGIC_HEADER.len() + SALT_LEN..HEADER_LEN];
    let ciphertext = &data[HEADER_LEN..];

    let mut key = derive_key(passphrase, salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key);
    key.zeroize();
    let cipher = cipher
        .map_err(|e| SaveManagerError::Crypto(format!("Failed initializing AES-256-GCM: {e}")))?;

    let nonce = Nonce::from_slice(nonce_bytes);
    cipher
        .decrypt(
            nonce,
            Payload {
                msg: ciphertext,
                aad: header,
            },
        )
        .map_err(|_| {
            SaveManagerError::Crypto(
                "Decryption failed: wrong passphrase or corrupted/tampered payload".to_string(),
            )
        })
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; 32]> {
    // OWASP-aligned Argon2id parameters: 19 MiB memory, 2 iterations, 1 lane, 32-byte key.
    let params = Params::new(19 * 1024, 2, 1, Some(32))
        .map_err(|e| SaveManagerError::Crypto(format!("Invalid Argon2 parameters: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; 32];
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|e| SaveManagerError::Crypto(format!("Argon2id key derivation failed: {e}")))?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crypto_detects_header_and_ciphertext_tampering() {
        let plaintext = b"game save binary payload 1234567890";
        let mut enc = encrypt_bytes(plaintext, "my-secret").unwrap();
        assert!(is_encrypted_payload(&enc));
        assert_eq!(decrypt_bytes(&enc, "my-secret").unwrap(), plaintext);

        // Flip a bit in the salt (part of AAD header) -> must fail authentication.
        let mut tampered_header = enc.clone();
        tampered_header[MAGIC_HEADER.len()] ^= 0x01;
        assert!(decrypt_bytes(&tampered_header, "my-secret").is_err());

        // Flip a bit in the ciphertext -> must fail authentication.
        let last = enc.len() - 1;
        enc[last] ^= 0x80;
        assert!(decrypt_bytes(&enc, "my-secret").is_err());
    }
}
