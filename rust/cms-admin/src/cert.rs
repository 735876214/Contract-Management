//! 纯 Rust 自签名 X.509 v3 证书生成（RSA-2048 + SHA-256 PKCS#1 v1.5），不依赖 openssl 命令。
//! 生成 `<dir>/fullchain.pem` 与 `<dir>/privkey.pem`（与 NestJS `gen-selfsigned-cert.sh` 产物命名一致）。

use base64::Engine;
use chrono::{Duration, Utc};
use rand_core::OsRng;
use rsa::pkcs1::{EncodeRsaPrivateKey, EncodeRsaPublicKey};
use rsa::pkcs1v15::SigningKey;
use rsa::RsaPrivateKey;
use sha2::Sha256;
use signature::{RandomizedSigner, SignatureEncoding};

fn der_len(len: usize) -> Vec<u8> {
    if len < 0x80 {
        vec![len as u8]
    } else {
        let mut tmp = Vec::new();
        let mut n = len;
        while n > 0 {
            tmp.push((n & 0xff) as u8);
            n >>= 8;
        }
        tmp.reverse();
        let mut out = vec![0x80 | tmp.len() as u8];
        out.extend(tmp);
        out
    }
}

fn der_wrap(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend(der_len(content.len()));
    out.extend_from_slice(content);
    out
}

fn der_seq(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::new();
    for p in parts {
        body.extend_from_slice(p);
    }
    der_wrap(0x30, &body)
}

fn der_set(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::new();
    for p in parts {
        body.extend_from_slice(p);
    }
    der_wrap(0x31, &body)
}

fn der_int(raw: &[u8]) -> Vec<u8> {
    let mut v: Vec<u8> = raw.iter().skip_while(|&&b| b == 0).copied().collect();
    if v.is_empty() {
        v.push(0);
    }
    if v[0] & 0x80 != 0 {
        v.insert(0, 0);
    }
    der_wrap(0x02, &v)
}

fn der_oid(oid_bytes: &[u8]) -> Vec<u8> {
    der_wrap(0x06, oid_bytes)
}

fn der_utf8(s: &str) -> Vec<u8> {
    der_wrap(0x0c, s.as_bytes())
}

fn pem_wrap(label: &str, der: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(der);
    let mut s = format!("-----BEGIN {}-----\n", label);
    for chunk in b64.as_bytes().chunks(64) {
        s.push_str(std::str::from_utf8(chunk).unwrap());
        s.push('\n');
    }
    s.push_str(&format!("-----END {}-----\n", label));
    s
}

/// UTCTime: YYMMDDHHMMSSZ
fn der_utctime(ts: chrono::DateTime<Utc>) -> Vec<u8> {
    der_wrap(0x17, ts.format("%y%m%d%H%M%SZ").to_string().as_bytes())
}

fn parse_ip_san(s: &str) -> Option<Vec<u8>> {
    if let Ok(v4) = s.parse::<std::net::Ipv4Addr>() {
        return Some(v4.octets().to_vec());
    }
    if let Ok(v6) = s.parse::<std::net::Ipv6Addr>() {
        return Some(v6.octets().to_vec());
    }
    None
}

pub fn generate_self_signed(dir: &std::path::Path, host: &str) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建证书目录失败: {}", e))?;
    let private_key = RsaPrivateKey::new(&mut OsRng, 2048).map_err(|e| format!("RSA 密钥生成失败: {}", e))?;
    let pub_key = rsa::RsaPublicKey::from(&private_key);
    let pub_der = pub_key.to_pkcs1_der().map_err(|e| format!("公钥编码失败: {}", e))?;

    // 1. Serial number (随机 16 字节正整数)
    let mut serial = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut OsRng, &mut serial);
    serial[0] &= 0x7f;
    let serial_der = der_int(&serial);

    // 2. Signature Algorithm: sha256WithRSAEncryption (1.2.840.113549.1.1.11) + NULL
    let sha256_rsa_alg = der_seq(&[der_oid(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b]), vec![0x05, 0x00]]);

    // 3. Subject / Issuer DN: CN=<host>, O=CMS, C=CN
    let rdn_set = |oid_b: &[u8], val: &str| der_set(&[der_seq(&[der_oid(oid_b), der_utf8(val)])]);
    let name_der = der_seq(&[
        rdn_set(&[0x55, 0x04, 0x06], "CN"),
        rdn_set(&[0x55, 0x04, 0x0a], "CMS"),
        rdn_set(&[0x55, 0x04, 0x03], host),
    ]);

    // 4. Validity: now-1d .. now+3650d
    let now = Utc::now();
    let validity = der_seq(&[der_utctime(now - Duration::days(1)), der_utctime(now + Duration::days(3650))]);

    // 5. SubjectPublicKeyInfo
    let rsa_alg = der_seq(&[der_oid(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01]), vec![0x05, 0x00]]);
    let mut spki_bits = vec![0u8];
    spki_bits.extend_from_slice(pub_der.as_bytes());
    let spki = der_seq(&[rsa_alg, der_wrap(0x03, &spki_bits)]);

    // 6. Extensions (context [3] EXPLICIT)
    // BasicConstraints: 30 03 01 01 FF (cA = TRUE)
    let ext_bc = der_seq(&[der_oid(&[0x55, 0x1d, 0x13]), vec![0x01, 0x01, 0xff], der_wrap(0x04, &[0x30, 0x03, 0x01, 0x01, 0xff])]);
    // KeyUsage: digitalSignature, keyEncipherment -> bits 0 and 2
    let ext_ku = der_seq(&[
        der_oid(&[0x55, 0x1d, 0x0f]),
        vec![0x01, 0x01, 0xff],
        der_wrap(0x04, &der_wrap(0x03, &[0x05, 0b1010_0000])),
    ]);
    // ExtendedKeyUsage: serverAuth (1.3.6.1.5.5.7.3.1)
    let ext_eku = der_seq(&[
        der_oid(&[0x55, 0x1d, 0x25]),
        der_wrap(0x04, &der_seq(&[der_oid(&[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01])])),
    ]);
    // SubjectAlternativeName: SANs
    let mut sans = Vec::new();
    if let Some(ip) = parse_ip_san(host) {
        sans.push(der_wrap(0x87, &ip)); // [7] IPAddress
    } else {
        sans.push(der_wrap(0x82, host.as_bytes())); // [2] dNSName
    }
    if host != "localhost" {
        sans.push(der_wrap(0x82, b"localhost"));
    }
    sans.push(der_wrap(0x87, &[127, 0, 0, 1]));
    let ext_san = der_seq(&[
        der_oid(&[0x55, 0x1d, 0x11]),
        der_wrap(0x04, &der_seq(&sans)),
    ]);
    let extensions = der_wrap(0xa3, &der_seq(&[ext_bc, ext_ku, ext_eku, ext_san]));

    let tbs = der_seq(&[
        der_wrap(0xa0, &der_int(&[0x02])), // version v3 ([0] 2)
        serial_der,
        sha256_rsa_alg.clone(),
        name_der.clone(),
        validity,
        name_der,
        spki,
        extensions,
    ]);

    let signing_key = SigningKey::<Sha256>::new(private_key.clone());
    let sig = signing_key
        .sign_with_rng(&mut OsRng, &tbs)
        .to_bytes();
    let mut sig_bits = vec![0u8];
    sig_bits.extend_from_slice(&sig);
    let cert_der = der_seq(&[tbs, sha256_rsa_alg, der_wrap(0x03, &sig_bits)]);

    let key_der = private_key.to_pkcs1_der().map_err(|e| format!("私钥编码失败: {}", e))?;
    let cert_pem = pem_wrap("CERTIFICATE", &cert_der);
    let key_pem = pem_wrap("RSA PRIVATE KEY", key_der.as_bytes());

    let cert_path = dir.join("fullchain.pem");
    let key_path = dir.join("privkey.pem");
    std::fs::write(&cert_path, cert_pem).map_err(|e| format!("写入证书失败: {}", e))?;
    std::fs::write(&key_path, key_pem).map_err(|e| format!("写入私钥失败: {}", e))?;
    Ok((cert_path, key_path))
}
