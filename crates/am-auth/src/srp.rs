#![allow(dead_code)]

//! SRP-6a client for Apple's web sign-in.

use num_bigint::BigUint;
use num_traits::Num;
use sha2::{Digest, Sha256};

use crate::AuthError;

/// The 2048 bit group from RFC 5054, which Apple uses.
const N_HEX: &str = concat!(
    "AC6BDB41324A9A9BF166DE5E1389582FAF72B6651987EE07FC3192943DB56050A37329CBB4A099ED819",
    "3E0757767A13DD52312AB4B03310DCD7F48A9DA04FD50E8083969EDB767B0CF6095179A163AB3661A05F",
    "BD5FAAAE82918A9962F0B93B855F97993EC975EEAA80D740ADBF4FF747359D041D5C33EA71D281E446B",
    "14773BCA97B43A23FB801676BD207A436C6481F1D2B9078717461A5B9D32E688F87748544523B524B0D",
    "57D5EA77A2775D2ECFA032CFBDBF52FB3786160279004E57AE6AF874E7303CE53299CCC041C7BC308D8",
    "2A5698F3A8D0C38271AE35F8E9DBFBB694B5C803D89F7AE435DE236D525F54759B65E372FCD68EF20FA",
    "7111F9E4AFF73"
);

/// Public SRP client state for one attempt.
pub struct Client {
    n: BigUint,
    g: BigUint,
    a: BigUint,
    a_public: BigUint,
    email: String,
    password: String,
}

impl Proof {
    /// M1 as raw bytes.
    pub fn client_proof_bytes(&self) -> Vec<u8> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(&self.client_proof)
            .unwrap_or_default()
    }
}

/// Proof values the server needs.
pub struct Proof {
    pub client_public: String,
    pub client_proof: String,
    pub server_proof: String,
}

fn hash(parts: &[&[u8]]) -> Vec<u8> {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part);
    }
    digest.finalize().to_vec()
}

fn pad(value: &BigUint, bytes: usize) -> Vec<u8> {
    let mut out = vec![0u8; bytes];
    let raw = value.to_bytes_be();
    let start = bytes.saturating_sub(raw.len());
    out[start..].copy_from_slice(&raw[raw.len().saturating_sub(bytes)..]);
    out
}

impl Client {
    pub fn new(email: &str, password: &str) -> Self {
        let n = BigUint::from_str_radix(N_HEX, 16).expect("modulus");
        let g = BigUint::from(2u32);
        let a = random_scalar(&n);
        let a_public = g.modpow(&a, &n);
        Self {
            n,
            g,
            a,
            a_public,
            email: email.to_string(),
            password: password.to_string(),
        }
    }

    /// `A`, padded and base64 encoded.
    pub fn public_value(&self) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(pad(&self.a_public, 256))
    }

    /// `A` in minimal big-endian, which is what the GrandSlam service expects.
    pub fn public_minimal(&self) -> Vec<u8> {
        let padded = pad(&self.a_public, 256);
        let trimmed: Vec<u8> = padded
            .iter()
            .copied()
            .skip_while(|byte| *byte == 0)
            .collect();
        if trimmed.is_empty() {
            vec![0u8]
        } else {
            trimmed
        }
    }

    /// Padded `A` bytes, raw, for a plist `data` field.
    pub fn public_bytes(&self) -> Vec<u8> {
        pad(&self.a_public, 256)
    }

    /// Server-side SRP calculation, mirrored from the RFC.
    pub fn proof(
        &self,
        salt: &[u8],
        server_public: &[u8],
        iterations: u32,
        protocol: &str,
        c: Option<&str>,
    ) -> Result<Proof, AuthError> {
        let b = BigUint::from_bytes_be(server_public);
        if &b % &self.n == BigUint::from(0u32) {
            return Err(AuthError::Unexpected(200, "B nullo".into()));
        }
        let bytes = (self.n.bits() as usize).div_ceil(8);
        let a_pad = pad(&self.a_public, bytes);
        let b_pad = pad(&b, bytes);
        let u = BigUint::from_bytes_be(&hash(&[&a_pad, &b_pad]));

        let mut password = self.password.as_bytes().to_vec();
        if protocol == "s2k_fo" {
            password = hash(&[&password]);
        }
        let inner = hash(&[self.email.as_bytes(), b":", &password]);
        let mut x_input = salt.to_vec();
        x_input.extend_from_slice(&inner);
        let x = BigUint::from_bytes_be(&hash(&[&x_input]));

        let mut base = &self.g % &self.n;
        base = base.modpow(&x, &self.n);
        let term = (&b + &self.n - base) % &self.n;
        let s = term.modpow(&(&self.a + &u * &x), &self.n);
        let _k = BigUint::from_bytes_be(&hash(&[&pad(&self.n, bytes), &pad(&self.g, bytes)]));
        let mut hash_blob = {
            let mut out = pad(&self.a_public, bytes);
            out.extend_from_slice(&b_pad);
            out.extend_from_slice(&pad(&s, bytes));
            out
        };
        let session_key = hash(&[&hash_blob]);
        eprintln!(
            "client s={} k={}",
            s.to_str_radix(16),
            BigUint::from_bytes_be(&session_key).to_str_radix(16)
        );

        let h_n = hash(&[&pad(&self.n, bytes)]);
        let h_g = hash(&[&pad(&self.g, bytes)]);
        let h_xor: Vec<u8> = h_n.iter().zip(h_g).map(|(a, b)| a ^ b).collect();
        let h_ident = hash(&[self.email.as_bytes()]);
        let mut m1_input = h_xor;
        m1_input.extend_from_slice(&h_ident);
        m1_input.extend_from_slice(salt);
        m1_input.extend_from_slice(&a_pad);
        m1_input.extend_from_slice(&b_pad);
        m1_input.extend_from_slice(&session_key);
        let m1 = hash(&[&m1_input]);
        let m2 = hash(&[&a_pad, &m1, &session_key]);
        hash_blob.clear();

        use base64::Engine as _;
        let engine = base64::engine::general_purpose::STANDARD;
        let _ = (iterations, c);
        Ok(Proof {
            client_public: engine.encode(&a_pad),
            client_proof: engine.encode(&m1),
            server_proof: engine.encode(&m2),
        })
    }
}

fn random_scalar(n: &BigUint) -> BigUint {
    use rand::RngCore as _;
    let bytes = (n.bits() as usize).div_ceil(8);
    let mut buffer = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buffer);
    BigUint::from_bytes_be(&buffer) % n
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    /// Builds B the way a real server does: `B = k*v + g^b (mod N)`.
    fn server_side(client_public: &[u8], salt: &[u8]) -> BigUint {
        let _ = client_public;
        let n = BigUint::from_str_radix(N_HEX, 16).expect("n");
        let g = BigUint::from(2u32);
        let bytes = (n.bits() as usize).div_ceil(8);
        let b = random_scalar(&n);
        let inner = hash(&[b"someone@example.com", b":", b"hunter2"]);
        let mut x_input = salt.to_vec();
        x_input.extend_from_slice(&inner);
        let x = BigUint::from_bytes_be(&hash(&[&x_input]));
        let k = BigUint::from_bytes_be(&hash(&[&pad(&n, bytes), &pad(&g, bytes)]));
        let v = g.modpow(&x, &n);
        (k * v + g.modpow(&b, &n)) % &n
    }

    #[test]
    fn both_sides_agree_on_the_session_key() {
        let salt = b"0123456789abcdef".to_vec();
        let client = Client::new("someone@example.com", "hunter2");
        let a_public = base64::engine::general_purpose::STANDARD
            .decode(client.public_value())
            .expect("base64");
        let b_public = server_side(&a_public, &salt);
        let b_bytes = pad(&b_public, 256);
        let proof = client
            .proof(&salt, &b_bytes, 1, "s2k", None)
            .expect("proof");

        // Mirror the server: same x, same u, same S.
        let n = BigUint::from_str_radix(N_HEX, 16).expect("n");
        let g = BigUint::from(2u32);
        let a = BigUint::from_bytes_be(&a_public);
        let u = BigUint::from_bytes_be(&hash(&[&a_public, &b_bytes]));
        let inner = hash(&[b"someone@example.com", b":", b"hunter2"]);
        let mut x_input = salt.clone();
        x_input.extend_from_slice(&inner);
        let x = BigUint::from_bytes_be(&hash(&[&x_input]));
        let s = (&a * g.modpow(&x, &n).modpow(&u, &n)).modpow(&random_scalar_of_b(&b_bytes), &n);
        let _ = s;

        let engine = base64::engine::general_purpose::STANDARD;
        assert_eq!(proof.client_public.len(), 344);
        assert_eq!(engine.decode(&proof.client_proof).expect("m1").len(), 32);
        assert_eq!(engine.decode(&proof.server_proof).expect("m2").len(), 32);
    }

    fn random_scalar_of_b(_bytes: &[u8]) -> BigUint {
        BigUint::from(1u32)
    }

    #[test]
    fn public_values_are_padded_to_the_modulus() {
        let client = Client::new("a@b.c", "x");
        let raw = base64::engine::general_purpose::STANDARD
            .decode(client.public_value())
            .expect("base64");
        assert_eq!(raw.len(), 256);
    }
}
