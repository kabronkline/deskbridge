import Foundation
import StoreKit

@MainActor
public final class StoreKitManager: ObservableObject {
    public static let defaultProductIds = [
        "com.kabronkline.deskbridge.credits.10h",
        "com.kabronkline.deskbridge.credits.30h",
        "com.kabronkline.deskbridge.credits.100h",
    ]

    @Published public private(set) var productsById: [String: Product] = [:]
    @Published public private(set) var isLoadingProducts = false
    @Published public private(set) var isPurchasing = false
    @Published public var statusMessage: String?
    @Published public var errorMessage: String?

    public var onVerifiedJWS: ((String) async -> Bool)?
    private var updatesTask: Task<Void, Never>?

    public init() {
        updatesTask = Task { [weak self] in
            for await result in Transaction.updates {
                guard let self else { break }
                await self.handleTransactionUpdate(result)
            }
        }
    }

    deinit {
        updatesTask?.cancel()
    }

    private func handleTransactionUpdate(_ result: VerificationResult<Transaction>) async {
        guard case .verified(let tx) = result else { return }
        guard Self.defaultProductIds.contains(tx.productID) || tx.productID.contains(".credits.") else {
            return
        }
        if let onVerifiedJWS {
            let synced = await onVerifiedJWS(result.jwsRepresentation)
            if synced {
                await tx.finish()
            }
        }
    }

    public func loadProducts(productIds: [String] = StoreKitManager.defaultProductIds) async {
        let cleaned = productIds
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        guard !cleaned.isEmpty else { return }
        isLoadingProducts = true
        defer { isLoadingProducts = false }
        do {
            let fetched = try await Product.products(for: Set(cleaned))
            var next = productsById
            for p in fetched {
                next[p.id] = p
            }
            productsById = next
        } catch {
            errorMessage = "Unable to load App Store credit packs: \(error.localizedDescription)"
        }
    }

    public func purchase(
        productId: String,
        appAccountToken: UUID? = nil,
        verifyWithServer: (String) async throws -> Void
    ) async {
        errorMessage = nil
        statusMessage = nil
        isPurchasing = true
        defer { isPurchasing = false }

        if productsById[productId] == nil {
            await loadProducts(productIds: [productId])
        }
        guard let product = productsById[productId] else {
            errorMessage = "Credit pack product is currently unavailable in the App Store."
            return
        }

        var options: Set<Product.PurchaseOption> = []
        if let appAccountToken {
            options.insert(.appAccountToken(appAccountToken))
        }

        do {
            let result = try await product.purchase(options: options)
            switch result {
            case .success(let verification):
                guard case .verified(let tx) = verification else {
                    errorMessage = "Apple could not verify this purchase."
                    return
                }
                let jws = verification.jwsRepresentation
                do {
                    try await verifyWithServer(jws)
                    await tx.finish()
                    statusMessage = "12-month relay credits added to your account!"
                } catch {
                    errorMessage = "Purchase succeeded, but server sync failed: \(error.localizedDescription). Tap Restore Pending Purchases to retry."
                }
            case .userCancelled:
                break
            case .pending:
                statusMessage = "Purchase is pending approval (e.g. Ask to Buy). Credits will sync once approved."
            @unknown default:
                errorMessage = "Unexpected App Store purchase status."
            }
        } catch {
            errorMessage = "Purchase failed: \(error.localizedDescription)"
        }
    }

    public func syncUnfinishedTransactions(
        productIds: [String] = StoreKitManager.defaultProductIds,
        syncAppStore: Bool,
        verifyWithServer: (String) async throws -> Void
    ) async {
        errorMessage = nil
        statusMessage = nil
        isPurchasing = true
        defer { isPurchasing = false }

        if syncAppStore {
            do {
                try await AppStore.sync()
            } catch {
                errorMessage = "App Store sync failed: \(error.localizedDescription)"
                return
            }
        }

        let allowed = Set(productIds)
        var syncedCount = 0
        for await verification in Transaction.unfinished {
            guard case .verified(let tx) = verification else { continue }
            if !allowed.isEmpty && !allowed.contains(tx.productID) {
                continue
            }
            do {
                try await verifyWithServer(verification.jwsRepresentation)
                await tx.finish()
                syncedCount += 1
            } catch {
                errorMessage = "Failed to verify pending Apple purchase: \(error.localizedDescription)"
                return
            }
        }

        if syncedCount > 0 {
            statusMessage = "Synced \(syncedCount) App Store credit pack purchase(s)."
        } else if syncAppStore {
            statusMessage = "No unfinished App Store purchases pending sync."
        }
    }
}
