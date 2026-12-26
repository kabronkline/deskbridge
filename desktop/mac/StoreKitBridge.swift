import Foundation
import StoreKit

private let pendingLock = NSLock()
private var pendingTransactions: [String: Any] = [:]

private func makeCString(_ json: [String: Any]) -> UnsafeMutablePointer<CChar> {
    let data = (try? JSONSerialization.data(withJSONObject: json)) ?? Data("{\"ok\":false,\"error\":\"json_encode\"}".utf8)
    let str = String(decoding: data, as: UTF8.self)
    return strdup(str)!
}

private func runBlockingJSON(_ work: @escaping () async -> [String: Any]) -> UnsafeMutablePointer<CChar> {
    let sema = DispatchSemaphore(value: 0)
    var out: [String: Any] = ["ok": false, "error": "timeout"]
    Task.detached {
        out = await work()
        sema.signal()
    }
    sema.wait()
    return makeCString(out)
}

@_cdecl("deskbridge_sk_free_string")
public func deskbridge_sk_free_string(_ ptr: UnsafeMutablePointer<CChar>?) {
    if let ptr {
        free(ptr)
    }
}

@_cdecl("deskbridge_sk_fetch_product")
public func deskbridge_sk_fetch_product(_ productIdPtr: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar> {
    let productId = String(cString: productIdPtr)
    if #available(macOS 12.0, *) {
        return runBlockingJSON {
            do {
                let products = try await Product.products(for: [productId])
                guard let product = products.first else {
                    return ["ok": false, "error": "Product not found in App Store"]
                }
                return [
                    "ok": true,
                    "id": product.id,
                    "displayName": product.displayName,
                    "displayPrice": product.displayPrice,
                ]
            } catch {
                return ["ok": false, "error": error.localizedDescription]
            }
        }
    }
    return makeCString(["ok": false, "error": "StoreKit 2 requires macOS 12.0 or later"])
}

@_cdecl("deskbridge_sk_purchase")
public func deskbridge_sk_purchase(
    _ productIdPtr: UnsafePointer<CChar>,
    _ appAccountTokenPtr: UnsafePointer<CChar>?
) -> UnsafeMutablePointer<CChar> {
    let productId = String(cString: productIdPtr)
    let tokenStr = appAccountTokenPtr.map { String(cString: $0) }?.trimmingCharacters(in: .whitespacesAndNewlines)

    if #available(macOS 12.0, *) {
        return runBlockingJSON {
            do {
                let products = try await Product.products(for: [productId])
                guard let product = products.first else {
                    return ["ok": false, "error": "Subscription product is unavailable in the Mac App Store."]
                }
                var options: Set<Product.PurchaseOption> = []
                if let tokenStr, !tokenStr.isEmpty, let uuid = UUID(uuidString: tokenStr) {
                    options.insert(.appAccountToken(uuid))
                }
                let result = try await product.purchase(options: options)
                switch result {
                case .success(let verification):
                    guard case .verified(let tx) = verification else {
                        return ["ok": false, "error": "Apple could not verify this purchase."]
                    }
                    let txId = String(tx.id)
                    pendingLock.lock()
                    pendingTransactions[txId] = tx
                    pendingLock.unlock()
                    return [
                        "ok": true,
                        "status": "purchased",
                        "jws": verification.jwsRepresentation,
                        "transactionId": txId,
                    ]
                case .userCancelled:
                    return ["ok": false, "status": "cancelled", "message": "Purchase cancelled."]
                case .pending:
                    return ["ok": false, "status": "pending", "message": "Purchase is pending approval."]
                @unknown default:
                    return ["ok": false, "error": "Unexpected App Store purchase status."]
                }
            } catch {
                return ["ok": false, "error": error.localizedDescription]
            }
        }
    }
    return makeCString(["ok": false, "error": "StoreKit 2 requires macOS 12.0 or later"])
}

@_cdecl("deskbridge_sk_restore")
public func deskbridge_sk_restore(_ productIdPtr: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar> {
    let productId = String(cString: productIdPtr)
    if #available(macOS 12.0, *) {
        return runBlockingJSON {
            do {
                try await AppStore.sync()
                for await entitlement in Transaction.currentEntitlements {
                    guard case .verified(let tx) = entitlement else { continue }
                    guard tx.productID == productId else { continue }
                    return [
                        "ok": true,
                        "status": "restored",
                        "jws": entitlement.jwsRepresentation,
                        "transactionId": String(tx.id),
                    ]
                }
                return [
                    "ok": false,
                    "status": "none",
                    "message": "No active DeskBridge Pro App Store subscription found for this Apple Account.",
                ]
            } catch {
                return ["ok": false, "error": error.localizedDescription]
            }
        }
    }
    return makeCString(["ok": false, "error": "StoreKit 2 requires macOS 12.0 or later"])
}

@_cdecl("deskbridge_sk_finish_transaction")
public func deskbridge_sk_finish_transaction(_ txIdPtr: UnsafePointer<CChar>) {
    let txId = String(cString: txIdPtr)
    if #available(macOS 12.0, *) {
        pendingLock.lock()
        let obj = pendingTransactions.removeValue(forKey: txId)
        pendingLock.unlock()
        guard let tx = obj as? Transaction else { return }
        let sema = DispatchSemaphore(value: 0)
        Task.detached {
            await tx.finish()
            sema.signal()
        }
        sema.wait()
    }
}
