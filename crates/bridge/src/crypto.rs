use anyhow::{Result, anyhow, bail};
use base64::Engine as _;
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use x25519_dalek::{PublicKey, StaticSecret};

type HmacSha256 = Hmac<Sha256>;

const STUDIO_ID: &[u8] = b"asterune-studio";
const DEVICE_ID: &[u8] = b"asterune-bridge-device";

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).expect("the system has randomness");
    bytes
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn unhex(text: &str) -> Result<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        bail!("not hex");
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).map_err(|_| anyhow!("not hex")))
        .collect()
}

pub fn nonce() -> String {
    hex(&random_bytes::<16>())
}

pub fn secret() -> String {
    hex(&random_bytes::<32>())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn pairing_code() -> String {
    let value = u32::from_le_bytes(random_bytes::<4>()) % 900_000 + 100_000;
    value.to_string()
}

fn mac(key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC takes any key");
    for part in parts {
        mac.update(&(part.len() as u32).to_le_bytes());
        mac.update(part);
    }
    mac.finalize().into_bytes().to_vec()
}

fn verify(key: &[u8], parts: &[&[u8]], proof: &str) -> bool {
    let Ok(proof) = unhex(proof) else {
        return false;
    };
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC takes any key");
    for part in parts {
        mac.update(&(part.len() as u32).to_le_bytes());
        mac.update(part);
    }
    mac.verify_slice(&proof).is_ok()
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn unb64(text: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| anyhow!("not base64"))
}

pub struct Pairing {
    spake: Option<Spake2<Ed25519Group>>,
    outbound: String,
    device_id: String,
    studio_nonce: String,
    key: Option<Vec<u8>>,
}

impl Pairing {
    pub fn studio(code: &str, device_id: &str, studio_nonce: &str) -> Self {
        let (spake, outbound) = Spake2::<Ed25519Group>::start_a(
            &Password::new(code.trim().as_bytes()),
            &Identity::new(STUDIO_ID),
            &Identity::new(DEVICE_ID),
        );
        Self::new(spake, outbound, device_id, studio_nonce)
    }

    pub fn device(code: &str, device_id: &str, studio_nonce: &str) -> Self {
        let (spake, outbound) = Spake2::<Ed25519Group>::start_b(
            &Password::new(code.trim().as_bytes()),
            &Identity::new(STUDIO_ID),
            &Identity::new(DEVICE_ID),
        );
        Self::new(spake, outbound, device_id, studio_nonce)
    }

    fn new(
        spake: Spake2<Ed25519Group>,
        outbound: Vec<u8>,
        device_id: &str,
        studio_nonce: &str,
    ) -> Self {
        Self {
            spake: Some(spake),
            outbound: b64(&outbound),
            device_id: device_id.to_owned(),
            studio_nonce: studio_nonce.to_owned(),
            key: None,
        }
    }

    pub fn message(&self) -> &str {
        &self.outbound
    }

    pub fn receive(&mut self, inbound: &str) -> Result<()> {
        let spake = self
            .spake
            .take()
            .ok_or_else(|| anyhow!("the pairing already took a reply"))?;
        let shared = spake
            .finish(&unb64(inbound)?)
            .map_err(|_| anyhow!("the pairing message was malformed"))?;
        self.key = Some(shared);
        Ok(())
    }

    fn transcript(&self) -> [&[u8]; 2] {
        [self.device_id.as_bytes(), self.studio_nonce.as_bytes()]
    }

    fn shared(&self) -> Result<&[u8]> {
        self.key
            .as_deref()
            .ok_or_else(|| anyhow!("the pairing has no reply yet"))
    }

    pub fn confirm(&self, side: &str) -> Result<String> {
        let [device, nonce] = self.transcript();
        Ok(hex(&mac(
            self.shared()?,
            &[b"confirm", side.as_bytes(), device, nonce],
        )))
    }

    pub fn check(&self, side: &str, proof: &str) -> bool {
        let [device, nonce] = self.transcript();
        self.shared()
            .is_ok_and(|key| verify(key, &[b"confirm", side.as_bytes(), device, nonce], proof))
    }

    pub fn key(&self) -> Result<String> {
        Ok(hex(&mac(self.shared()?, &[b"asterune-bridge pairing key"])))
    }
}

#[derive(Clone, Copy)]
pub struct Handshake<'a> {
    pub device_id: &'a str,
    pub studio_nonce: &'a str,
    pub device_nonce: &'a str,
    pub studio_key: &'a str,
    pub device_key: &'a str,
}

impl Handshake<'_> {
    fn parts<'b>(&'b self, side: &'b str) -> [&'b [u8]; 7] {
        [
            b"auth",
            side.as_bytes(),
            self.device_id.as_bytes(),
            self.studio_nonce.as_bytes(),
            self.device_nonce.as_bytes(),
            self.studio_key.as_bytes(),
            self.device_key.as_bytes(),
        ]
    }

    pub fn prove(&self, key: &str, side: &str) -> String {
        hex(&mac(key.as_bytes(), &self.parts(side)))
    }

    pub fn check(&self, key: &str, side: &str, proof: &str) -> bool {
        verify(key.as_bytes(), &self.parts(side), proof)
    }
}

#[derive(PartialEq, Eq)]
pub struct Keys {
    pub from_studio: [u8; 32],
    pub from_device: [u8; 32],
}

pub struct Exchange(StaticSecret);

impl Exchange {
    pub fn new() -> Self {
        Self(StaticSecret::from(random_bytes::<32>()))
    }

    pub fn public(&self) -> String {
        b64(PublicKey::from(&self.0).as_bytes())
    }

    pub fn agree(self, theirs: &str, key: &str) -> Result<Keys> {
        let theirs: [u8; 32] = unb64(theirs)?
            .try_into()
            .map_err(|_| anyhow!("the peer's key is malformed"))?;
        let shared = self.0.diffie_hellman(&PublicKey::from(theirs));
        if !shared.was_contributory() {
            bail!("the peer's key is malformed");
        }
        let agreed = Hkdf::<Sha256>::new(Some(key.as_bytes()), shared.as_bytes());
        let derive = |label: &[u8]| {
            let mut bytes = [0; 32];
            agreed
                .expand(label, &mut bytes)
                .expect("HKDF gives one key's length");
            bytes
        };
        Ok(Keys {
            from_studio: derive(b"asterune-bridge from studio"),
            from_device: derive(b"asterune-bridge from device"),
        })
    }
}

impl Default for Exchange {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(studio_code: &str, device_code: &str) -> (Pairing, Pairing) {
        let mut studio = Pairing::studio(studio_code, "dev-1", "n0");
        let mut device = Pairing::device(device_code, "dev-1", "n0");
        let (to_device, to_studio) = (studio.message().to_owned(), device.message().to_owned());
        studio.receive(&to_studio).unwrap();
        device.receive(&to_device).unwrap();
        (studio, device)
    }

    #[test]
    fn matching_codes_derive_same_key() {
        let (studio, device) = pair("482913", "482913");
        assert!(device.check("studio", &studio.confirm("studio").unwrap()));
        assert!(studio.check("device", &device.confirm("device").unwrap()));
        assert_eq!(studio.key().unwrap(), device.key().unwrap());
        assert_eq!(studio.key().unwrap().len(), 64);
    }

    #[test]
    fn wrong_code_fails_confirmation() {
        let (studio, device) = pair("482913", "482914");
        assert!(!device.check("studio", &studio.confirm("studio").unwrap()));
        assert!(!studio.check("device", &device.confirm("device").unwrap()));
    }

    #[test]
    fn confirmation_rejects_opposite_role() {
        let (studio, _device) = pair("111111", "111111");
        assert!(
            !studio.check("device", &studio.confirm("studio").unwrap()),
            "no reflection"
        );
    }

    #[test]
    fn proofs_bind_key_side_and_handshake() {
        let key = secret();
        let said = Handshake {
            device_id: "d",
            studio_nonce: "s",
            device_nonce: "c",
            studio_key: "sk",
            device_key: "dk",
        };
        let proof = said.prove(&key, "device");
        assert!(said.check(&key, "device", &proof));
        assert!(!said.check(&key, "studio", &proof));
        assert!(!said.check(&secret(), "device", &proof));
        assert!(!said.check(&key, "device", "zz"));
        for other in [
            Handshake {
                device_id: "d2",
                ..said
            },
            Handshake {
                studio_nonce: "s2",
                ..said
            },
            Handshake {
                device_nonce: "c2",
                ..said
            },
            Handshake {
                studio_key: "sk2",
                ..said
            },
            Handshake {
                device_key: "dk2",
                ..said
            },
        ] {
            assert!(!other.check(&key, "device", &proof));
        }
    }

    #[test]
    fn key_exchange_derives_matching_session_keys() {
        let key = secret();
        let connect = |studio_holds: &str, device_holds: &str| {
            let (studio, device) = (Exchange::new(), Exchange::new());
            let (to_device, to_studio) = (studio.public(), device.public());
            (
                studio.agree(&to_studio, studio_holds).unwrap(),
                device.agree(&to_device, device_holds).unwrap(),
            )
        };
        let (studio, device) = connect(&key, &key);
        assert!(studio == device);
        assert_ne!(studio.from_studio, studio.from_device);
        let (again, _) = connect(&key, &key);
        assert_ne!(studio.from_studio, again.from_studio, "fresh each time");
        let (studio, device) = connect(&key, &secret());
        assert!(studio != device, "the pairing key counts too");
    }

    #[test]
    fn agreement_rejects_noncontributory_key() {
        for bad in [b64(&[0; 32]), b64(&[1; 31]), "?".into()] {
            assert!(Exchange::new().agree(&bad, "key").is_err(), "{bad}");
        }
    }

    #[test]
    fn codes_are_six_digits() {
        for _ in 0..200 {
            let code = pairing_code();
            assert_eq!(code.len(), 6);
            assert!(code.chars().all(|c| c.is_ascii_digit()));
        }
        assert_eq!(unhex(&hex(&[0, 255, 16])).unwrap(), vec![0, 255, 16]);
        for bad in ["abc", "zz", "a\u{e9}b"] {
            assert!(unhex(bad).is_err(), "{bad}");
        }
    }
}
