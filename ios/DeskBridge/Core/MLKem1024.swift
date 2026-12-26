import Foundation
import Security

/// Pure-Swift NIST FIPS 203 ML-KEM-1024 (Kyber-1024) implementation for iOS 16.0+.
/// Zero external dependencies; matches `@noble/post-quantum` `ml_kem1024` and Rust `ml-kem` v0.3 byte-for-byte.
public enum MLKem1024 {
    public static let publicKeyBytes = 1568
    public static let secretKeyBytes = 3168
    public static let ciphertextBytes = 1568
    public static let sharedSecretBytes = 32
    public static let seedBytes = 64

    private static let n = 256
    private static let q: Int32 = 3329
    private static let k = 4
    private static let dkPkeBytes = 384 * k // 1536
    private static let du = 11
    private static let dv = 5
    private static let duBytes = 32 * du // 352
    private static let dvBytes = 32 * dv // 160
    private static let inv128ModQ: Int32 = 3303 // 128^-1 mod 3329

    public enum Error: Swift.Error, Equatable, Sendable {
        case invalidPublicKeyLength
        case invalidPublicKeyModulus
        case invalidSecretKeyLength
        case invalidSecretKeyHash
        case invalidCiphertextLength
        case invalidSeedLength
        case invalidRandomnessLength
    }

    public struct KeyPair: Equatable, Sendable {
        public let publicKey: Data
        public let secretKey: Data
    }

    public struct EncapsulationResult: Equatable, Sendable {
        public let ciphertext: Data
        public let sharedSecret: Data
    }

    // MARK: - Precomputed NTT Tables (FIPS 203 §4.3)

    private static let zetas: [Int32] = {
        var pows = [Int32](repeating: 0, count: 128)
        var p: Int32 = 1
        for i in 0..<128 {
            pows[i] = p
            p = (p * 17) % q
        }
        var table = [Int32](repeating: 0, count: 128)
        for i in 0..<128 {
            table[i] = pows[bitRev7(i)]
        }
        return table
    }()

    private static let gammas: [Int32] = {
        var pows = [Int32](repeating: 0, count: 256)
        var p: Int32 = 1
        for i in 0..<256 {
            pows[i] = p
            p = (p * 17) % q
        }
        var table = [Int32](repeating: 0, count: 128)
        for i in 0..<128 {
            table[i] = pows[2 * bitRev7(i) + 1]
        }
        return table
    }()

    private static func bitRev7(_ v: Int) -> Int {
        var x = v
        var r = 0
        for _ in 0..<7 {
            r = (r << 1) | (x & 1)
            x >>= 1
        }
        return r
    }

    // MARK: - Public KEM API (FIPS 203 Algorithms 19, 20, 21)

    public static func generateKeyPair() -> KeyPair {
        var seed = randomBytes(count: seedBytes)
        defer { seed.resetBytes(in: 0..<seed.count) }
        return try! generateKeyPair(seed: seed)
    }

    public static func generateKeyPair(seed: Data) throws -> KeyPair {
        guard seed.count == seedBytes else { throw Error.invalidSeedLength }
        let d = [UInt8](seed.prefix(32))
        let z = [UInt8](seed.suffix(32))

        // FIPS 203 Algorithm 13: (rho, sigma) = G(d || k)
        var gIn = d
        gIn.append(UInt8(k))
        let gOut = Keccak.sha3_512(gIn)
        let rho = Array(gOut[0..<32])
        let sigma = Array(gOut[32..<64])

        var sHat = [[Int32]](repeating: [Int32](repeating: 0, count: n), count: k)
        var eHat = [[Int32]](repeating: [Int32](repeating: 0, count: n), count: k)

        for i in 0..<k {
            sHat[i] = ntt(samplePolyCBD2(prf2(sigma: sigma, nonce: UInt8(i))))
        }
        for i in 0..<k {
            eHat[i] = ntt(samplePolyCBD2(prf2(sigma: sigma, nonce: UInt8(k + i))))
        }

        var tHat = [[Int32]](repeating: [Int32](repeating: 0, count: n), count: k)
        for i in 0..<k {
            var acc = [Int32](repeating: 0, count: n)
            for j in 0..<k {
                let aIJ = sampleNTT(rho: rho, x: UInt8(j), y: UInt8(i))
                multiplyNTTAccum(&acc, aIJ, sHat[j])
            }
            for m in 0..<n {
                var v = acc[m] + eHat[i][m]
                if v >= q { v -= q }
                tHat[i][m] = v
            }
        }

        var ek = [UInt8](repeating: 0, count: publicKeyBytes)
        for i in 0..<k {
            byteEncode12(tHat[i], into: &ek, offset: i * 384)
        }
        ek.replaceSubrange(dkPkeBytes..<publicKeyBytes, with: rho)

        var dk = [UInt8](repeating: 0, count: secretKeyBytes)
        for i in 0..<k {
            byteEncode12(sHat[i], into: &dk, offset: i * 384)
        }
        let ekHash = Keccak.sha3_256(ek)
        dk.replaceSubrange(dkPkeBytes..<(dkPkeBytes + publicKeyBytes), with: ek)
        dk.replaceSubrange((dkPkeBytes + publicKeyBytes)..<(secretKeyBytes - 32), with: ekHash)
        dk.replaceSubrange((secretKeyBytes - 32)..<secretKeyBytes, with: z)

        return KeyPair(publicKey: Data(ek), secretKey: Data(dk))
    }

    public static func encapsulate(publicKey: Data) throws -> EncapsulationResult {
        var m = randomBytes(count: 32)
        defer { m.resetBytes(in: 0..<m.count) }
        return try encapsulate(publicKey: publicKey, randomness: m)
    }

    public static func encapsulate(publicKey: Data, randomness m: Data) throws -> EncapsulationResult {
        guard publicKey.count == publicKeyBytes else { throw Error.invalidPublicKeyLength }
        guard m.count == 32 else { throw Error.invalidRandomnessLength }
        let ek = [UInt8](publicKey)
        let mBytes = [UInt8](m)

        // FIPS 203 §7.2 modulus check on ek[0 ..< 384*k]
        var tHat = [[Int32]](repeating: [], count: k)
        for i in 0..<k {
            tHat[i] = try byteDecode12Checked(ek, offset: i * 384)
        }

        let ekHash = Keccak.sha3_256(ek)
        var gIn = [UInt8]()
        gIn.reserveCapacity(64)
        gIn.append(contentsOf: mBytes)
        gIn.append(contentsOf: ekHash)
        let kr = Keccak.sha3_512(gIn)
        let sharedSecret = Array(kr[0..<32])
        let rSeed = Array(kr[32..<64])
        let rho = Array(ek[dkPkeBytes..<publicKeyBytes])

        let ct = pkeEncrypt(tHat: tHat, rho: rho, msg: mBytes, rSeed: rSeed)
        return EncapsulationResult(ciphertext: Data(ct), sharedSecret: Data(sharedSecret))
    }

    public static func decapsulate(ciphertext: Data, secretKey: Data) throws -> Data {
        guard ciphertext.count == ciphertextBytes else { throw Error.invalidCiphertextLength }
        guard secretKey.count == secretKeyBytes else { throw Error.invalidSecretKeyLength }
        let ct = [UInt8](ciphertext)
        let dk = [UInt8](secretKey)

        let ek = Array(dk[dkPkeBytes..<(dkPkeBytes + publicKeyBytes)])
        let storedHash = Array(dk[(dkPkeBytes + publicKeyBytes)..<(secretKeyBytes - 32)])
        let z = Array(dk[(secretKeyBytes - 32)..<secretKeyBytes])

        // FIPS 203 §7.3 hash check: H(ek) == dk[768k+32 : 768k+64]
        let computedHash = Keccak.sha3_256(ek)
        guard constantTimeEqual(computedHash, storedHash) else {
            throw Error.invalidSecretKeyHash
        }

        var tHat = [[Int32]](repeating: [], count: k)
        for i in 0..<k {
            tHat[i] = byteDecode12(ek, offset: i * 384)
        }
        let rho = Array(ek[dkPkeBytes..<publicKeyBytes])

        let mPrime = pkeDecrypt(dkPke: dk, ciphertext: ct)
        var gIn = [UInt8]()
        gIn.reserveCapacity(64)
        gIn.append(contentsOf: mPrime)
        gIn.append(contentsOf: storedHash)
        let kr = Keccak.sha3_512(gIn)
        let kPrime = Array(kr[0..<32])
        let rPrime = Array(kr[32..<64])

        var jIn = [UInt8]()
        jIn.reserveCapacity(32 + ciphertextBytes)
        jIn.append(contentsOf: z)
        jIn.append(contentsOf: ct)
        let kBar = Keccak.shake256(jIn, outputLength: 32)

        let ctPrime = pkeEncrypt(tHat: tHat, rho: rho, msg: mPrime, rSeed: rPrime)
        let selected = constantTimeSelect(equal: constantTimeEqual(ct, ctPrime), ifTrue: kPrime, ifFalse: kBar)
        return Data(selected)
    }

    // MARK: - K-PKE Encrypt / Decrypt (FIPS 203 Algorithms 14 & 15)

    private static func pkeEncrypt(tHat: [[Int32]], rho: [UInt8], msg: [UInt8], rSeed: [UInt8]) -> [UInt8] {
        var rHat = [[Int32]](repeating: [], count: k)
        for i in 0..<k {
            rHat[i] = ntt(samplePolyCBD2(prf2(sigma: rSeed, nonce: UInt8(i))))
        }

        var ct = [UInt8](repeating: 0, count: ciphertextBytes)

        // u = NTT^-1(A^T o rHat) + e1
        for i in 0..<k {
            var acc = [Int32](repeating: 0, count: n)
            for j in 0..<k {
                let aJI = sampleNTT(rho: rho, x: UInt8(i), y: UInt8(j))
                multiplyNTTAccum(&acc, aJI, rHat[j])
            }
            var uPoly = nttInverse(acc)
            let e1 = samplePolyCBD2(prf2(sigma: rSeed, nonce: UInt8(k + i)))
            for m in 0..<n {
                var v = uPoly[m] + e1[m]
                if v >= q { v -= q }
                uPoly[m] = v
            }
            compressEncode11(uPoly, into: &ct, offset: i * duBytes)
        }

        // v = NTT^-1(tHat^T o rHat) + e2 + Decompress_1(msg)
        var vAcc = [Int32](repeating: 0, count: n)
        for j in 0..<k {
            multiplyNTTAccum(&vAcc, tHat[j], rHat[j])
        }
        var vPoly = nttInverse(vAcc)
        let e2 = samplePolyCBD2(prf2(sigma: rSeed, nonce: UInt8(2 * k)))
        let mu = decodeDecompress1(msg)
        for m in 0..<n {
            var v = vPoly[m] + e2[m] + mu[m]
            while v >= q { v -= q }
            vPoly[m] = v
        }
        compressEncode5(vPoly, into: &ct, offset: k * duBytes)
        return ct
    }

    private static func pkeDecrypt(dkPke: [UInt8], ciphertext ct: [UInt8]) -> [UInt8] {
        var acc = [Int32](repeating: 0, count: n)
        for i in 0..<k {
            let uHat = ntt(decodeDecompress11(ct, offset: i * duBytes))
            let sHat = byteDecode12(dkPke, offset: i * 384)
            multiplyNTTAccum(&acc, sHat, uHat)
        }
        let sDotU = nttInverse(acc)
        let vPoly = decodeDecompress5(ct, offset: k * duBytes)
        var w = [Int32](repeating: 0, count: n)
        for m in 0..<n {
            var diff = vPoly[m] - sDotU[m]
            if diff < 0 { diff += q }
            w[m] = diff
        }
        return compressEncode1(w)
    }

    // MARK: - NTT & Polynomial Arithmetic (FIPS 203 Algorithms 9, 10, 11, 12)

    private static func ntt(_ input: [Int32]) -> [Int32] {
        var f = input
        var i = 1
        var len = 128
        while len >= 2 {
            var start = 0
            while start < n {
                let z = zetas[i]
                i += 1
                for j in start..<(start + len) {
                    let t = (z * f[j + len]) % q
                    var a = f[j] + t
                    if a >= q { a -= q }
                    var b = f[j] - t
                    if b < 0 { b += q }
                    f[j] = a
                    f[j + len] = b
                }
                start += 2 * len
            }
            len >>= 1
        }
        return f
    }

    private static func nttInverse(_ input: [Int32]) -> [Int32] {
        var f = input
        var i = 127
        var len = 2
        while len <= 128 {
            var start = 0
            while start < n {
                let z = zetas[i]
                i -= 1
                for j in start..<(start + len) {
                    let t = f[j]
                    var sum = t + f[j + len]
                    if sum >= q { sum -= q }
                    f[j] = sum
                    var diff = f[j + len] - t
                    if diff < 0 { diff += q }
                    f[j + len] = (z * diff) % q
                }
                start += 2 * len
            }
            len <<= 1
        }
        for j in 0..<n {
            f[j] = (f[j] * inv128ModQ) % q
        }
        return f
    }

    private static func multiplyNTTAccum(_ acc: inout [Int32], _ a: [Int32], _ b: [Int32]) {
        for i in 0..<128 {
            let idx = i << 1
            let a0 = a[idx]
            let a1 = a[idx + 1]
            let b0 = b[idx]
            let b1 = b[idx + 1]
            let a1b1 = (a1 * b1) % q
            let c0 = (a0 * b0 + a1b1 * gammas[i]) % q
            let c1 = (a0 * b1 + a1 * b0) % q
            var r0 = acc[idx] + c0
            if r0 >= q { r0 -= q }
            var r1 = acc[idx + 1] + c1
            if r1 >= q { r1 -= q }
            acc[idx] = r0
            acc[idx + 1] = r1
        }
    }

    // MARK: - Sampling (FIPS 203 Algorithms 7 & 8)

    private static func sampleNTT(rho: [UInt8], x: UInt8, y: UInt8) -> [Int32] {
        var seed = [UInt8]()
        seed.reserveCapacity(34)
        seed.append(contentsOf: rho)
        seed.append(x)
        seed.append(y)
        var xof = Keccak.Shake128(input: seed)
        var poly = [Int32](repeating: 0, count: n)
        var j = 0
        while j < n {
            let block = xof.squeezeBlock() // 168 bytes = 56 * 3 bytes
            var p = 0
            while p < block.count && j < n {
                let b0 = Int32(block[p])
                let b1 = Int32(block[p + 1])
                let b2 = Int32(block[p + 2])
                let d1 = b0 | ((b1 & 0x0F) << 8)
                let d2 = (b1 >> 4) | (b2 << 4)
                if d1 < q {
                    poly[j] = d1
                    j += 1
                }
                if d2 < q && j < n {
                    poly[j] = d2
                    j += 1
                }
                p += 3
            }
        }
        return poly
    }

    private static func prf2(sigma: [UInt8], nonce: UInt8) -> [UInt8] {
        var input = [UInt8]()
        input.reserveCapacity(33)
        input.append(contentsOf: sigma)
        input.append(nonce)
        return Keccak.shake256(input, outputLength: 128)
    }

    private static func samplePolyCBD2(_ bytes: [UInt8]) -> [Int32] {
        var poly = [Int32](repeating: 0, count: n)
        for i in 0..<n {
            let byte = bytes[i >> 1]
            let nibble = (byte >> ((i & 1) << 2)) & 0x0F
            let a = Int32((nibble & 1) + ((nibble >> 1) & 1))
            let b = Int32(((nibble >> 2) & 1) + ((nibble >> 3) & 1))
            var diff = a - b
            if diff < 0 { diff += q }
            poly[i] = diff
        }
        return poly
    }

    // MARK: - Byte Encoding & Compression (FIPS 203 §4.2.1)

    private static func byteEncode12(_ poly: [Int32], into out: inout [UInt8], offset: Int) {
        for i in 0..<128 {
            let t0 = UInt32(poly[i << 1])
            let t1 = UInt32(poly[(i << 1) + 1])
            let o = offset + i * 3
            out[o] = UInt8(t0 & 0xFF)
            out[o + 1] = UInt8(((t0 >> 8) & 0x0F) | ((t1 & 0x0F) << 4))
            out[o + 2] = UInt8((t1 >> 4) & 0xFF)
        }
    }

    private static func byteDecode12(_ src: [UInt8], offset: Int) -> [Int32] {
        var poly = [Int32](repeating: 0, count: n)
        for i in 0..<128 {
            let o = offset + i * 3
            let b0 = Int32(src[o])
            let b1 = Int32(src[o + 1])
            let b2 = Int32(src[o + 2])
            let t0 = b0 | ((b1 & 0x0F) << 8)
            let t1 = (b1 >> 4) | (b2 << 4)
            poly[i << 1] = t0 >= q ? t0 - q : t0
            poly[(i << 1) + 1] = t1 >= q ? t1 - q : t1
        }
        return poly
    }

    private static func byteDecode12Checked(_ src: [UInt8], offset: Int) throws -> [Int32] {
        var poly = [Int32](repeating: 0, count: n)
        for i in 0..<128 {
            let o = offset + i * 3
            let b0 = Int32(src[o])
            let b1 = Int32(src[o + 1])
            let b2 = Int32(src[o + 2])
            let t0 = b0 | ((b1 & 0x0F) << 8)
            let t1 = (b1 >> 4) | (b2 << 4)
            guard t0 < q && t1 < q else { throw Error.invalidPublicKeyModulus }
            poly[i << 1] = t0
            poly[(i << 1) + 1] = t1
        }
        return poly
    }

    @inline(__always)
    private static func compress(_ x: Int32, bits d: Int) -> UInt32 {
        let mask = UInt64((1 << d) - 1)
        let num = (UInt64(x) << d) + 1664
        return UInt32((num / 3329) & mask)
    }

    @inline(__always)
    private static func decompress(_ y: UInt32, bits d: Int) -> Int32 {
        Int32(((UInt64(y) * 3329) + UInt64(1 << (d - 1))) >> d)
    }

    private static func compressEncode1(_ poly: [Int32]) -> [UInt8] {
        var out = [UInt8](repeating: 0, count: 32)
        for i in 0..<32 {
            var byte: UInt8 = 0
            for b in 0..<8 {
                let bit = UInt8(compress(poly[(i << 3) + b], bits: 1))
                byte |= (bit << b)
            }
            out[i] = byte
        }
        return out
    }

    private static func decodeDecompress1(_ src: [UInt8]) -> [Int32] {
        var poly = [Int32](repeating: 0, count: n)
        for i in 0..<32 {
            let byte = src[i]
            for b in 0..<8 {
                let bit = UInt32((byte >> b) & 1)
                poly[(i << 3) + b] = decompress(bit, bits: 1)
            }
        }
        return poly
    }

    private static func compressEncode5(_ poly: [Int32], into out: inout [UInt8], offset: Int) {
        for i in 0..<32 {
            let j = i << 3
            let o = offset + i * 5
            let t0 = compress(poly[j], bits: 5)
            let t1 = compress(poly[j + 1], bits: 5)
            let t2 = compress(poly[j + 2], bits: 5)
            let t3 = compress(poly[j + 3], bits: 5)
            let t4 = compress(poly[j + 4], bits: 5)
            let t5 = compress(poly[j + 5], bits: 5)
            let t6 = compress(poly[j + 6], bits: 5)
            let t7 = compress(poly[j + 7], bits: 5)
            out[o] = UInt8((t0 | (t1 << 5)) & 0xFF)
            out[o + 1] = UInt8(((t1 >> 3) | (t2 << 2) | (t3 << 7)) & 0xFF)
            out[o + 2] = UInt8(((t3 >> 1) | (t4 << 4)) & 0xFF)
            out[o + 3] = UInt8(((t4 >> 4) | (t5 << 1) | (t6 << 6)) & 0xFF)
            out[o + 4] = UInt8(((t6 >> 2) | (t7 << 3)) & 0xFF)
        }
    }

    private static func decodeDecompress5(_ src: [UInt8], offset: Int) -> [Int32] {
        var poly = [Int32](repeating: 0, count: n)
        for i in 0..<32 {
            let j = i << 3
            let o = offset + i * 5
            let b0 = UInt32(src[o])
            let b1 = UInt32(src[o + 1])
            let b2 = UInt32(src[o + 2])
            let b3 = UInt32(src[o + 3])
            let b4 = UInt32(src[o + 4])
            poly[j] = decompress(b0 & 0x1F, bits: 5)
            poly[j + 1] = decompress((b0 >> 5) | ((b1 & 0x03) << 3), bits: 5)
            poly[j + 2] = decompress((b1 >> 2) & 0x1F, bits: 5)
            poly[j + 3] = decompress((b1 >> 7) | ((b2 & 0x0F) << 1), bits: 5)
            poly[j + 4] = decompress((b2 >> 4) | ((b3 & 0x01) << 4), bits: 5)
            poly[j + 5] = decompress((b3 >> 1) & 0x1F, bits: 5)
            poly[j + 6] = decompress((b3 >> 6) | ((b4 & 0x07) << 2), bits: 5)
            poly[j + 7] = decompress(b4 >> 3, bits: 5)
        }
        return poly
    }

    private static func compressEncode11(_ poly: [Int32], into out: inout [UInt8], offset: Int) {
        for i in 0..<32 {
            let j = i << 3
            let o = offset + i * 11
            let t0 = compress(poly[j], bits: 11)
            let t1 = compress(poly[j + 1], bits: 11)
            let t2 = compress(poly[j + 2], bits: 11)
            let t3 = compress(poly[j + 3], bits: 11)
            let t4 = compress(poly[j + 4], bits: 11)
            let t5 = compress(poly[j + 5], bits: 11)
            let t6 = compress(poly[j + 6], bits: 11)
            let t7 = compress(poly[j + 7], bits: 11)
            out[o] = UInt8(t0 & 0xFF)
            out[o + 1] = UInt8(((t0 >> 8) | (t1 << 3)) & 0xFF)
            out[o + 2] = UInt8(((t1 >> 5) | (t2 << 6)) & 0xFF)
            out[o + 3] = UInt8((t2 >> 2) & 0xFF)
            out[o + 4] = UInt8(((t2 >> 10) | (t3 << 1)) & 0xFF)
            out[o + 5] = UInt8(((t3 >> 7) | (t4 << 4)) & 0xFF)
            out[o + 6] = UInt8(((t4 >> 4) | (t5 << 7)) & 0xFF)
            out[o + 7] = UInt8((t5 >> 1) & 0xFF)
            out[o + 8] = UInt8(((t5 >> 9) | (t6 << 2)) & 0xFF)
            out[o + 9] = UInt8(((t6 >> 6) | (t7 << 5)) & 0xFF)
            out[o + 10] = UInt8((t7 >> 3) & 0xFF)
        }
    }

    private static func decodeDecompress11(_ src: [UInt8], offset: Int) -> [Int32] {
        var poly = [Int32](repeating: 0, count: n)
        for i in 0..<32 {
            let j = i << 3
            let o = offset + i * 11
            let b0 = UInt32(src[o])
            let b1 = UInt32(src[o + 1])
            let b2 = UInt32(src[o + 2])
            let b3 = UInt32(src[o + 3])
            let b4 = UInt32(src[o + 4])
            let b5 = UInt32(src[o + 5])
            let b6 = UInt32(src[o + 6])
            let b7 = UInt32(src[o + 7])
            let b8 = UInt32(src[o + 8])
            let b9 = UInt32(src[o + 9])
            let b10 = UInt32(src[o + 10])
            poly[j] = decompress(b0 | ((b1 & 0x07) << 8), bits: 11)
            poly[j + 1] = decompress((b1 >> 3) | ((b2 & 0x3F) << 5), bits: 11)
            poly[j + 2] = decompress((b2 >> 6) | (b3 << 2) | ((b4 & 0x01) << 10), bits: 11)
            poly[j + 3] = decompress((b4 >> 1) | ((b5 & 0x0F) << 7), bits: 11)
            poly[j + 4] = decompress((b5 >> 4) | ((b6 & 0x7F) << 4), bits: 11)
            poly[j + 5] = decompress((b6 >> 7) | (b7 << 1) | ((b8 & 0x03) << 9), bits: 11)
            poly[j + 6] = decompress((b8 >> 2) | ((b9 & 0x1F) << 6), bits: 11)
            poly[j + 7] = decompress((b9 >> 5) | (b10 << 3), bits: 11)
        }
        return poly
    }

    // MARK: - Constant-Time Helpers & CSPRNG

    private static func constantTimeEqual(_ a: [UInt8], _ b: [UInt8]) -> Bool {
        guard a.count == b.count else { return false }
        var diff: UInt8 = 0
        for i in 0..<a.count {
            diff |= a[i] ^ b[i]
        }
        return diff == 0
    }

    private static func constantTimeSelect(equal: Bool, ifTrue a: [UInt8], ifFalse b: [UInt8]) -> [UInt8] {
        let mask: UInt8 = equal ? 0xFF : 0x00
        var out = [UInt8](repeating: 0, count: a.count)
        for i in 0..<a.count {
            out[i] = (a[i] & mask) | (b[i] & ~mask)
        }
        return out
    }

    private static func randomBytes(count: Int) -> Data {
        var bytes = [UInt8](repeating: 0, count: count)
        let status = SecRandomCopyBytes(kSecRandomDefault, count, &bytes)
        precondition(status == errSecSuccess, "SecRandomCopyBytes failed with status \(status)")
        return Data(bytes)
    }

    // MARK: - FIPS 202 Keccak-f[1600] / SHA3-256 / SHA3-512 / SHAKE128 / SHAKE256

    internal enum Keccak {
        private static let roundConstants: [UInt64] = [
            0x0000000000000001, 0x0000000000008082, 0x800000000000808A, 0x8000000080008000,
            0x000000000000808B, 0x0000000080000001, 0x8000000080008081, 0x8000000000008009,
            0x000000000000008A, 0x0000000000000088, 0x0000000080008009, 0x000000008000000A,
            0x000000008000808B, 0x800000000000008B, 0x8000000000008089, 0x8000000000008003,
            0x8000000000008002, 0x8000000000000080, 0x000000000000800A, 0x800000008000000A,
            0x8000000080008081, 0x8000000000008080, 0x0000000080000001, 0x8000000080008008,
        ]

        @inline(__always)
        private static func rotl(_ x: UInt64, _ n: Int) -> UInt64 {
            n == 0 ? x : ((x << n) | (x >> (64 - n)))
        }

        private static func permute(_ state: inout [UInt64]) {
            var c = [UInt64](repeating: 0, count: 5)
            var d = [UInt64](repeating: 0, count: 5)
            var b = [UInt64](repeating: 0, count: 5)

            for round in 0..<24 {
                // Theta
                for x in 0..<5 {
                    c[x] = state[x] ^ state[x + 5] ^ state[x + 10] ^ state[x + 15] ^ state[x + 20]
                }
                for x in 0..<5 {
                    d[x] = c[(x + 4) % 5] ^ rotl(c[(x + 1) % 5], 1)
                }
                for y in 0..<5 {
                    let row = y * 5
                    for x in 0..<5 {
                        state[row + x] ^= d[x]
                    }
                }

                // Rho & Pi
                var x = 1
                var y = 0
                var current = state[1]
                for t in 0..<24 {
                    let r = ((t + 1) * (t + 2) / 2) % 64
                    let nx = y
                    let ny = (2 * x + 3 * y) % 5
                    let nextIdx = nx + 5 * ny
                    let nextVal = state[nextIdx]
                    state[nextIdx] = rotl(current, r)
                    current = nextVal
                    x = nx
                    y = ny
                }

                // Chi
                for y in 0..<5 {
                    let row = y * 5
                    for x in 0..<5 { b[x] = state[row + x] }
                    for x in 0..<5 {
                        state[row + x] = b[x] ^ ((~b[(x + 1) % 5]) & b[(x + 2) % 5])
                    }
                }

                // Iota
                state[0] ^= roundConstants[round]
            }
        }

        private static func absorbAndPad(
            _ input: [UInt8],
            rate: Int,
            domainSeparator: UInt8
        ) -> [UInt64] {
            var state = [UInt64](repeating: 0, count: 25)
            var offset = 0
            while input.count - offset >= rate {
                xorBlock(&state, input, offset: offset, length: rate)
                permute(&state)
                offset += rate
            }
            var block = [UInt8](repeating: 0, count: rate)
            let rem = input.count - offset
            if rem > 0 {
                block.replaceSubrange(0..<rem, with: input[offset..<input.count])
            }
            block[rem] ^= domainSeparator
            block[rate - 1] ^= 0x80
            xorBlock(&state, block, offset: 0, length: rate)
            permute(&state)
            return state
        }

        private static func xorBlock(_ state: inout [UInt64], _ bytes: [UInt8], offset: Int, length: Int) {
            let lanes = length >> 3
            for i in 0..<lanes {
                let p = offset + (i << 3)
                var lane: UInt64 = 0
                for b in 0..<8 {
                    lane |= UInt64(bytes[p + b]) << (b << 3)
                }
                state[i] ^= lane
            }
        }

        private static func extractBytes(_ state: [UInt64], count: Int) -> [UInt8] {
            var out = [UInt8](repeating: 0, count: count)
            for i in 0..<count {
                let lane = state[i >> 3]
                out[i] = UInt8((lane >> ((i & 7) << 3)) & 0xFF)
            }
            return out
        }

        static func sha3_256(_ input: [UInt8]) -> [UInt8] {
            let state = absorbAndPad(input, rate: 136, domainSeparator: 0x06)
            return extractBytes(state, count: 32)
        }

        static func sha3_512(_ input: [UInt8]) -> [UInt8] {
            let state = absorbAndPad(input, rate: 72, domainSeparator: 0x06)
            return extractBytes(state, count: 64)
        }

        static func shake256(_ input: [UInt8], outputLength: Int) -> [UInt8] {
            let rate = 136
            var state = absorbAndPad(input, rate: rate, domainSeparator: 0x1F)
            var out = [UInt8]()
            out.reserveCapacity(outputLength)
            while out.count < outputLength {
                let take = min(rate, outputLength - out.count)
                out.append(contentsOf: extractBytes(state, count: take))
                if out.count < outputLength {
                    permute(&state)
                }
            }
            return out
        }

        struct Shake128 {
            private static let rate = 168
            private var state: [UInt64]
            private var firstBlock = true

            init(input: [UInt8]) {
                self.state = Keccak.absorbAndPad(input, rate: Self.rate, domainSeparator: 0x1F)
            }

            mutating func squeezeBlock() -> [UInt8] {
                if !firstBlock {
                    Keccak.permute(&state)
                }
                firstBlock = false
                return Keccak.extractBytes(state, count: Self.rate)
            }
        }
    }
}
