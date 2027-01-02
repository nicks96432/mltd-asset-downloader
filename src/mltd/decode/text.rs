//! Encrypt and decrypt text assets in MLTD.

use std::path::Path;

use aes::Aes192;
use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use cbc::cipher::block_padding::Pkcs7;
use cbc::{Decryptor, Encryptor};
use thiserror::Error as ThisError;

use crate::error::{Error, Repr, Result};
use crate::util::{persist, temp_file_for};

#[derive(Debug, ThisError)]
#[error("AES error: {kind}")]
pub(crate) struct AesError {
    pub kind: AesErrorKind,
}

impl AesError {
    #[must_use]
    pub const fn unpad() -> Self {
        Self { kind: AesErrorKind::Unpad }
    }
}

impl From<AesError> for Error {
    fn from(value: AesError) -> Self {
        Repr::from(value).into()
    }
}

#[derive(Debug, ThisError)]
pub(crate) enum AesErrorKind {
    #[error("failed to unpad output")]
    Unpad,
}

/// The key used to derive [`TEXT_DECRYPT_KEY`] and
/// [`TEXT_DECRYPT_IV`].
pub const TEXT_PBKDF2_HMAC_SHA1_KEY: &[u8; 8] = b"Millicon";

/// The salt used to derive [`TEXT_DECRYPT_KEY`] and
/// [`TEXT_DECRYPT_IV`].
pub const TEXT_PBKDF2_HMAC_SHA1_SALT: &[u8; 9] = b"DAISUL___";

/// The number of iterations used to derive [`TEXT_DECRYPT_KEY`] and
/// [`TEXT_DECRYPT_IV`].
pub const TEXT_PBKDF2_HMAC_SHA1_ROUNDS: u32 = 1_000;

/// The AES-192-CBC key used to decrypt the text asset.
///
/// It is derived from [`TEXT_PBKDF2_HMAC_SHA1_KEY`] and
/// [`TEXT_PBKDF2_HMAC_SHA1_SALT`] using PBKDF2-HMAC-SHA1, where
/// the first 24 bytes of the derived key are used as the actual key.
#[rustfmt::skip]
pub const TEXT_DECRYPT_KEY: [u8; 24] = [
    0xad, 0x3f, 0x0f, 0x89, 0xee, 0x51, 0xc5, 0x37,
    0x73, 0x1f, 0x17, 0x96, 0xf7, 0x5c, 0x71, 0x84,
    0x01, 0x61, 0x75, 0x6d, 0xa0, 0xd4, 0x86, 0xc9,
];

/// The AES-192-CBC initialization vector used to decrypt the text asset.
///
/// It is derived from [`TEXT_PBKDF2_HMAC_SHA1_KEY`] and
/// [`TEXT_PBKDF2_HMAC_SHA1_SALT`] using PBKDF2-HMAC-SHA1, where
/// the last 16 bytes of the derived key are used as the actual IV.
#[rustfmt::skip]
pub const TEXT_DECRYPT_IV: [u8; 16] = [
    0x4e, 0x40, 0xb3, 0x8a, 0xeb, 0xf1, 0xa8, 0x53,
    0x12, 0x2c, 0x5f, 0xad, 0xcc, 0xa3, 0x68, 0x5d,
];

/// AES-192-CBC encryptor for text assets in MLTD.
pub type TextEncryptor = Encryptor<Aes192>;

/// AES-192-CBC decryptor for text assets in MLTD.
pub type TextDecryptor = Decryptor<Aes192>;

/// Encrypts text using AES-192-CBC with MLTD's key and IV.
///
/// The input text is padded with PKCS7 padding.
///
/// # Example
///
/// ```
/// use mltd::decode::text::encrypt_text;
///
/// let text = b"Hello, world!";
/// let cipher = encrypt_text(text);
/// ```
#[must_use]
pub fn encrypt_text(plaintext: &[u8]) -> Vec<u8> {
    let encryptor = TextEncryptor::new((&TEXT_DECRYPT_KEY).into(), (&TEXT_DECRYPT_IV).into());

    encryptor.encrypt_padded_vec::<Pkcs7>(plaintext)
}

/// Decrypts text using AES-192-CBC with MLTD's key and IV, and unpad output with PKCS7 padding.
///
/// # Errors
///
/// This function fails if unpadding decrypted text fails.
///
/// # Example
///
/// ```
/// use mltd::decode::text::decrypt_text;
///
/// let cipher = [
///     0xca, 0x64, 0x14, 0x8e, 0x80, 0x9e, 0x50, 0xc9, 0xe3, 0x4e, 0x18, 0x6f, 0x1e, 0x9c, 0x3e,
///     0xe2,
/// ];
/// let text = decrypt_text(&cipher).unwrap();
/// assert_eq!(b"Hello, world!", text.as_slice());
/// ```
pub fn decrypt_text(cipher: &[u8]) -> Result<Vec<u8>> {
    let decryptor = TextDecryptor::new((&TEXT_DECRYPT_KEY).into(), (&TEXT_DECRYPT_IV).into());

    decryptor.decrypt_padded_vec::<Pkcs7>(cipher).map_err(|_| {
        tracing::debug!(
            bytes = cipher.len(),
            "cannot unpad the decrypted text, it may not be encrypted or already decrypted"
        );
        AesError::unpad().into()
    })
}

/// Decrypts the file `input` and writes the result to `output`.
///
/// This function writes to a temp file first, and then renames it to `output`
/// to avoid leaving a corrupted file if the process is interrupted.
///
/// # Errors
///
/// This function fails if the file cannot be read or written, or the content cannot be decrypted.
///
/// # Example
///
/// ```
/// use mltd::decode::text::{decrypt_file, encrypt_text};
///
/// let dir = assert_fs::TempDir::new().unwrap();
/// let input = dir.path().join("hello.gtx");
/// let output = dir.path().join("hello.txt");
///
/// std::fs::write(&input, encrypt_text(b"Hello, world!")).unwrap();
/// decrypt_file(&input, &output).unwrap();
///
/// assert_eq!(std::fs::read(&output).unwrap(), b"Hello, world!");
/// ```
pub fn decrypt_file(input: &Path, output: &Path) -> Result<()> {
    tracing::debug!(input = %input.display(), output = %output.display(), "decrypting file");
    let cipher = std::fs::read(input).map_err(|e| Repr::io("read text", Some(input), e))?;
    let plaintext = decrypt_text(&cipher)?;

    let io_error = |e| Repr::io("write text", Some(output), e);
    let mut temp_path = temp_file_for(output, ".part").map_err(io_error)?;
    std::fs::write(&temp_path, plaintext).map_err(io_error)?;
    persist(&mut temp_path, output).map_err(io_error)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use aes::cipher::BlockSizeUser;

    use super::*;

    #[test]
    fn test_key_iv() {
        let derived = pbkdf2::pbkdf2_hmac_array::<sha1::Sha1, 40>(
            TEXT_PBKDF2_HMAC_SHA1_KEY,
            TEXT_PBKDF2_HMAC_SHA1_SALT,
            TEXT_PBKDF2_HMAC_SHA1_ROUNDS,
        );

        assert_eq!(TEXT_DECRYPT_KEY, derived[0..24]);
        assert_eq!(TEXT_DECRYPT_IV, derived[24..40]);
    }

    #[test]
    fn test_encrypt_decrypt() {
        let expect = b"Hello, world!";
        let cipher = encrypt_text(expect);
        assert_eq!(cipher.len(), TextEncryptor::block_size());

        let got = decrypt_text(&cipher).unwrap();
        assert_eq!(expect, got.as_slice());
    }

    #[test]
    fn test_decrypt_file_same_output() {
        let dir = assert_fs::TempDir::new().unwrap();
        let output = dir.path().join("output.gtx");
        let texts: Vec<_> = (1..=4_u8).map(|i| vec![i; usize::from(i) * 20_000]).collect();

        std::thread::scope(|scope| {
            for (i, text) in texts.iter().enumerate() {
                let (input, output) = (dir.path().join(format!("{i}.gtx")), &output);
                std::fs::write(&input, encrypt_text(text)).unwrap();
                scope.spawn(move || {
                    for _ in 0..20 {
                        decrypt_file(&input, output).unwrap();
                    }
                });
            }
        });

        assert!(texts.contains(&std::fs::read(&output).unwrap()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), texts.len() + 1);
    }
}
