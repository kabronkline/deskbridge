import Foundation
import StoreKit

@MainActor
public final class StoreKitManager: ObservableObject {
    public static let defaultProductId = "com.kabronkline.deskbridge.pro.annual"

    @Published public private(set) var product: Product?
    @Published public private(set) var isLoadingProduct = false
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
        if let onVerifiedJWS {
            let synced = await onVerifiedJWS(result.jwsRepresentation)
            if synced {
                await tx.finish()
            }
        }
    }

    public func loadProduct(productId: String) async {
        let targetId = productId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !targetId.isEmpty else { return }
        if product?.id == targetId { return }
        isLoadingProduct = true
        defer { isLoadingProduct = false }
        do {
            let products = try await Product.products(for: [targetId])
            product = products.first
        } catch {
            errorMessage = "Unable to load App Store subscription: \(error.localizedDescription)"
        }
    }

    public func purchase(
        productId: String,
        appAccountToken: UUID?,
        verifyWithServer: (String) async throws -> Void
    ) async {
        errorMessage = nil
        statusMessage = nil
        isPurchasing = true
        defer { isPurchasing = false }

        await loadProduct(productId: productId)
        guard let product else {
            errorMessage = "Subscription product is currently unavailable in the App Store."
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
                    statusMessage = "DeskBridge Pro is now active on your account!"
                } catch {
                    errorMessage = "Purchase succeeded, but server sync failed: \(error.localizedDescription). Tap Restore Purchases to retry."
                }
            case .userCancelled:
                break
            case .pending:
                statusMessage = "Purchase is pending approval (e.g. Ask to Buy). Pro will unlock once approved."
            @unknown default:
                errorMessage = "Unexpected App Store purchase status."
            }
        } catch {
            errorMessage = "Purchase failed: \(error.localizedDescription)"
        }
    }

    public func restorePurchases(
        productId: String,
        verifyWithServer: (String) async throws -> Void
    ) async {
        errorMessage = nil
        statusMessage = nil
        isPurchasing = true
        defer { isPurchasing = false }

        do {
            try await AppStore.sync()
        } catch {
            errorMessage = "App Store sync failed: \(error.localizedDescription)"
            return
        }

        var restored = false
        for await entitlement in Transaction.currentEntitlements {
            guard case .verified(let tx) = entitlement else { continue }
            guard tx.productID == productId else { continue }
            do {
                try await verifyWithServer(entitlement.jwsRepresentation)
                restored = true
                break
            } catch {
                errorMessage = "Failed to verify restored subscription: \(error.localizedDescription)"
                return
            }
        }

        if restored {
            statusMessage = "Your DeskBridge Pro subscription has been restored."
        } else {
            statusMessage = "No active DeskBridge Pro App Store subscription was found for this Apple Account."
        }
    }
}
