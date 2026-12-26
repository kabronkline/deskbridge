use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoreKitProductInfo {
    pub ok: bool,
    pub id: Option<String>,
    pub display_name: Option<String>,
    pub display_price: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoreKitPurchaseResult {
    pub ok: bool,
    pub status: Option<String>,
    pub jws: Option<String>,
    pub transaction_id: Option<String>,
    pub message: Option<String>,
    pub error: Option<String>,
}

#[cfg(target_os = "macos")]
mod ffi {
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;
    use std::ptr;

    extern "C" {
        fn deskbridge_sk_fetch_product(product_id: *const c_char) -> *mut c_char;
        fn deskbridge_sk_purchase(
            product_id: *const c_char,
            app_account_token: *const c_char,
        ) -> *mut c_char;
        fn deskbridge_sk_restore(product_id: *const c_char) -> *mut c_char;
        fn deskbridge_sk_finish_transaction(tx_id: *const c_char);
        fn deskbridge_sk_free_string(ptr: *mut c_char);
    }

    unsafe fn take_c_string(ptr: *mut c_char) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        deskbridge_sk_free_string(ptr);
        s
    }

    pub fn fetch_product(product_id: &str) -> String {
        let Ok(pid) = CString::new(product_id) else {
            return r#"{"ok":false,"error":"invalid product id"}"#.into();
        };
        unsafe { take_c_string(deskbridge_sk_fetch_product(pid.as_ptr())) }
    }

    pub fn purchase(product_id: &str, app_account_token: Option<&str>) -> String {
        let Ok(pid) = CString::new(product_id) else {
            return r#"{"ok":false,"error":"invalid product id"}"#.into();
        };
        let token_c = app_account_token.and_then(|t| CString::new(t).ok());
        let token_ptr = token_c.as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null());
        unsafe { take_c_string(deskbridge_sk_purchase(pid.as_ptr(), token_ptr)) }
    }

    pub fn restore(product_id: &str) -> String {
        let Ok(pid) = CString::new(product_id) else {
            return r#"{"ok":false,"error":"invalid product id"}"#.into();
        };
        unsafe { take_c_string(deskbridge_sk_restore(pid.as_ptr())) }
    }

    pub fn finish_transaction(tx_id: &str) {
        if let Ok(c) = CString::new(tx_id) {
            unsafe {
                deskbridge_sk_finish_transaction(c.as_ptr());
            }
        }
    }
}

pub fn fetch_product(product_id: &str) -> StoreKitProductInfo {
    #[cfg(target_os = "macos")]
    {
        let raw = ffi::fetch_product(product_id);
        serde_json::from_str(&raw).unwrap_or(StoreKitProductInfo {
            ok: false,
            id: None,
            display_name: None,
            display_price: None,
            error: Some(format!("Invalid StoreKit response: {raw}")),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = product_id;
        StoreKitProductInfo {
            ok: false,
            id: None,
            display_name: None,
            display_price: None,
            error: Some("StoreKit 2 is only available on macOS.".into()),
        }
    }
}

pub fn purchase(product_id: &str, app_account_token: Option<&str>) -> StoreKitPurchaseResult {
    #[cfg(target_os = "macos")]
    {
        let raw = ffi::purchase(product_id, app_account_token);
        serde_json::from_str(&raw).unwrap_or(StoreKitPurchaseResult {
            ok: false,
            status: None,
            jws: None,
            transaction_id: None,
            message: None,
            error: Some(format!("Invalid StoreKit response: {raw}")),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (product_id, app_account_token);
        StoreKitPurchaseResult {
            ok: false,
            status: None,
            jws: None,
            transaction_id: None,
            message: None,
            error: Some("StoreKit 2 is only available on macOS.".into()),
        }
    }
}

pub fn restore(product_id: &str) -> StoreKitPurchaseResult {
    #[cfg(target_os = "macos")]
    {
        let raw = ffi::restore(product_id);
        serde_json::from_str(&raw).unwrap_or(StoreKitPurchaseResult {
            ok: false,
            status: None,
            jws: None,
            transaction_id: None,
            message: None,
            error: Some(format!("Invalid StoreKit response: {raw}")),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = product_id;
        StoreKitPurchaseResult {
            ok: false,
            status: None,
            jws: None,
            transaction_id: None,
            message: None,
            error: Some("StoreKit 2 is only available on macOS.".into()),
        }
    }
}

pub fn finish_transaction(tx_id: &str) {
    #[cfg(target_os = "macos")]
    {
        ffi::finish_transaction(tx_id);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = tx_id;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_storekit_bridge_json_payloads() {
        let p: StoreKitProductInfo = serde_json::from_str(
            r#"{"ok":true,"id":"com.kabronkline.deskbridge.pro.annual","displayName":"DeskBridge Pro Annual","displayPrice":"$9.99"}"#,
        )
        .unwrap();
        assert!(p.ok);
        assert_eq!(p.display_price.as_deref(), Some("$9.99"));

        let ok_tx: StoreKitPurchaseResult = serde_json::from_str(
            r#"{"ok":true,"status":"purchased","jws":"a.b.c","transactionId":"1001"}"#,
        )
        .unwrap();
        assert!(ok_tx.ok);
        assert_eq!(ok_tx.jws.as_deref(), Some("a.b.c"));
        assert_eq!(ok_tx.transaction_id.as_deref(), Some("1001"));

        let cancel: StoreKitPurchaseResult = serde_json::from_str(
            r#"{"ok":false,"status":"cancelled","message":"Purchase cancelled."}"#,
        )
        .unwrap();
        assert!(!cancel.ok);
        assert_eq!(cancel.status.as_deref(), Some("cancelled"));

        let pending: StoreKitPurchaseResult = serde_json::from_str(
            r#"{"ok":false,"status":"pending","message":"Purchase is pending approval."}"#,
        )
        .unwrap();
        assert_eq!(pending.status.as_deref(), Some("pending"));

        let none: StoreKitPurchaseResult = serde_json::from_str(
            r#"{"ok":false,"status":"none","message":"No active subscription."}"#,
        )
        .unwrap();
        assert_eq!(none.status.as_deref(), Some("none"));
    }
}
