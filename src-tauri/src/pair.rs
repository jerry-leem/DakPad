//! Commit-then-reveal 계산: 연결 시작 시점의 커밋과 양쪽 화면의 6자리 비교 코드.
//!
//! 프로토콜: A(연결 시작)가 `commit(nonce_a)` 를 먼저 보내고, B가 `nonce_b` 를 보낸다.
//! A가 `nonce_a` 를 공개하면 B는 `verify(commitment, nonce_a)` 로 확인한다.
//! 그 뒤 양쪽이 같은 `code(...)` 를 계산해 화면에 같은 6자리 숫자를 보여준다.
//!
//! 모든 해시는 용도별 고정 접두 문자열로 도메인을 분리하고,
//! 가변 길이 입력(cert_a, cert_b, exporter)에는 길이(u64 big-endian)를 앞에 붙인다.

use sha2::{Digest, Sha256};

/// A가 먼저 공개하는 커밋. `commit(nonce_a)` 를 B에게 보내고,
/// 공개 단계에서 `verify` 로 확인한다.
pub fn commit(nonce_a: &[u8; 32]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"dakpad/pair/commit/v1");
    hasher.update(nonce_a);
    hasher.finalize().into()
}

/// B가 `commit(nonce_a)` 와 비교해 A가 공개한 `nonce_a` 를 검증한다.
pub fn verify(commitment: &[u8; 32], nonce_a: &[u8; 32]) -> bool {
    &commit(nonce_a) == commitment
}

/// 양쪽이 각각 계산해 화면에 보여주는 6자리 코드. 항상 "000000"~"999999" 형식.
pub fn code(
    cert_a: &[u8],
    cert_b: &[u8],
    exporter: &[u8],
    nonce_a: &[u8; 32],
    nonce_b: &[u8; 32],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"dakpad/pair/code/v1");
    hash_var_len(&mut hasher, cert_a);
    hash_var_len(&mut hasher, cert_b);
    hash_var_len(&mut hasher, exporter);
    hasher.update(nonce_a);
    hasher.update(nonce_b);

    let digest = hasher.finalize();
    let value = u64::from_be_bytes(digest[..8].try_into().unwrap());
    format!("{:06}", value % 1_000_000)
}

/// 가변 길이 입력을 길이(u64 big-endian) 접두와 함께 해시에 넣는다.
/// 길이 접두 덕분에 경계 이동("ab"+"c" 와 "a"+"bc")이 다른 해시가 된다.
fn hash_var_len(hasher: &mut Sha256, data: &[u8]) {
    hasher.update((data.len() as u64).to_be_bytes());
    hasher.update(data);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_nonce(seed: u8) -> [u8; 32] {
        [seed; 32]
    }

    #[test]
    fn commit_verify_succeeds_for_same_nonce() {
        let nonce_a = fixed_nonce(1);
        let commitment = commit(&nonce_a);
        assert!(verify(&commitment, &nonce_a));
    }

    #[test]
    fn commit_verify_fails_for_different_nonce() {
        let commitment = commit(&fixed_nonce(1));
        assert!(!verify(&commitment, &fixed_nonce(2)));
    }

    #[test]
    fn commit_is_deterministic() {
        let nonce_a = fixed_nonce(7);
        assert_eq!(commit(&nonce_a), commit(&nonce_a));
    }

    #[test]
    fn code_is_six_digits() {
        let c = code(
            b"cert-a",
            b"cert-b",
            b"exporter",
            &fixed_nonce(1),
            &fixed_nonce(2),
        );
        assert_eq!(c.len(), 6);
        assert!(c.chars().all(|ch| ch.is_ascii_digit()));
        assert!(("000000".."999999").contains(&c.as_str()));
    }

    #[test]
    fn code_changes_when_any_input_changes() {
        let base = code(
            b"cert-a",
            b"cert-b",
            b"exporter",
            &fixed_nonce(1),
            &fixed_nonce(2),
        );
        assert_ne!(
            base,
            code(
                b"cert-x",
                b"cert-b",
                b"exporter",
                &fixed_nonce(1),
                &fixed_nonce(2)
            )
        );
        assert_ne!(
            base,
            code(
                b"cert-a",
                b"cert-x",
                b"exporter",
                &fixed_nonce(1),
                &fixed_nonce(2)
            )
        );
        assert_ne!(
            base,
            code(
                b"cert-a",
                b"cert-b",
                b"exporter-x",
                &fixed_nonce(1),
                &fixed_nonce(2)
            )
        );
        assert_ne!(
            base,
            code(
                b"cert-a",
                b"cert-b",
                b"exporter",
                &fixed_nonce(2),
                &fixed_nonce(2)
            )
        );
        assert_ne!(
            base,
            code(
                b"cert-a",
                b"cert-b",
                b"exporter",
                &fixed_nonce(1),
                &fixed_nonce(3)
            )
        );
    }

    #[test]
    fn code_is_deterministic() {
        let a = code(
            b"cert-a",
            b"cert-b",
            b"exporter",
            &fixed_nonce(1),
            &fixed_nonce(2),
        );
        let b = code(
            b"cert-a",
            b"cert-b",
            b"exporter",
            &fixed_nonce(1),
            &fixed_nonce(2),
        );
        assert_eq!(a, b);
    }

    #[test]
    fn length_prefix_distinguishes_shifted_boundaries() {
        // 경계 이동: "ab"+"c" 와 "a"+"bc" 는 길이 접두 덕분에 다른 해시가 된다.
        let code_hash = |cert_a: &[u8], cert_b: &[u8]| -> [u8; 32] {
            let mut h = Sha256::new();
            h.update(b"dakpad/pair/code/v1");
            hash_var_len(&mut h, cert_a);
            hash_var_len(&mut h, cert_b);
            h.update(&fixed_nonce(1));
            h.update(&fixed_nonce(2));
            h.finalize().into()
        };
        assert_ne!(code_hash(b"ab", b"c"), code_hash(b"a", b"bc"));
    }
}
