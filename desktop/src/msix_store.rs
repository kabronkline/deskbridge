use crate::session::AppEvent;
use serde::{Deserialize, Serialize};
use std::sync::mpsc;
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MsStoreProductInfo {
    pub found: bool,
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "displayName")]
    pub display_name: String,
    #[serde(default, rename = "displayPrice")]
    pub display_price: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MsStoreCustomerKeys {
    pub ok: bool,
    #[serde(default, rename = "purchaseIdKey")]
    pub purchase_id_key: Option<String>,
    #[serde(default, rename = "collectionsIdKey")]
    pub collections_id_key: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MsStorePurchaseOutcome {
    pub status: String,
    #[serde(default, rename = "purchaseIdKey")]
    pub purchase_id_key: Option<String>,
    #[serde(default, rename = "collectionsIdKey")]
    pub collections_id_key: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum MsStoreUiRequest {
    FetchProduct {
        product_id: String,
        reply: mpsc::Sender<MsStoreProductInfo>,
    },
    FetchKeys {
        purchase_ticket: String,
        collections_ticket: String,
        publisher_user_id: String,
        reply: mpsc::Sender<MsStoreCustomerKeys>,
    },
    PurchaseAndFetchKeys {
        product_id: String,
        purchase_ticket: String,
        collections_ticket: String,
        publisher_user_id: String,
        reply: mpsc::Sender<MsStorePurchaseOutcome>,
    },
}

pub fn windows_filetime_100ns_to_unix_ms(universal_time: i64) -> i64 {
    const EPOCH_DIFF_100NS: i64 = 116_444_736_000_000_000;
    if universal_time <= EPOCH_DIFF_100NS {
        0
    } else {
        (universal_time - EPOCH_DIFF_100NS) / 10_000
    }
}

pub fn send_ui_request<T, F>(
    proxy: &EventLoopProxy<AppEvent>,
    timeout: Duration,
    build_req: F,
) -> Result<T, String>
where
    F: FnOnce(mpsc::Sender<T>) -> MsStoreUiRequest,
{
    let (tx, rx) = mpsc::channel();
    proxy
        .send_event(AppEvent::MsStoreOp(build_req(tx)))
        .map_err(|e| format!("Failed to schedule Microsoft Store operation on UI thread: {e}"))?;
    rx.recv_timeout(timeout)
        .map_err(|e| format!("Microsoft Store operation did not complete: {e}"))
}

#[cfg(target_os = "windows")]
mod os {
    use super::{MsStoreCustomerKeys, MsStoreProductInfo, MsStorePurchaseOutcome, MsStoreUiRequest};
    use std::sync::mpsc;
    use windows::core::{Interface, HSTRING};
    use windows::Services::Store::{StoreContext, StorePurchaseStatus};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_SINGLETHREADED};
    use windows::Win32::UI::Shell::IInitializeWithWindow;
    use windows_collections::IIterable;
    use windows_future::Async;

    fn init_store_context(hwnd_raw: isize) -> Result<StoreContext, String> {
        // winit usually already initializes STA on the main UI thread; RPC_E_CHANGED_MODE / S_FALSE are benign.
        let _ = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) };
        let ctx =
            StoreContext::GetDefault().map_err(|e| format!("StoreContext::GetDefault failed: {e}"))?;
        if hwnd_raw != 0 {
            let init_win: IInitializeWithWindow = ctx
                .cast()
                .map_err(|e| format!("StoreContext IInitializeWithWindow cast failed: {e}"))?;
            unsafe {
                init_win
                    .Initialize(HWND(hwnd_raw as *mut core::ffi::c_void))
                    .map_err(|e| format!("IInitializeWithWindow::Initialize failed: {e}"))?;
            }
        }
        Ok(ctx)
    }

    fn fetch_keys_async<F>(
        ctx: StoreContext,
        purchase_ticket: String,
        collections_ticket: String,
        publisher_user_id: String,
        on_done: F,
    ) where
        F: FnOnce(MsStoreCustomerKeys) + Send + 'static,
    {
        let pub_id = HSTRING::from(publisher_user_id.as_str());
        let p_ticket = HSTRING::from(purchase_ticket.as_str());
        let c_ticket = HSTRING::from(collections_ticket.as_str());
        let ctx_collections = ctx.clone();

        let finish_collections =
            move |purchase_key: Option<String>, purchase_err: Option<String>| {
                if collections_ticket.trim().is_empty() {
                    let ok = purchase_key.is_some();
                    on_done(MsStoreCustomerKeys {
                        ok,
                        purchase_id_key: purchase_key,
                        collections_id_key: None,
                        error: if ok { None } else { purchase_err },
                    });
                    return;
                }
                let pub_id_c = HSTRING::from(publisher_user_id.as_str());
                match ctx_collections.GetCustomerCollectionsIdAsync(&c_ticket, &pub_id_c) {
                    Ok(op) => {
                        let _ = op.when(move |res| {
                            let (col_key, col_err) = match res {
                                Ok(v) => {
                                    let s = v.to_string();
                                    if s.trim().is_empty() {
                                        (None, Some("Empty Microsoft Store collections key".into()))
                                    } else {
                                        (Some(s), None)
                                    }
                                }
                                Err(e) => (
                                    None,
                                    Some(format!("GetCustomerCollectionsIdAsync failed: {e}")),
                                ),
                            };
                            let ok = purchase_key.is_some() || col_key.is_some();
                            let err = if ok { None } else { purchase_err.or(col_err) };
                            on_done(MsStoreCustomerKeys {
                                ok,
                                purchase_id_key: purchase_key,
                                collections_id_key: col_key,
                                error: err,
                            });
                        });
                    }
                    Err(e) => {
                        let ok = purchase_key.is_some();
                        on_done(MsStoreCustomerKeys {
                            ok,
                            purchase_id_key: purchase_key,
                            collections_id_key: None,
                            error: if ok {
                                None
                            } else {
                                purchase_err.or(Some(format!(
                                    "GetCustomerCollectionsIdAsync start failed: {e}"
                                )))
                            },
                        });
                    }
                }
            };

        if purchase_ticket.trim().is_empty() {
            finish_collections(None, Some("Missing Microsoft Store purchase ticket".into()));
            return;
        }

        match ctx.GetCustomerPurchaseIdAsync(&p_ticket, &pub_id) {
            Ok(op) => {
                let _ = op.when(move |res| match res {
                    Ok(v) => {
                        let s = v.to_string();
                        if s.trim().is_empty() {
                            finish_collections(
                                None,
                                Some("Empty Microsoft Store purchase ID key".into()),
                            );
                        } else {
                            finish_collections(Some(s), None);
                        }
                    }
                    Err(e) => finish_collections(
                        None,
                        Some(format!("GetCustomerPurchaseIdAsync failed: {e}")),
                    ),
                });
            }
            Err(e) => finish_collections(
                None,
                Some(format!("GetCustomerPurchaseIdAsync start failed: {e}")),
            ),
        }
    }

    pub fn handle_ui_request(hwnd_raw: isize, req: MsStoreUiRequest) {
        match req {
            MsStoreUiRequest::FetchProduct { product_id, reply } => {
                let ctx = match init_store_context(hwnd_raw) {
                    Ok(c) => c,
                    Err(err) => {
                        let _ = reply.send(MsStoreProductInfo {
                            found: false,
                            id: product_id,
                            error: Some(err),
                            ..Default::default()
                        });
                        return;
                    }
                };
                let kinds = IIterable::<HSTRING>::from(vec![
                    HSTRING::from("Durable"),
                    HSTRING::from("Consumable"),
                ]);
                let ids = IIterable::<HSTRING>::from(vec![HSTRING::from(product_id.as_str())]);
                match ctx.GetStoreProductsAsync(&kinds, &ids) {
                    Ok(op) => {
                        let pid_clone = product_id.clone();
                        let _ = op.when(move |res| match res {
                            Ok(query_res) => {
                                if let Ok(products) = query_res.Products() {
                                    if let Ok(prod) =
                                        products.Lookup(&HSTRING::from(pid_clone.as_str()))
                                    {
                                        let display_name = prod
                                            .Title()
                                            .map(|s| s.to_string())
                                            .unwrap_or_default();
                                        let description = prod
                                            .Description()
                                            .map(|s| s.to_string())
                                            .unwrap_or_default();
                                        let display_price = prod
                                            .Price()
                                            .ok()
                                            .map(|p| {
                                                let rec = p
                                                    .FormattedRecurrencePrice()
                                                    .map(|s| s.to_string())
                                                    .unwrap_or_default();
                                                if !rec.trim().is_empty() {
                                                    rec
                                                } else {
                                                    p.FormattedPrice()
                                                        .map(|s| s.to_string())
                                                        .unwrap_or_default()
                                                }
                                            })
                                            .unwrap_or_default();
                                        let _ = reply.send(MsStoreProductInfo {
                                            found: true,
                                            id: pid_clone,
                                            display_name,
                                            display_price,
                                            description,
                                            error: None,
                                        });
                                        return;
                                    }
                                }
                                let err = query_res
                                    .ExtendedError()
                                    .ok()
                                    .filter(|h| h.0 != 0)
                                    .map(|h| format!("Microsoft Store query error (0x{:08X})", h.0));
                                let _ = reply.send(MsStoreProductInfo {
                                    found: false,
                                    id: pid_clone,
                                    error: err,
                                    ..Default::default()
                                });
                            }
                            Err(e) => {
                                let _ = reply.send(MsStoreProductInfo {
                                    found: false,
                                    id: pid_clone,
                                    error: Some(format!("GetStoreProductsAsync failed: {e}")),
                                    ..Default::default()
                                });
                            }
                        });
                    }
                    Err(e) => {
                        let _ = reply.send(MsStoreProductInfo {
                            found: false,
                            id: product_id,
                            error: Some(format!("GetStoreProductsAsync start failed: {e}")),
                            ..Default::default()
                        });
                    }
                }
            }

            MsStoreUiRequest::FetchKeys {
                purchase_ticket,
                collections_ticket,
                publisher_user_id,
                reply,
            } => {
                let ctx = match init_store_context(hwnd_raw) {
                    Ok(c) => c,
                    Err(err) => {
                        let _ = reply.send(MsStoreCustomerKeys {
                            ok: false,
                            purchase_id_key: None,
                            collections_id_key: None,
                            error: Some(err),
                        });
                        return;
                    }
                };
                fetch_keys_async(
                    ctx,
                    purchase_ticket,
                    collections_ticket,
                    publisher_user_id,
                    move |keys| {
                        let _ = reply.send(keys);
                    },
                );
            }

            MsStoreUiRequest::PurchaseAndFetchKeys {
                product_id,
                purchase_ticket,
                collections_ticket,
                publisher_user_id,
                reply,
            } => {
                let ctx = match init_store_context(hwnd_raw) {
                    Ok(c) => c,
                    Err(err) => {
                        let _ = reply.send(MsStorePurchaseOutcome {
                            status: "failed".into(),
                            purchase_id_key: None,
                            collections_id_key: None,
                            error: Some(err),
                        });
                        return;
                    }
                };
                let ctx_keys = ctx.clone();
                match ctx.RequestPurchaseAsync(&HSTRING::from(product_id.as_str())) {
                    Ok(op) => {
                        let _ = op.when(move |res| match res {
                            Ok(purchase_res) => {
                                let status = purchase_res.Status().unwrap_or(StorePurchaseStatus::NotPurchased);
                                match status {
                                    StorePurchaseStatus::Succeeded
                                    | StorePurchaseStatus::AlreadyPurchased => {
                                        let status_str = if status == StorePurchaseStatus::Succeeded {
                                            "purchased".to_string()
                                        } else {
                                            "already_purchased".to_string()
                                        };
                                        fetch_keys_async(
                                            ctx_keys,
                                            purchase_ticket,
                                            collections_ticket,
                                            publisher_user_id,
                                            move |keys| {
                                                let _ = reply.send(MsStorePurchaseOutcome {
                                                    status: status_str,
                                                    purchase_id_key: keys.purchase_id_key,
                                                    collections_id_key: keys.collections_id_key,
                                                    error: keys.error,
                                                });
                                            },
                                        );
                                    }
                                    StorePurchaseStatus::NotPurchased => {
                                        let _ = reply.send(MsStorePurchaseOutcome {
                                            status: "cancelled".into(),
                                            purchase_id_key: None,
                                            collections_id_key: None,
                                            error: None,
                                        });
                                    }
                                    StorePurchaseStatus::NetworkError
                                    | StorePurchaseStatus::ServerError
                                    | _ => {
                                        let ext = purchase_res
                                            .ExtendedError()
                                            .ok()
                                            .map(|h| format!(" (0x{:08X})", h.0))
                                            .unwrap_or_default();
                                        let _ = reply.send(MsStorePurchaseOutcome {
                                            status: "failed".into(),
                                            purchase_id_key: None,
                                            collections_id_key: None,
                                            error: Some(format!(
                                                "Microsoft Store purchase failed ({status:?}){ext}"
                                            )),
                                        });
                                    }
                                }
                            }
                            Err(e) => {
                                let _ = reply.send(MsStorePurchaseOutcome {
                                    status: "failed".into(),
                                    purchase_id_key: None,
                                    collections_id_key: None,
                                    error: Some(format!("RequestPurchaseAsync failed: {e}")),
                                });
                            }
                        });
                    }
                    Err(e) => {
                        let _ = reply.send(MsStorePurchaseOutcome {
                            status: "failed".into(),
                            purchase_id_key: None,
                            collections_id_key: None,
                            error: Some(format!("RequestPurchaseAsync start failed: {e}")),
                        });
                    }
                }
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod os {
    use super::{MsStoreCustomerKeys, MsStoreProductInfo, MsStorePurchaseOutcome, MsStoreUiRequest};

    pub fn handle_ui_request(_hwnd_raw: isize, req: MsStoreUiRequest) {
        let msg = "Microsoft Store WinRT IAP is only available on Windows MSIX builds.".to_string();
        match req {
            MsStoreUiRequest::FetchProduct { product_id, reply } => {
                let _ = reply.send(MsStoreProductInfo {
                    found: false,
                    id: product_id,
                    error: Some(msg),
                    ..Default::default()
                });
            }
            MsStoreUiRequest::FetchKeys { reply, .. } => {
                let _ = reply.send(MsStoreCustomerKeys {
                    ok: false,
                    purchase_id_key: None,
                    collections_id_key: None,
                    error: Some(msg),
                });
            }
            MsStoreUiRequest::PurchaseAndFetchKeys { reply, .. } => {
                let _ = reply.send(MsStorePurchaseOutcome {
                    status: "failed".into(),
                    purchase_id_key: None,
                    collections_id_key: None,
                    error: Some(msg),
                });
            }
        }
    }
}

pub fn handle_ui_request(hwnd_raw: isize, req: MsStoreUiRequest) {
    os::handle_ui_request(hwnd_raw, req);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_windows_filetime_100ns_to_unix_ms() {
        // 2027-01-01T00:00:00Z = 1798761600000 Unix ms -> 134432352000000000 FILETIME 100ns
        assert_eq!(windows_filetime_100ns_to_unix_ms(0), 0);
        assert_eq!(
            windows_filetime_100ns_to_unix_ms(134_432_352_000_000_000),
            1_798_761_600_000
        );
    }

    #[test]
    fn deserializes_store_outcome_and_keys_cleanly() {
        let keys: MsStoreCustomerKeys = serde_json::from_str(
            r#"{"ok":true,"purchaseIdKey":"pk-1","collectionsIdKey":"ck-1"}"#,
        )
        .expect("keys json");
        assert!(keys.ok);
        assert_eq!(keys.purchase_id_key.as_deref(), Some("pk-1"));
        assert_eq!(keys.collections_id_key.as_deref(), Some("ck-1"));

        let prod: MsStoreProductInfo = serde_json::from_str(
            r#"{"found":true,"id":"9NBLGGH5PRO1","displayName":"DeskBridge Pro","displayPrice":"$10.00"}"#,
        )
        .expect("product json");
        assert!(prod.found);
        assert_eq!(prod.display_price, "$10.00");
    }
}
