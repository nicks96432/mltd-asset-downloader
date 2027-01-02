//! The `text` interface.

use mltd_decode::ErrorKind as DecodeErrorKind;
use mltd_decode::text::{decrypt_text, encrypt_text};

use crate::Component;
use crate::bindings::exports::mltd::tools::text::{Error, ErrorKind, Guest};

impl From<mltd_decode::Error> for Error {
    fn from(error: mltd_decode::Error) -> Self {
        let kind = match error.kind() {
            DecodeErrorKind::Aes => ErrorKind::InvalidData,
            _ => ErrorKind::Other,
        };

        Self { kind, message: error.to_string() }
    }
}

impl Guest for Component {
    fn decrypt(cipher: Vec<u8>) -> Result<Vec<u8>, Error> {
        Ok(decrypt_text(&cipher)?)
    }

    fn encrypt(plaintext: Vec<u8>) -> Vec<u8> {
        encrypt_text(&plaintext)
    }
}
