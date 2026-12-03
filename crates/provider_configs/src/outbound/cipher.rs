//! Secret encryption adapters for provider instances.
//!
//! - [`KmsProviderSecretCipher`]: direct AWS KMS encryption reusing
//!   `cursor_api_key::cipher::KmsCiphertexts` with an encryption context bound
//!   to `macro_user_id` and `instance_id` (`purpose = "provider-config-secret"`).
//! - [`LocalProviderSecretCipher`]: authenticated AES-256-GCM encryption with a
//!   random 96-bit nonce and AAD bound to `user_id` and `instance_id`, derived
//!   via HKDF-SHA256 from `PROVIDER_CONFIG_ENCRYPTION_KEY` for self-hosted
//!   deployments without AWS KMS.
//! - [`HybridProviderSecretCipher`]: dispatches decryption by
//!   `encryption_version` so KMS rows (v1) and local AES-GCM rows (v2) coexist
//!   cleanly.
//! - [`InMemoryProviderSecretCipher`]: ephemeral AES-256-GCM cipher for unit tests.

#[cfg(test)]
mod test;

use std::collections::{BTreeMap, HashMap};

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use cursor_api_key::cipher::KmsCiphertexts;
use hkdf::Hkdf;
use rand::RngCore as _;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::domain::models::{EncryptedProviderSecrets, ProviderConfigError, ProviderSecrets};
use crate::domain::ports::ProviderSecretCipher;

/// Encryption version stored for direct AWS KMS ciphertexts.
pub const ENCRYPTION_VERSION_KMS: i16 = 1;

/// Encryption version stored for local AES-256-GCM ciphertexts.
pub const ENCRYPTION_VERSION_LOCAL: i16 = 2;

/// Key identifier recorded in `kms_key_id` for locally encrypted rows.
pub const LOCAL_KEY_ID: &str = "local-aes-256-gcm";

/// Purpose tag included in both KMS encryption contexts and local AEAD AAD so
/// ciphertexts from other features cannot be cross-decrypted.
const ENCRYPTION_PURPOSE: &str = "provider-config-secret";

/// AWS KMS direct encryption plaintext size limit (4096 bytes).
const KMS_MAX_PLAINTEXT_BYTES: usize = 4096;

/// Random 96-bit AES-256-GCM nonce length in bytes.
const AES_GCM_NONCE_LEN: usize = 12;

/// HKDF salt for deriving the 256-bit local encryption key.
const LOCAL_KEY_HKDF_SALT: &[u8] = b"macro:provider-config-local-v2";

/// HKDF info label for deriving the 256-bit local encryption key.
const LOCAL_KEY_HKDF_INFO: &[u8] = b"aes-256-gcm-key";

/// Borrowed serialization view of [`ProviderSecrets`] avoiding intermediate
/// unzeroized `String` allocations during encryption.
#[derive(Serialize)]
struct BorrowedSecrets<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    api_key: Option<&'a str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    secret_env_vars: BTreeMap<&'a str, &'a str>,
}

/// Owned deserialization view of [`ProviderSecrets`].
#[derive(Deserialize)]
struct DeserializedSecrets {
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    secret_env_vars: BTreeMap<String, String>,
}

fn serialize_secrets(secrets: &ProviderSecrets) -> Result<Zeroizing<Vec<u8>>, ProviderConfigError> {
    let payload = BorrowedSecrets {
        api_key: secrets.api_key.as_ref().map(|k| k.as_str()),
        secret_env_vars: secrets
            .secret_env_vars
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect(),
    };
    let bytes = serde_json::to_vec(&payload).map_err(|_| ProviderConfigError::Cipher)?;
    Ok(Zeroizing::new(bytes))
}

fn deserialize_secrets(bytes: &[u8]) -> Result<ProviderSecrets, ProviderConfigError> {
    let payload: DeserializedSecrets =
        serde_json::from_slice(bytes).map_err(|_| ProviderConfigError::Cipher)?;
    Ok(ProviderSecrets {
        api_key: payload.api_key.map(Zeroizing::new),
        secret_env_vars: payload
            .secret_env_vars
            .into_iter()
            .map(|(k, v)| (k, Zeroizing::new(v)))
            .collect(),
    })
}

fn normalize_user_id(user_id: &str) -> Result<&str, ProviderConfigError> {
    let trimmed = user_id.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(ProviderConfigError::Cipher);
    }
    Ok(trimmed)
}

fn kms_encryption_context(
    user_id: &str,
    instance_id: Uuid,
) -> Result<HashMap<String, String>, ProviderConfigError> {
    let user_id = normalize_user_id(user_id)?;
    Ok(HashMap::from([
        ("macro:purpose".to_owned(), ENCRYPTION_PURPOSE.to_owned()),
        (
            "macro:encryption-version".to_owned(),
            ENCRYPTION_VERSION_KMS.to_string(),
        ),
        ("macro_user_id".to_owned(), user_id.to_owned()),
        ("instance_id".to_owned(), instance_id.to_string()),
    ]))
}

fn local_aad(user_id: &str, instance_id: Uuid) -> Result<Vec<u8>, ProviderConfigError> {
    let user_id = normalize_user_id(user_id)?;
    Ok(format!(
        "purpose={ENCRYPTION_PURPOSE}\0version={ENCRYPTION_VERSION_LOCAL}\0macro_user_id={user_id}\0instance_id={instance_id}"
    )
    .into_bytes())
}

/// Direct AWS KMS cipher reusing [`cursor_api_key::cipher::KmsCiphertexts`].
///
/// Binds every ciphertext to `(macro_user_id, instance_id)` via the KMS
/// encryption context so rows moved across users or instances fail decryption.
#[derive(Clone)]
pub struct KmsProviderSecretCipher<K> {
    kms: K,
}

impl<K> KmsProviderSecretCipher<K> {
    /// Wrap a [`KmsCiphertexts`] implementation.
    pub fn new(kms: K) -> Self {
        Self { kms }
    }
}

#[async_trait::async_trait]
impl<K: KmsCiphertexts + 'static> ProviderSecretCipher for KmsProviderSecretCipher<K> {
    async fn encrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        secrets: &ProviderSecrets,
    ) -> Result<EncryptedProviderSecrets, ProviderConfigError> {
        let context = kms_encryption_context(user_id, instance_id)?;
        let plaintext = serialize_secrets(secrets)?;
        if plaintext.len() > KMS_MAX_PLAINTEXT_BYTES {
            return Err(ProviderConfigError::Cipher);
        }
        let (ciphertext, kms_key_id) = self
            .kms
            .encrypt(context, &plaintext)
            .await
            .map_err(|_| ProviderConfigError::Cipher)?;
        Ok(EncryptedProviderSecrets {
            ciphertext,
            encryption_version: ENCRYPTION_VERSION_KMS,
            kms_key_id,
        })
    }

    async fn decrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        encrypted: &EncryptedProviderSecrets,
    ) -> Result<ProviderSecrets, ProviderConfigError> {
        if encrypted.encryption_version != ENCRYPTION_VERSION_KMS {
            return Err(ProviderConfigError::Cipher);
        }
        let context = kms_encryption_context(user_id, instance_id)?;
        let plaintext = self
            .kms
            .decrypt(&encrypted.kms_key_id, &encrypted.ciphertext, context)
            .await
            .map_err(|_| ProviderConfigError::Cipher)?;
        deserialize_secrets(&plaintext)
    }
}

/// Local authenticated AES-256-GCM cipher for self-hosted deployments that do
/// not run AWS KMS.
///
/// Derives a 256-bit key via HKDF-SHA256 from `PROVIDER_CONFIG_ENCRYPTION_KEY`,
/// generates a fresh random 96-bit nonce per encryption, and binds AAD to both
/// `user_id` and `instance_id`.
#[derive(Clone)]
pub struct LocalProviderSecretCipher {
    key: Zeroizing<[u8; 32]>,
}

impl LocalProviderSecretCipher {
    /// Derive a local AES-256-GCM cipher from a non-empty secret passphrase or
    /// key string (e.g. `PROVIDER_CONFIG_ENCRYPTION_KEY`).
    pub fn from_secret(secret: &str) -> Result<Self, ProviderConfigError> {
        let trimmed = secret.trim();
        if trimmed.is_empty() {
            return Err(ProviderConfigError::Cipher);
        }
        let hkdf = Hkdf::<Sha256>::new(Some(LOCAL_KEY_HKDF_SALT), trimmed.as_bytes());
        let mut key = Zeroizing::new([0u8; 32]);
        hkdf.expand(LOCAL_KEY_HKDF_INFO, &mut *key)
            .map_err(|_| ProviderConfigError::Cipher)?;
        Ok(Self { key })
    }

    /// Construct a cipher directly from 32 random key bytes.
    #[must_use]
    pub fn from_key_bytes(key: [u8; 32]) -> Self {
        Self {
            key: Zeroizing::new(key),
        }
    }

    fn encrypt_sync(
        &self,
        user_id: &str,
        instance_id: Uuid,
        secrets: &ProviderSecrets,
    ) -> Result<EncryptedProviderSecrets, ProviderConfigError> {
        let aad = local_aad(user_id, instance_id)?;
        let plaintext = serialize_secrets(secrets)?;
        let cipher =
            Aes256Gcm::new_from_slice(&*self.key).map_err(|_| ProviderConfigError::Cipher)?;

        let mut nonce_bytes = [0u8; AES_GCM_NONCE_LEN];
        rand::rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from(nonce_bytes);

        let sealed = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: &plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| ProviderConfigError::Cipher)?;

        let mut ciphertext = Vec::with_capacity(AES_GCM_NONCE_LEN + sealed.len());
        ciphertext.extend_from_slice(&nonce_bytes);
        ciphertext.extend_from_slice(&sealed);

        Ok(EncryptedProviderSecrets {
            ciphertext,
            encryption_version: ENCRYPTION_VERSION_LOCAL,
            kms_key_id: LOCAL_KEY_ID.to_owned(),
        })
    }

    fn decrypt_sync(
        &self,
        user_id: &str,
        instance_id: Uuid,
        encrypted: &EncryptedProviderSecrets,
    ) -> Result<ProviderSecrets, ProviderConfigError> {
        if encrypted.encryption_version != ENCRYPTION_VERSION_LOCAL
            || encrypted.kms_key_id != LOCAL_KEY_ID
            || encrypted.ciphertext.len() <= AES_GCM_NONCE_LEN
        {
            return Err(ProviderConfigError::Cipher);
        }
        let aad = local_aad(user_id, instance_id)?;
        let cipher =
            Aes256Gcm::new_from_slice(&*self.key).map_err(|_| ProviderConfigError::Cipher)?;
        let (nonce_bytes, payload_bytes) = encrypted.ciphertext.split_at(AES_GCM_NONCE_LEN);
        let nonce_arr: [u8; AES_GCM_NONCE_LEN] = nonce_bytes
            .try_into()
            .map_err(|_| ProviderConfigError::Cipher)?;
        let nonce = Nonce::from(nonce_arr);

        let plaintext = Zeroizing::new(
            cipher
                .decrypt(
                    &nonce,
                    Payload {
                        msg: payload_bytes,
                        aad: &aad,
                    },
                )
                .map_err(|_| ProviderConfigError::Cipher)?,
        );
        deserialize_secrets(&plaintext)
    }
}

#[async_trait::async_trait]
impl ProviderSecretCipher for LocalProviderSecretCipher {
    async fn encrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        secrets: &ProviderSecrets,
    ) -> Result<EncryptedProviderSecrets, ProviderConfigError> {
        self.encrypt_sync(user_id, instance_id, secrets)
    }

    async fn decrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        encrypted: &EncryptedProviderSecrets,
    ) -> Result<ProviderSecrets, ProviderConfigError> {
        self.decrypt_sync(user_id, instance_id, encrypted)
    }
}

/// Cipher supporting both AWS KMS (v1) and local AES-256-GCM (v2).
///
/// Encrypts using AWS KMS whenever configured and falls back to local
/// AES-256-GCM only when KMS is absent; decrypts both versions by dispatching
/// on [`EncryptedProviderSecrets::encryption_version`].
#[derive(Clone)]
pub struct HybridProviderSecretCipher<K> {
    kms: Option<KmsProviderSecretCipher<K>>,
    local: Option<LocalProviderSecretCipher>,
}

impl<K> HybridProviderSecretCipher<K> {
    /// Construct a hybrid cipher from optional KMS and local ciphers.
    #[must_use]
    pub fn new(
        kms: Option<KmsProviderSecretCipher<K>>,
        local: Option<LocalProviderSecretCipher>,
    ) -> Self {
        Self { kms, local }
    }
}

#[async_trait::async_trait]
impl<K: KmsCiphertexts + 'static> ProviderSecretCipher for HybridProviderSecretCipher<K> {
    async fn encrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        secrets: &ProviderSecrets,
    ) -> Result<EncryptedProviderSecrets, ProviderConfigError> {
        if let Some(kms) = &self.kms {
            return kms.encrypt(user_id, instance_id, secrets).await;
        }
        if let Some(local) = &self.local {
            return local.encrypt(user_id, instance_id, secrets).await;
        }
        Err(ProviderConfigError::Cipher)
    }

    async fn decrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        encrypted: &EncryptedProviderSecrets,
    ) -> Result<ProviderSecrets, ProviderConfigError> {
        match encrypted.encryption_version {
            ENCRYPTION_VERSION_KMS => match &self.kms {
                Some(kms) => kms.decrypt(user_id, instance_id, encrypted).await,
                None => Err(ProviderConfigError::Cipher),
            },
            ENCRYPTION_VERSION_LOCAL => match &self.local {
                Some(local) => local.decrypt(user_id, instance_id, encrypted).await,
                None => Err(ProviderConfigError::Cipher),
            },
            _ => Err(ProviderConfigError::Cipher),
        }
    }
}

/// Ephemeral in-memory cipher for unit tests backed by a fresh random AES-256-GCM key.
#[derive(Clone)]
pub struct InMemoryProviderSecretCipher {
    inner: LocalProviderSecretCipher,
}

impl InMemoryProviderSecretCipher {
    /// Construct a new test cipher with a freshly generated 256-bit key.
    #[must_use]
    pub fn new() -> Self {
        let mut key = [0u8; 32];
        rand::rng().fill_bytes(&mut key);
        Self {
            inner: LocalProviderSecretCipher::from_key_bytes(key),
        }
    }
}

impl Default for InMemoryProviderSecretCipher {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl ProviderSecretCipher for InMemoryProviderSecretCipher {
    async fn encrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        secrets: &ProviderSecrets,
    ) -> Result<EncryptedProviderSecrets, ProviderConfigError> {
        self.inner.encrypt(user_id, instance_id, secrets).await
    }

    async fn decrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        encrypted: &EncryptedProviderSecrets,
    ) -> Result<ProviderSecrets, ProviderConfigError> {
        self.inner.decrypt(user_id, instance_id, encrypted).await
    }
}
