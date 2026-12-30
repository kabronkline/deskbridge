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

@_cdecl("deskbridge_sk_fetch_products")
public func deskbridge_sk_fetch_products(_ productIdsCsvPtr: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar> {
    let csv = String(cString: productIdsCsvPtr)
    let ids = csv
        .split(separator: ",")
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        .filter { !$0.isEmpty }
    if #available(macOS 12.0, *) {
        return runBlockingJSON {
            do {
                let products = try await Product.products(for: Set(ids))
                var map: [String: [String: String]] = [:]
                for p in products {
                    map[p.id] = [
                        "id": p.id,
                        "displayName": p.displayName,
                        "displayPrice": p.displayPrice,
                    ]
                }
                return [
                    "ok": true,
                    "products": map,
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
                    return ["ok": false, "error": "Credit pack product is unavailable in the Mac App Store."]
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
                        "productId": tx.productID,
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

@_cdecl("deskbridge_sk_unfinished_transactions")
public func deskbridge_sk_unfinished_transactions(
    _ productIdsCsvPtr: UnsafePointer<CChar>,
    _ syncFirst: Bool
) -> UnsafeMutablePointer<CChar> {
    let csv = String(cString: productIdsCsvPtr)
    let allowedIds = Set(
        csv.split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    )
    if #available(macOS 12.0, *) {
        return runBlockingJSON {
            do {
                if syncFirst {
                    try await AppStore.sync()
                }
                var list: [[String: String]] = []
                for await verification in Transaction.unfinished {
                    guard case .verified(let tx) = verification else { continue }
                    if !allowedIds.isEmpty && !allowedIds.contains(tx.productID) {
                        continue
                    }
                    let txId = String(tx.id)
                    pendingLock.lock()
                    pendingTransactions[txId] = tx
                    pendingLock.unlock()
                    list.append([
                        "transactionId": txId,
                        "productId": tx.productID,
                        "jws": verification.jwsRepresentation,
                    ])
                }
                return [
                    "ok": true,
                    "transactions": list,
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
