//! Keys, encryption and signatures.
//!
//! A space is the set of objects that one key opens. Contains [`SpaceSecret`], which gives full
//! access to a space, [`SpaceAccess`], the keys that a user has, and [`Blob`], an encrypted and
//! signed [`Version`].
//!
//! The signature is part of the blob, so a blob is valid on any transport. It covers the space ID,
//! so a blob is not valid in another space.

use std::fmt;

use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::Aead};
use hkdf::Hkdf;
use secp256k1::{Keypair, Secp256k1, XOnlyPublicKey, schnorr};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::replica::{Sequence, SlotId, Version};

/// The first byte of each blob. A change to the format of a blob needs a new number.
const FORMAT_VERSION: u8 = 1;
const NONCE_LENGTH: usize = 24;
const HEADER_LENGTH: usize = 1 + 8 + 8 + NONCE_LENGTH;
const SIGNATURE_LENGTH: usize = 64;

/// The highest number of bytes in a blob. The base64 text of such a blob fits in a relay message of
/// 128 KiB.
pub const MAXIMUM_BLOB_LENGTH: usize = 64 * 1024;

/// Identifies a space. It is the public key of the signing key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SpaceId(pub [u8; 32]);

/// Decrypts and encrypts the versions in a space.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadKey(pub [u8; 32]);

/// Gives full access to a space. The other keys are derived from it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceSecret([u8; 32]);

/// Signs blobs. A transport can also use it to sign its own messages for the space.
#[derive(Clone)]
pub struct SigningKey(Keypair);

/// The keys that a user has for a space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpaceAccess {
    /// The user can read, edit, delete and share the objects.
    Editor(SpaceSecret),
    /// The user can only read the objects.
    Viewer {
        /// The space that the read key opens.
        space: SpaceId,
        /// The key that decrypts the objects.
        read_key: ReadKey,
    },
}

/// An encrypted and signed version.
///
/// The bytes are the format version (1), the slot (8), the sequence (8), the nonce (24), the
/// encrypted version, and the signature (64). Numbers are big-endian.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blob(pub Vec<u8>);

/// The reason why a version cannot be encrypted.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    /// The blob would be longer than [`MAXIMUM_BLOB_LENGTH`].
    #[error("The object is too large to share.")]
    TooLarge,
}

/// The reason why a blob cannot be opened.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BlobError {
    /// A newer application wrote the blob.
    #[error("The object has the unknown format version {0}. Update the application to open it.")]
    UnknownFormatVersion(u8),
    /// The blob is too short, or its encrypted part is not a version.
    #[error("The object is damaged.")]
    Malformed,
    /// No editor of the space wrote the blob.
    #[error("The signature of the object is not valid.")]
    InvalidSignature,
    /// The read key does not decrypt the blob.
    #[error("The object cannot be decrypted.")]
    Decryption,
    /// The slot or the sequence of the blob is different from the encrypted version.
    #[error("The header of the object does not agree with its content.")]
    HeaderMismatch,
}

impl SpaceSecret {
    /// Creates the secret of a new space from random bytes, or loads a saved secret.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Returns the bytes to save the secret or to send it to another device.
    pub fn to_bytes(&self) -> [u8; 32] {
        self.0
    }

    /// Derives the ID of the space.
    pub fn derive_space_id(&self) -> SpaceId {
        self.derive_signing_key().space()
    }

    /// Derives the key that signs blobs.
    #[expect(
        clippy::missing_panics_doc,
        reason = "The probability that a derived key is not valid is about 2^-128."
    )]
    pub fn derive_signing_key(&self) -> SigningKey {
        let bytes = self.derive_key(b"otw signing key");
        let key_pair = Keypair::from_seckey_slice(&Secp256k1::signing_only(), &bytes)
            .expect("A derived key is a valid secp256k1 key.");
        SigningKey(key_pair)
    }

    /// Derives the key that decrypts versions.
    pub fn derive_read_key(&self) -> ReadKey {
        ReadKey(self.derive_key(b"otw read key"))
    }

    /// Derives other key material for the application with HKDF-SHA256.
    ///
    /// The purpose separates the results from each other. Purposes that start with `otw` are
    /// reserved for this crate.
    pub fn derive_key(&self, purpose: &[u8]) -> [u8; 32] {
        derive_key_material(&self.0, purpose)
    }

    /// Derives the secret of another space from this secret and additional secrets.
    ///
    /// The result depends on the order of the additional secrets. A device needs this secret and
    /// all additional secrets to derive the result. An application can therefore replace the keys
    /// of many spaces when it sends one additional secret to the devices that keep their access.
    #[must_use]
    pub fn combine_secrets(&self, additional_secrets: impl IntoIterator<Item = [u8; 32]>) -> Self {
        let mut material = self.0.to_vec();
        material.extend(additional_secrets.into_iter().flatten());
        Self(derive_key_material(&material, b"otw combined secret"))
    }
}

/// Derives a key with HKDF-SHA256. The purpose separates the results from each other.
pub(crate) fn derive_key_material(material: &[u8], purpose: &[u8]) -> [u8; 32] {
    let mut key = [0; 32];
    Hkdf::<Sha256>::new(None, material)
        .expand(purpose, &mut key)
        .expect("HKDF-SHA256 supports an output of 32 bytes.");
    key
}

impl SigningKey {
    /// Returns the space that this key signs for.
    pub fn space(&self) -> SpaceId {
        SpaceId(self.0.x_only_public_key().0.serialize())
    }

    /// Signs a 32-byte digest with a BIP-340 signature.
    pub fn sign_digest(&self, digest: [u8; 32]) -> [u8; SIGNATURE_LENGTH] {
        Secp256k1::signing_only()
            .sign_schnorr_no_aux_rand(&digest, &self.0)
            .to_byte_array()
    }
}

impl SpaceAccess {
    /// Returns the ID of the space that the keys open.
    pub fn derive_space_id(&self) -> SpaceId {
        match self {
            Self::Editor(secret) => secret.derive_space_id(),
            Self::Viewer { space, .. } => *space,
        }
    }

    /// Returns the key that decrypts the objects.
    pub fn derive_read_key(&self) -> ReadKey {
        match self {
            Self::Editor(secret) => secret.derive_read_key(),
            Self::Viewer { read_key, .. } => read_key.clone(),
        }
    }

    /// Returns the access that a user can give to another person for viewing.
    #[must_use]
    pub fn to_viewer(&self) -> Self {
        Self::Viewer {
            space: self.derive_space_id(),
            read_key: self.derive_read_key(),
        }
    }
}

impl Blob {
    /// Reads the slot and the sequence without a check of the signature. Returns `None` if the blob
    /// is too short.
    pub fn read_position(&self) -> Option<(SlotId, Sequence)> {
        let slot = self.0.get(1..9)?.try_into().ok()?;
        let sequence = self.0.get(9..17)?.try_into().ok()?;
        Some((
            SlotId(u64::from_be_bytes(slot)),
            Sequence(u64::from_be_bytes(sequence)),
        ))
    }
}

/// Encrypts and signs a version. The nonce must be random and must not be used again.
///
/// # Errors
///
/// Returns the `TooLarge` variant of [`SealError`] if the blob would be longer than
/// [`MAXIMUM_BLOB_LENGTH`].
#[expect(
    clippy::missing_panics_doc,
    reason = "The serialization of a version to memory cannot fail."
)]
pub fn seal_version(
    secret: &SpaceSecret,
    version: &Version,
    nonce: [u8; NONCE_LENGTH],
) -> Result<Blob, SealError> {
    let plaintext = postcard::to_stdvec(version).expect("A version can always be serialized.");
    let ciphertext = create_cipher(&secret.derive_read_key())
        .encrypt(&XNonce::from(nonce), plaintext.as_slice())
        .map_err(|_| SealError::TooLarge)?;
    let mut bytes = Vec::with_capacity(HEADER_LENGTH + ciphertext.len() + SIGNATURE_LENGTH);
    bytes.push(FORMAT_VERSION);
    bytes.extend(version.slot.0.to_be_bytes());
    bytes.extend(version.sequence.0.to_be_bytes());
    bytes.extend(nonce);
    bytes.extend(ciphertext);
    let signing_key = secret.derive_signing_key();
    let digest = calculate_digest(signing_key.space(), &bytes);
    bytes.extend(signing_key.sign_digest(digest));
    if bytes.len() > MAXIMUM_BLOB_LENGTH {
        return Err(SealError::TooLarge);
    }
    Ok(Blob(bytes))
}

/// Encrypts and signs a version that another space already contains.
///
/// The nonce is derived from the version and the read key. All devices that copy the same version
/// therefore create the same blob, and the store contains it once.
///
/// # Errors
///
/// Returns the `TooLarge` variant of [`SealError`] if the blob would be longer than
/// [`MAXIMUM_BLOB_LENGTH`].
#[expect(
    clippy::missing_panics_doc,
    reason = "The serialization of a version to memory cannot fail."
)]
pub fn seal_copied_version(secret: &SpaceSecret, version: &Version) -> Result<Blob, SealError> {
    let mut material = secret.derive_read_key().0.to_vec();
    material.extend(postcard::to_stdvec(version).expect("A version can always be serialized."));
    let key = derive_key_material(&material, b"otw copy nonce");
    let nonce = key.first_chunk().expect("A key is longer than a nonce.");
    seal_version(secret, version, *nonce)
}

/// Checks the signature of a blob and decrypts it.
///
/// # Errors
///
/// Returns a [`BlobError`] if an editor of this space did not write the blob, or if the application
/// cannot read its format.
pub fn open_blob(access: &SpaceAccess, blob: &Blob) -> Result<Version, BlobError> {
    let (signed_bytes, signature) = blob
        .0
        .split_last_chunk::<SIGNATURE_LENGTH>()
        .ok_or(BlobError::Malformed)?;
    // The signature has the same position in all format versions. A store without the signing key
    // can therefore not cause a message that asks the user to update.
    verify_signature(access.derive_space_id(), signed_bytes, signature)?;
    let format_version = *signed_bytes.first().ok_or(BlobError::Malformed)?;
    if format_version != FORMAT_VERSION {
        return Err(BlobError::UnknownFormatVersion(format_version));
    }
    let (header, ciphertext) = signed_bytes
        .split_at_checked(HEADER_LENGTH)
        .ok_or(BlobError::Malformed)?;
    let nonce = header
        .last_chunk::<NONCE_LENGTH>()
        .ok_or(BlobError::Malformed)?;
    let plaintext = create_cipher(&access.derive_read_key())
        .decrypt(&XNonce::from(*nonce), ciphertext)
        .map_err(|_| BlobError::Decryption)?;
    let version: Version = postcard::from_bytes(&plaintext).map_err(|_| BlobError::Malformed)?;
    let agrees_with_header = blob.read_position() == Some((version.slot, version.sequence))
        && version.based_on.get(&version.slot) == Some(&version.sequence);
    if agrees_with_header {
        Ok(version)
    } else {
        Err(BlobError::HeaderMismatch)
    }
}

fn create_cipher(read_key: &ReadKey) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(&read_key.0.into())
}

/// Calculates the digest that the signature of a blob applies to.
///
/// The first bytes are fixed, so that a signature for a transport message is never valid for a
/// blob.
fn calculate_digest(space: SpaceId, signed_bytes: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"otw blob")
        .chain_update(space.0)
        .chain_update(signed_bytes)
        .finalize()
        .into()
}

fn verify_signature(
    space: SpaceId,
    signed_bytes: &[u8],
    signature: &[u8; SIGNATURE_LENGTH],
) -> Result<(), BlobError> {
    let public_key =
        XOnlyPublicKey::from_slice(&space.0).map_err(|_| BlobError::InvalidSignature)?;
    let signature =
        schnorr::Signature::from_slice(signature).map_err(|_| BlobError::InvalidSignature)?;
    let digest = calculate_digest(space, signed_bytes);
    Secp256k1::verification_only()
        .verify_schnorr(&signature, &digest, &public_key)
        .map_err(|_| BlobError::InvalidSignature)
}

// The keys must not appear in a log, so their debug text does not contain them.

impl fmt::Debug for SpaceSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("SpaceSecret(..)")
    }
}

impl fmt::Debug for ReadKey {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("ReadKey(..)")
    }
}

impl fmt::Debug for SigningKey {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "SigningKey({:?})", self.space())
    }
}

impl fmt::Debug for Blob {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(
            formatter,
            "Blob({:?}, {} bytes)",
            self.read_position(),
            self.0.len()
        )
    }
}

#[cfg(test)]
mod tests {
    //! The tests seal one example version and open the blob.

    use std::{collections::BTreeMap, fmt::Write};

    use crate::replica::{Content, ObjectId, Sequence, SlotId, Version};
    use crate::space::{
        Blob, BlobError, MAXIMUM_BLOB_LENGTH, ReadKey, SealError, SigningKey, SpaceAccess, SpaceId,
        SpaceSecret, derive_key_material, open_blob, seal_copied_version, seal_version,
    };

    fn create_version() -> Version {
        Version {
            object: ObjectId([7; 16]),
            slot: SlotId(0x0102_0304_0506_0708),
            sequence: Sequence(1_800_000_000),
            based_on: BTreeMap::from([
                (SlotId(5), Sequence(1_700_000_000)),
                (SlotId(0x0102_0304_0506_0708), Sequence(1_800_000_000)),
            ]),
            content: Content::Value(b"Italy".to_vec()),
        }
    }

    fn create_secret() -> SpaceSecret {
        SpaceSecret::from_bytes([3; 32])
    }

    fn seal_example() -> Blob {
        seal_version(&create_secret(), &create_version(), [9; 24]).unwrap()
    }

    /// Signs changed bytes with the correct key, like a malicious editor or a newer application.
    fn sign_again(mut bytes: Vec<u8>) -> Blob {
        bytes.truncate(bytes.len() - super::SIGNATURE_LENGTH);
        let key = create_secret().derive_signing_key();
        let signature = key.sign_digest(super::calculate_digest(key.space(), &bytes));
        bytes.extend(signature);
        Blob(bytes)
    }

    fn format_hexadecimal(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut text, byte| {
            write!(text, "{byte:02x}").unwrap();
            text
        })
    }

    /// A change to the format makes the blobs of existing users unreadable, so the bytes must stay the
    /// same.
    #[test]
    fn the_blob_format_is_fixed() {
        assert_eq!(
            format_hexadecimal(&create_secret().derive_space_id().0),
            "a9d27eddfc06e203c4245f0168bd7b5872cc27d0b3ad3d15dda393469ce5e5fc"
        );
        assert_eq!(
            format_hexadecimal(&seal_example().0),
            "010102030405060708000000006b49d2000909090909090909090909090909090909090909090909\
             0930988b2c01a2b12e85de3f9ed77fdcaad445a4aa3a1f6e34b900845daba05d235112752039bd02\
             ba8d427fba76b35ce68af56f59a9f8042991319de2a144997aa493e95ea784b9186a8f177bcbda3f\
             412214fdd17845709477908e3a24d23333e5bb1bcd84e11361f11bf7d80d497f53839832a97e9bfb\
             89836281543a122e070a812858fd7a15467570"
        );
    }

    /// Another combination would make the existing objects of a user unreadable.
    #[test]
    fn a_combined_secret_depends_on_each_secret_and_their_order() {
        let secret = create_secret();
        let combinations = [
            secret.combine_secrets([]),
            secret.combine_secrets([[1; 32]]),
            secret.combine_secrets([[1; 32], [2; 32]]),
            secret.combine_secrets([[2; 32], [1; 32]]),
            SpaceSecret::from_bytes([4; 32]).combine_secrets([[1; 32]]),
            secret,
        ];
        for (index, first) in combinations.iter().enumerate() {
            for second in &combinations[index + 1..] {
                assert_ne!(first, second);
            }
        }
        assert_eq!(
            format_hexadecimal(&combinations[2].derive_space_id().0),
            "08d026b740dfa0fdd14bd6e037a1c62670a8890a8e5ac99a59e776908cca4f55"
        );
    }

    /// Devices that copy a version create one blob, and another content has another nonce.
    #[test]
    fn copied_versions_have_the_same_blob_on_each_device() {
        let version = create_version();
        let blob = seal_copied_version(&create_secret(), &version).unwrap();
        assert_eq!(
            seal_copied_version(&create_secret(), &version),
            Ok(blob.clone())
        );
        assert_eq!(
            open_blob(&SpaceAccess::Editor(create_secret()), &blob),
            Ok(version.clone())
        );
        let mut edited = version;
        edited.content = Content::Deletion;
        let edited = seal_copied_version(&create_secret(), &edited).unwrap();
        assert_ne!(
            blob.0[super::HEADER_LENGTH - super::NONCE_LENGTH..super::HEADER_LENGTH],
            edited.0[super::HEADER_LENGTH - super::NONCE_LENGTH..super::HEADER_LENGTH]
        );
    }

    /// The read key of a viewer opens the versions of the editor.
    #[test]
    fn an_editor_and_a_viewer_open_the_same_version() {
        let editor = SpaceAccess::Editor(create_secret());
        let viewer = editor.to_viewer();
        assert_eq!(viewer.derive_space_id(), editor.derive_space_id());
        for access in [editor, viewer] {
            assert_eq!(open_blob(&access, &seal_example()), Ok(create_version()));
        }
    }

    /// The signature covers all bytes of a blob.
    #[test]
    fn each_changed_byte_is_detected() {
        let access = SpaceAccess::Editor(create_secret());
        let blob = seal_example();
        for index in 0..blob.0.len() {
            let mut changed = blob.clone();
            changed.0[index] ^= 1;
            assert_eq!(
                open_blob(&access, &changed),
                Err(BlobError::InvalidSignature)
            );
        }
    }

    /// A truncated blob is an error and does not cause a panic.
    #[test]
    fn truncated_blobs_are_rejected() {
        let access = SpaceAccess::Editor(create_secret());
        let blob = seal_example();
        for length in 0..blob.0.len() {
            assert!(open_blob(&access, &Blob(blob.0[..length].to_vec())).is_err());
        }
        // A signature over too few bytes does not cause a panic.
        for length in super::SIGNATURE_LENGTH..super::HEADER_LENGTH + super::SIGNATURE_LENGTH {
            let short = sign_again(blob.0[..length].to_vec());
            assert!(open_blob(&access, &short).is_err());
        }
    }

    /// A blob with a valid signature can still have an unknown format or a wrong header.
    #[test]
    fn unknown_formats_and_wrong_headers_are_reported() {
        let access = SpaceAccess::Editor(create_secret());
        let mut newer = seal_example().0;
        newer[0] = 2;
        assert_eq!(
            open_blob(&access, &sign_again(newer)),
            Err(BlobError::UnknownFormatVersion(2))
        );
        // The last byte of the slot and the last byte of the sequence.
        for index in [8, 16] {
            let mut moved = seal_example().0;
            moved[index] ^= 1;
            assert_eq!(
                open_blob(&access, &sign_again(moved)),
                Err(BlobError::HeaderMismatch)
            );
        }
    }

    /// The signature covers the space ID.
    #[test]
    fn a_blob_is_not_valid_in_another_space() {
        let other = SpaceAccess::Editor(SpaceSecret::from_bytes([4; 32]));
        assert_eq!(
            open_blob(&other, &seal_example()),
            Err(BlobError::InvalidSignature)
        );
    }

    /// A viewer has the read key and can encrypt, but has no signing key for the space.
    #[test]
    fn a_blob_with_the_signature_of_another_key_is_rejected() {
        let access = SpaceAccess::Editor(create_secret());
        let mut bytes = seal_example().0;
        bytes.truncate(bytes.len() - super::SIGNATURE_LENGTH);
        let other_key = SpaceSecret::from_bytes([4; 32]).derive_signing_key();
        let digest = super::calculate_digest(create_secret().derive_space_id(), &bytes);
        bytes.extend(other_key.sign_digest(digest));
        assert_eq!(
            open_blob(&access, &Blob(bytes)),
            Err(BlobError::InvalidSignature)
        );
    }

    /// A blob cannot be longer than the limit.
    #[test]
    fn large_versions_are_rejected() {
        let mut version = create_version();
        version.content = Content::Value(vec![0; MAXIMUM_BLOB_LENGTH]);
        assert_eq!(
            seal_version(&create_secret(), &version, [9; 24]),
            Err(SealError::TooLarge)
        );
    }

    /// Keys do not appear in the debug text.
    #[test]
    fn debug_text_contains_no_keys() {
        let access = SpaceAccess::Editor(create_secret());
        assert_eq!(format!("{access:?}"), "Editor(SpaceSecret(..))");
        assert!(format!("{:?}", access.to_viewer()).ends_with("read_key: ReadKey(..) }"));
    }

    /// Both kinds of access have the same space ID and read key, and only an editor can sign.
    #[test]
    fn a_secret_determines_the_space_and_the_keys() {
        let secret = create_secret();
        assert_eq!(SpaceSecret::from_bytes(secret.to_bytes()), secret);
        let space: SpaceId = secret.derive_space_id();
        let key: SigningKey = secret.derive_signing_key();
        assert_eq!(key.space(), space);
        let read_key: ReadKey = secret.derive_read_key();
        assert_eq!(
            SpaceAccess::Editor(secret.clone()).derive_read_key(),
            read_key
        );
        assert_eq!(
            secret.derive_key(b"otw read key"),
            derive_key_material(&secret.to_bytes(), b"otw read key")
        );
        assert_ne!(secret.derive_key(b"application"), read_key.0);
    }

    /// The slot and the sequence can be read without the keys.
    #[test]
    fn the_position_of_a_blob_is_readable() {
        let version = create_version();
        assert_eq!(
            seal_example().read_position(),
            Some((version.slot, version.sequence))
        );
    }
}
