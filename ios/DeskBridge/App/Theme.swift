import SwiftUI

public enum DBTheme {
    public static let background = Color(red: 0.008, green: 0.024, blue: 0.090)     // #020617 slate-950
    public static let card = Color(red: 0.059, green: 0.090, blue: 0.165)           // #0F172A slate-900
    public static let surface = Color(red: 0.118, green: 0.161, blue: 0.231)        // #1E293B slate-800
    public static let border = Color(red: 0.200, green: 0.255, blue: 0.333)         // #334155 slate-700
    public static let accent = Color(red: 0.220, green: 0.741, blue: 0.973)         // #38BDF8 sky-400
    public static let accentStrong = Color(red: 0.055, green: 0.647, blue: 0.914)   // #0EA5E9 sky-500
    public static let emerald = Color(red: 0.063, green: 0.725, blue: 0.506)        // #10B981 emerald-500
    public static let amber = Color(red: 0.961, green: 0.620, blue: 0.043)          // #F59E0B amber-500
    public static let danger = Color(red: 0.957, green: 0.247, blue: 0.369)         // #F43F5E rose-500
    public static let textPrimary = Color(red: 0.973, green: 0.980, blue: 0.988)    // #F8FAFC
    public static let textSecondary = Color(red: 0.580, green: 0.639, blue: 0.722)  // #94A3B8
}

public struct DBCard<Content: View>: View {
    private let content: Content

    public init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }

    public var body: some View {
        content
            .padding(16)
            .background(DBTheme.card)
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .stroke(DBTheme.border.opacity(0.6), lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
    }
}

public struct DBLogoBadge: View {
    public let size: CGFloat

    public init(size: CGFloat = 40) {
        self.size = size
    }

    public var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: size * 0.24, style: .continuous)
                .fill(
                    LinearGradient(
                        colors: [Color(red: 0.055, green: 0.455, blue: 0.914), Color(red: 0.024, green: 0.714, blue: 0.831)],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                )
            Image(systemName: "desktopcomputer")
                .font(.system(size: size * 0.5, weight: .semibold))
                .foregroundColor(.white)
        }
        .frame(width: size, height: size)
    }
}
