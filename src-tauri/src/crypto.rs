use age::secrecy::SecretString;
use anyhow::Result;

pub const WRONG_PASSPHRASE: &str = "wrong-passphrase";

pub fn encrypt(passphrase: &SecretString, plaintext: &[u8]) -> Result<Vec<u8>> {
    let recipient = age::scrypt::Recipient::new(passphrase.clone());
    Ok(age::encrypt(&recipient, plaintext)?)
}

pub fn decrypt(passphrase: &SecretString, ciphertext: &[u8]) -> Result<Vec<u8>> {
    let identity = age::scrypt::Identity::new(passphrase.clone());
    Ok(age::decrypt(&identity, ciphertext)?)
}

/// age fails for exactly two reasons: the passphrase does not match, or the
/// bytes are not valid age ciphertext. Map both onto one stable code so the
/// frontend never shows raw error text and cannot distinguish the cases.
pub fn map_error(e: &anyhow::Error) -> String {
    if e.chain()
        .any(|c| c.downcast_ref::<age::DecryptError>().is_some())
    {
        WRONG_PASSPHRASE.to_string()
    } else {
        e.to_string()
    }
}

/// Encrypt with a deliberately low scrypt work factor so tests run fast.
#[cfg(test)]
pub fn encrypt_for_test(passphrase: &SecretString, plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut recipient = age::scrypt::Recipient::new(passphrase.clone());
    recipient.set_work_factor(4);
    Ok(age::encrypt(&recipient, plaintext)?)
}
