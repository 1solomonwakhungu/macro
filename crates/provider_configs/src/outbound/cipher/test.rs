use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use cursor_api_key::cipher::{KmsCiphertexts, KmsCiphertextsError};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::*;

#[derive(Default)]
struct FakeKms {
    entries: Mutex<HashMap<Vec<u8>, (String, HashMap<String, String>, Vec<u8>)>>,
}

#[async_trait::async_trait]
impl KmsCiphertexts for FakeKms {
    async fn encrypt(
        &self,
        encryption_context: HashMap<String, String>,
        plaintext: &[u8],
    ) -> Result<(Vec<u8>, String), KmsCiphertextsError> {
        let key_id = "arn:aws:kms:us-east-1:123456789012:key/test".to_owned();
        let mut blob = b"kms:".to_vec();
        blob.extend_from_slice(plaintext);
        self.entries.lock().unwrap().insert(
            blob.clone(),
            (key_id.clone(), encryption_context, plaintext.to_vec()),
        );
        Ok((blob, key_id))
    }

    async fn decrypt(
        &self,
        kms_key_id: &str,
        ciphertext: &[u8],
        encryption_context: HashMap<String, String>,
    ) -> Result<Zeroizing<Vec<u8>>, KmsCiphertextsError> {
        let entries = self.entries.lock().unwrap();
        let Some((stored_key_id, stored_ctx, plaintext)) = entries.get(ciphertext) else {
            return Err(KmsCiphertextsError);
        };
        if stored_key_id != kms_key_id || stored_ctx != &encryption_context {
            return Err(KmsCiphertextsError);
        }
        Ok(Zeroizing::new(plaintext.clone()))
    }
}

fn sample_secrets() -> ProviderSecrets {
    ProviderSecrets {
        api_key: Some(Zeroizing::new("sk-ant-test-key-1234".to_owned())),
        secret_env_vars: BTreeMap::from([(
            "CUSTOM_SECRET".to_owned(),
            Zeroizing::new("secret-value".to_owned()),
        )]),
    }
}

#[tokio::test]
async fn kms_cipher_binds_ciphertext_to_user_and_instance_and_purpose() {
    let kms = FakeKms::default();
    let cipher = KmsProviderSecretCipher::new(kms);
    let instance_id = Uuid::now_v7();
    let other_instance_id = Uuid::now_v7();
    let secrets = sample_secrets();

    let encrypted = cipher
        .encrypt("macro|alice@example.com", instance_id, &secrets)
        .await
        .unwrap();
    assert_eq!(encrypted.encryption_version, ENCRYPTION_VERSION_KMS);

    let decrypted = cipher
        .decrypt("macro|alice@example.com", instance_id, &encrypted)
        .await
        .unwrap();
    assert_eq!(decrypted, secrets);

    // Copying ciphertext to another user or instance must fail decryption.
    assert!(
        cipher
            .decrypt("macro|bob@example.com", instance_id, &encrypted)
            .await
            .is_err()
    );
    assert!(
        cipher
            .decrypt("macro|alice@example.com", other_instance_id, &encrypted)
            .await
            .is_err()
    );

    // Encryption context includes required purpose and bindings.
    let ctx = kms_encryption_context("macro|alice@example.com", instance_id).unwrap();
    assert_eq!(
        ctx.get("macro:purpose").map(String::as_str),
        Some("provider-config-secret")
    );
    assert_eq!(
        ctx.get("macro_user_id").map(String::as_str),
        Some("macro|alice@example.com")
    );
    assert_eq!(
        ctx.get("instance_id").map(String::as_str),
        Some(instance_id.to_string().as_str())
    );
}

#[tokio::test]
async fn local_aes_gcm_cipher_round_trips_and_enforces_aad_and_fresh_nonces() {
    let cipher = LocalProviderSecretCipher::from_secret("my-self-hosted-secret-key-2026").unwrap();
    let instance_id = Uuid::now_v7();
    let secrets = sample_secrets();

    let enc1 = cipher
        .encrypt("macro|alice@example.com", instance_id, &secrets)
        .await
        .unwrap();
    let enc2 = cipher
        .encrypt("macro|alice@example.com", instance_id, &secrets)
        .await
        .unwrap();

    assert_eq!(enc1.encryption_version, ENCRYPTION_VERSION_LOCAL);
    assert_eq!(enc1.kms_key_id, LOCAL_KEY_ID);
    // Fresh 96-bit random nonce produces distinct ciphertexts every time.
    assert_ne!(enc1.ciphertext, enc2.ciphertext);

    let dec = cipher
        .decrypt("macro|alice@example.com", instance_id, &enc1)
        .await
        .unwrap();
    assert_eq!(dec, secrets);

    // Wrong user, wrong instance, or tampered byte fails AEAD verification.
    assert!(
        cipher
            .decrypt("macro|bob@example.com", instance_id, &enc1)
            .await
            .is_err()
    );
    assert!(
        cipher
            .decrypt("macro|alice@example.com", Uuid::now_v7(), &enc1)
            .await
            .is_err()
    );
    let mut tampered = enc1.clone();
    if let Some(last) = tampered.ciphertext.last_mut() {
        *last ^= 0x01;
    }
    assert!(
        cipher
            .decrypt("macro|alice@example.com", instance_id, &tampered)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn hybrid_cipher_decrypts_both_kms_v1_and_local_v2() {
    let kms_cipher = KmsProviderSecretCipher::new(FakeKms::default());
    let local_cipher = LocalProviderSecretCipher::from_secret("hybrid-local-key").unwrap();
    let instance_id = Uuid::now_v7();
    let secrets = sample_secrets();

    let v1_blob = kms_cipher
        .encrypt("macro|alice@example.com", instance_id, &secrets)
        .await
        .unwrap();
    let v2_blob = local_cipher
        .encrypt("macro|alice@example.com", instance_id, &secrets)
        .await
        .unwrap();

    let hybrid = HybridProviderSecretCipher::new(Some(kms_cipher), Some(local_cipher.clone()));
    // When both KMS and local ciphers are configured, encrypt prefers KMS (v1).
    let preferred = hybrid
        .encrypt("macro|alice@example.com", instance_id, &secrets)
        .await
        .unwrap();
    assert_eq!(preferred.encryption_version, ENCRYPTION_VERSION_KMS);
    assert_eq!(
        hybrid
            .decrypt("macro|alice@example.com", instance_id, &preferred)
            .await
            .unwrap(),
        secrets
    );
    // Still decrypts both existing KMS v1 and local v2 blobs by encryption_version.
    assert_eq!(
        hybrid
            .decrypt("macro|alice@example.com", instance_id, &v1_blob)
            .await
            .unwrap(),
        secrets
    );
    assert_eq!(
        hybrid
            .decrypt("macro|alice@example.com", instance_id, &v2_blob)
            .await
            .unwrap(),
        secrets
    );

    // When KMS is absent, hybrid encrypts with local AES-256-GCM (v2).
    let local_only = HybridProviderSecretCipher::<FakeKms>::new(None, Some(local_cipher));
    let local_enc = local_only
        .encrypt("macro|alice@example.com", instance_id, &secrets)
        .await
        .unwrap();
    assert_eq!(local_enc.encryption_version, ENCRYPTION_VERSION_LOCAL);
    assert_eq!(
        local_only
            .decrypt("macro|alice@example.com", instance_id, &local_enc)
            .await
            .unwrap(),
        secrets
    );
}
