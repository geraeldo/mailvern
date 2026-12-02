//! Account passwords, AI API keys, and staged pending agent secrets live in the macOS Keychain,
//! never in the SQLite database.

use anyhow::{anyhow, Result};

const SERVICE: &str = "Mailvern";
const PENDING_PREFIX: &str = "pending-agent-secret-";

pub fn get(email: &str) -> Result<String> {
    keyring::Entry::new(SERVICE, email)?
        .get_password()
        .map_err(|e| anyhow!("No password in Keychain for {email}: {e}"))
}

pub fn set(email: &str, password: &str) -> Result<()> {
    keyring::Entry::new(SERVICE, email)?.set_password(password)?;
    Ok(())
}

pub fn delete(email: &str) {
    if let Ok(e) = keyring::Entry::new(SERVICE, email) {
        let _ = e.delete_credential();
    }
}

/// Validates and maps an ephemeral staging token to its Keychain entry name.
pub fn pending_secret_name(token: &str) -> Result<String> {
    let t = token.trim();
    if t.len() < 16 || t.len() > 64 || !t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(anyhow!("Invalid pending secret token"));
    }
    Ok(format!("{PENDING_PREFIX}{t}"))
}

/// Stores a secret temporarily in Keychain for an approval-queued agent action, returning its opaque token.
pub fn stage_pending_secret(secret: &str) -> Result<String> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let name = pending_secret_name(&token)?;
    set(&name, secret)?;
    Ok(token)
}

/// Reads and deletes a previously staged pending secret from Keychain.
pub fn take_pending_secret(token: &str) -> Result<String> {
    let name = pending_secret_name(token)?;
    let value = get(&name)?;
    delete(&name);
    Ok(value)
}

/// Deletes a previously staged pending secret (e.g. when an agent action is rejected).
pub fn discard_pending_secret(token: &str) {
    if let Ok(name) = pending_secret_name(token) {
        delete(&name);
    }
}

/// Produces a redacted preview of a secret for UI approval cards (never exposing the full secret).
pub fn mask_secret(secret: &str) -> String {
    let trimmed = secret.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".into();
    }
    let prefix_len = if chars.len() >= 14 { 4 } else { 2 };
    let suffix_len = 4;
    let prefix: String = chars[..prefix_len].iter().collect();
    let suffix: String = chars[chars.len() - suffix_len..].iter().collect();
    format!("{prefix}…{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_secret_token_validation_and_masking() {
        assert_eq!(
            pending_secret_name("0123456789abcdef0123456789abcdef").unwrap(),
            "pending-agent-secret-0123456789abcdef0123456789abcdef"
        );
        assert!(pending_secret_name("short").is_err());
        assert!(pending_secret_name("../escape-attempt-012345").is_err());

        assert_eq!(mask_secret("short"), "••••••••");
        assert_eq!(mask_secret("12345678"), "••••••••");
        assert_eq!(mask_secret("sk-or-v1-1234567890abcd"), "sk-o…abcd");
        assert_eq!(mask_secret("1234567890"), "12…7890");
    }
}
