//! 跨平台密钥保护层（Windows 优先使用 DPAPI，macOS/HarmonyOS 预留对应实现位）。
//!
//! 存储格式：
//! - Windows：`dpapi:<base64(DPAPI blob)>`（绑定当前 Windows 用户的 CryptProtectData）
//! - 其他平台（占位）：`plain:<base64>`（待接入 macOS Keychain / HarmonyOS Asset Store）
//! - 兼容旧版：无前缀明文（读取仍可用，下次保存自动迁移）

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;

pub const PREFIX_DPAPI: &str = "dpapi:";
pub const PREFIX_PLAIN: &str = "plain:";

#[cfg(windows)]
mod win_dpapi {
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    use windows_sys::Win32::Foundation::LocalFree;

    fn blob_of(data: &mut [u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_mut_ptr(),
        }
    }

    fn error_text(prefix: &str) -> String {
        format!("{}: {}", prefix, std::io::Error::last_os_error())
    }

    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        let mut buf = plain.to_vec();
        let mut input = blob_of(buf.as_mut_slice());
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &mut input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(error_text("DPAPI CryptProtectData 失败"));
        }
        let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe {
            LocalFree(out.pbData as *mut core::ffi::c_void);
        }
        Ok(bytes)
    }

    pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
        let mut buf = cipher.to_vec();
        let mut input = blob_of(buf.as_mut_slice());
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &mut input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(error_text("DPAPI CryptUnprotectData 失败"));
        }
        let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe {
            LocalFree(out.pbData as *mut core::ffi::c_void);
        }
        Ok(bytes)
    }
}

/// 保护明文密钥（Windows → DPAPI；其他平台占位编码，接口与调用方保持一致）
pub fn protect_secret(plain: &str) -> String {
    #[cfg(windows)]
    {
        match win_dpapi::protect(plain.as_bytes()) {
            Ok(blob) => return format!("{}{}", PREFIX_DPAPI, URL_SAFE_NO_PAD.encode(blob)),
            Err(e) => {
                tracing::warn!("DPAPI 加密不可用，回退到占位编码: {}", e);
            }
        }
    }
    format!("{}{}", PREFIX_PLAIN, URL_SAFE_NO_PAD.encode(plain.as_bytes()))
}

/// 解开保护后的密钥（兼容旧版明文与占位编码）
pub fn unprotect_secret(stored: &str) -> Result<String, String> {
    if let Some(rest) = stored.strip_prefix(PREFIX_DPAPI) {
        let blob = URL_SAFE_NO_PAD
            .decode(rest)
            .map_err(|e| format!("DPAPI 密文 base64 解码失败: {}", e))?;
        #[cfg(windows)]
        {
            let plain = win_dpapi::unprotect(&blob)?;
            return String::from_utf8(plain).map_err(|e| format!("DPAPI 明文非 UTF-8: {}", e));
        }
        #[cfg(not(windows))]
        {
            let _ = blob;
            return Err("DPAPI 密文仅可在 Windows 上解密（macOS/HarmonyOS 需接入平台密钥库）".into());
        }
    }
    if let Some(rest) = stored.strip_prefix(PREFIX_PLAIN) {
        let raw = URL_SAFE_NO_PAD
            .decode(rest)
            .map_err(|e| format!("密钥解码失败: {}", e))?;
        return String::from_utf8(raw).map_err(|e| format!("密钥非 UTF-8: {}", e));
    }
    // 旧版明文兼容：下次保存自动迁移
    Ok(stored.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protect_and_unprotect_roundtrip() {
        let plain = "sk-test-secret-123";
        let enc = protect_secret(plain);
        assert_ne!(enc, plain);
        assert!(!enc.contains(plain));
        #[cfg(windows)]
        assert!(enc.starts_with(PREFIX_DPAPI));
        #[cfg(not(windows))]
        assert!(enc.starts_with(PREFIX_PLAIN));
        assert_eq!(unprotect_secret(&enc).unwrap(), plain);
    }

    #[test]
    fn legacy_plaintext_still_readable() {
        assert_eq!(unprotect_secret("legacy-secret").unwrap(), "legacy-secret");
    }
}
