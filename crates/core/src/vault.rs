//! 以密碼加密備份。全程在記憶體中進行，不會在硬碟上產生加密過的檔案。
//!
//! 格式：`標頭 || salt(16) || nonce(24) || 密文與驗證碼`；標頭與 salt 也受驗證碼保護。

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};

use crate::{Result, invalid};

/// 最後一個位元組是格式版本；改了演算法或參數就要換版本，否則既有備份會解不開。
const MAGIC: &[u8] = b"SKILLSCOPE-BACKUP\x01";
const SALT: usize = 16;
const NONCE: usize = 24;

fn cipher(passphrase: &str, salt: &[u8]) -> Result<XChaCha20Poly1305> {
    // 64 MB、3 次：在一般電腦上不到一秒，但讓暴力猜測密碼的成本高很多。
    let params = Params::new(64 << 10, 3, 1, Some(32));
    let mut key = [0; 32];
    let derived = params.and_then(|params| {
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(
            passphrase.as_bytes(),
            salt,
            &mut key,
        )
    });
    if derived.is_err() {
        return invalid("無法由備份密碼產生金鑰");
    }
    Ok(XChaCha20Poly1305::new(&Key::from(key)))
}

pub fn encrypt(data: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    let mut random = [0; SALT + NONCE];
    if getrandom::fill(&mut random).is_err() {
        return invalid("作業系統無法產生亂數");
    }
    let (salt, nonce) = random.split_at(SALT);
    let mut output = [MAGIC, salt].concat();
    let nonce_bytes: [u8; NONCE] = nonce.try_into().unwrap_or_default();
    let sealed = cipher(passphrase, salt)?.encrypt(
        &XNonce::from(nonce_bytes),
        Payload {
            msg: data,
            aad: &output,
        },
    );
    let Ok(sealed) = sealed else {
        return invalid("無法加密備份");
    };
    output.extend_from_slice(nonce);
    output.extend(sealed);
    Ok(output)
}

/// 密碼不對或內容被改過時為 `None`，兩者無法區分。
pub fn decrypt(data: &[u8], passphrase: &str) -> Result<Option<Vec<u8>>> {
    let Some(rest) = data.strip_prefix(MAGIC) else {
        if data.starts_with(&MAGIC[..MAGIC.len() - 1]) {
            return invalid("備份由較新版本的 SkillScope 建立，請更新程式");
        }
        return invalid("這不是 SkillScope 的備份檔");
    };
    if rest.len() < SALT + NONCE {
        return invalid("備份檔不完整");
    }
    let (salt, rest) = rest.split_at(SALT);
    let (nonce, sealed) = rest.split_at(NONCE);
    let nonce: [u8; NONCE] = nonce.try_into().unwrap_or_default();
    let opened = cipher(passphrase, salt)?.decrypt(
        &XNonce::from(nonce),
        Payload {
            msg: sealed,
            aad: &data[..MAGIC.len() + SALT],
        },
    );
    Ok(opened.ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_only_with_the_same_passphrase() {
        let sealed = encrypt("內容 secret-token".as_bytes(), "正確的密碼").unwrap();
        assert!(!String::from_utf8_lossy(&sealed).contains("secret-token"));
        let open = |data: &[u8], key| decrypt(data, key).unwrap();
        assert_eq!(
            open(&sealed, "正確的密碼").unwrap(),
            "內容 secret-token".as_bytes()
        );
        assert!(open(&sealed, "錯的密碼").is_none());
        // 同樣內容每次的結果都不同。
        assert_ne!(
            sealed,
            encrypt("內容 secret-token".as_bytes(), "正確的密碼").unwrap()
        );

        // 改動任何一段（salt、nonce、密文）都會被發現。
        for index in [MAGIC.len(), MAGIC.len() + SALT, sealed.len() - 1] {
            let mut broken = sealed.clone();
            broken[index] ^= 1;
            assert!(open(&broken, "正確的密碼").is_none());
        }
        assert!(decrypt(b"hello", "x").is_err());
        assert!(decrypt(MAGIC, "x").is_err());
    }
}
