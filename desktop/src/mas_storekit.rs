use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoreKitProductInfo {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub display_price: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreKitProductMapResult {
    pub ok: bool,
    #[serde(default)]
    pub products: HashMap<String, StoreKitProductInfo>,
    #[serde(default)]
    #[allow(dead_code)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoreKitPurchaseResult {
    pub ok: bool,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub product_id: Option<String>,
    #[serde(default)]
    pub jws: Option<String>,
    #[serde(default)]
    pub transaction_id: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoreKitUnfinishedTx {
    pub transaction_id: String,
    pub product_id: String,
    pub jws: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreKitUnfinishedResult {
    pub ok: bool,
    #[serde(default)]
    pub transactions: Vec<StoreKitUnfinishedTx>,
    #[serde(default)]
    pub error: Option<String>,
}

#[cfg(target_os = "macos")]
mod ffi {
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;
    use std::ptr;

    extern "C" {
        fn deskbridge_sk_fetch_products(product_ids_csv: *const c_char) -> *mut c_char;
        fn deskbridge_sk_purchase(
            product_id: *const c_char,
            app_account_token: *const c_char,
        ) -> *mut c_char;
        fn deskbridge_sk_unfinished_transactions(
            product_ids_csv: *const c_char,
            sync_first: bool,
        ) -> *mut c_char;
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

    pub fn fetch_products(product_ids: &[String]) -> String {
        let csv = product_ids.join(",");
        let Ok(c_csv) = CString::new(csv) else {
            return r#"{"ok":false,"error":"invalid product list"}"#.into();
        };
        unsafe { take_c_string(deskbridge_sk_fetch_products(c_csv.as_ptr())) }
    }

    pub fn purchase(product_id: &str, app_account_token: Option<&str>) -> String {
        let Ok(pid) = CString::new(product_id) else {
            return r#"{"ok":false,"error":"invalid product id"}"#.into();
        };
        let token_c = app_account_token.and_then(|t| CString::new(t).ok());
        let token_ptr = token_c.as_ref().map(|c| c.as_ptr()).unwrap_or(ptr::null());
        unsafe { take_c_string(deskbridge_sk_purchase(pid.as_ptr(), token_ptr)) }
    }

    pub fn unfinished_transactions(product_ids: &[String], sync_first: bool) -> String {
        let csv = product_ids.join(",");
        let Ok(c_csv) = CString::new(csv) else {
            return r#"{"ok":false,"error":"invalid product list"}"#.into();
        };
        unsafe {
            take_c_string(deskbridge_sk_unfinished_transactions(
                c_csv.as_ptr(),
                sync_first,
            ))
        }
    }

    pub fn finish_transaction(tx_id: &str) {
        if let Ok(c) = CString::new(tx_id) {
            unsafe {
                deskbridge_sk_finish_transaction(c.as_ptr());
            }
        }
    }
}

pub fn fetch_products(product_ids: &[String]) -> StoreKitProductMapResult {
    #[cfg(target_os = "macos")]
    {
        let raw = ffi::fetch_products(product_ids);
        serde_json::from_str(&raw).unwrap_or(StoreKitProductMapResult {
            ok: false,
            products: HashMap::new(),
            error: Some(format!("Invalid StoreKit products response: {raw}")),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = product_ids;
        StoreKitProductMapResult {
            ok: false,
            products: HashMap::new(),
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
            product_id: None,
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
            product_id: None,
            jws: None,
            transaction_id: None,
            message: None,
            error: Some("StoreKit 2 is only available on macOS.".into()),
        }
    }
}

pub fn unfinished_transactions(product_ids: &[String], sync_first: bool) -> StoreKitUnfinishedResult {
    #[cfg(target_os = "macos")]
    {
        let raw = ffi::unfinished_transactions(product_ids, sync_first);
        serde_json::from_str(&raw).unwrap_or(StoreKitUnfinishedResult {
            ok: false,
            transactions: Vec::new(),
            error: Some(format!("Invalid StoreKit unfinished response: {raw}")),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (product_ids, sync_first);
        StoreKitUnfinishedResult {
            ok: false,
            transactions: Vec::new(),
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
    fn parses_storekit_consumable_bridge_json_payloads() {
        let p: StoreKitProductMapResult = serde_json::from_str(
            r#"{"ok":true,"products":{"com.kabronkline.deskbridge.credits.10h":{"id":"com.kabronkline.deskbridge.credits.10h","displayName":"10 Relay Hours","displayPrice":"$9.99"}}}"#,
        )
        .unwrap();
        assert!(p.ok);
        assert_eq!(
            p.products
                .get("com.kabronkline.deskbridge.credits.10h")
                .map(|v| v.display_price.as_str()),
            Some("$9.99")
        );

        let ok_tx: StoreKitPurchaseResult = serde_json::from_str(
            r#"{"ok":true,"status":"purchased","productId":"com.kabronkline.deskbridge.credits.10h","jws":"a.b.c","transactionId":"1001"}"#,
        )
        .unwrap();
        assert!(ok_tx.ok);
        assert_eq!(ok_tx.jws.as_deref(), Some("a.b.c"));
        assert_eq!(ok_tx.transaction_id.as_deref(), Some("1001"));

        let unfin: StoreKitUnfinishedResult = serde_json::from_str(
            r#"{"ok":true,"transactions":[{"transactionId":"1002","productId":"com.kabronkline.deskbridge.credits.30h","jws":"x.y.z"}]}"#,
        )
        .unwrap();
        assert!(unfin.ok);
        assert_eq!(unfin.transactions.len(), 1);
        assert_eq!(unfin.transactions[0].transaction_id, "1002");
    }
}
