import Foundation

/// Sandboxed file service backed by `Documents/DeskBridgeShared/`, exposed in the iOS Files app.
/// Strictly blocks path traversal outside the sandbox root.
public final class iOSFileService {
    public let rootURL: URL
    private let fm = FileManager.default
    private var incomingUploads: [String: IncomingUpload] = [:]

    private struct IncomingUpload {
        let fileURL: URL
        let totalChunks: Int
        var chunks: [Data?]
        var received: Int = 0
    }

    public init() {
        let docs = fm.urls(for: .documentDirectory, in: .userDomainMask).first ?? fm.temporaryDirectory
        let root = docs.appendingPathComponent("DeskBridgeShared", isDirectory: true)
        try? fm.createDirectory(at: root, withIntermediateDirectories: true)
        self.rootURL = root.resolvingSymlinksInPath().standardizedFileURL
    }

    private func resolveSafeURL(_ rawPath: String?) -> URL? {
        guard let rawPath, !rawPath.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return rootURL
        }
        let candidate: URL
        if rawPath.hasPrefix("/") {
            candidate = URL(fileURLWithPath: rawPath).resolvingSymlinksInPath().standardizedFileURL
        } else {
            candidate = rootURL.appendingPathComponent(rawPath).resolvingSymlinksInPath().standardizedFileURL
        }
        let rootPath = rootURL.path
        if candidate.path == rootPath || candidate.path.hasPrefix(rootPath + "/") {
            return candidate
        }
        return nil
    }

    public func listDirectory(path: String?) -> DirListResult {
        let shortcuts = [ShortcutEntry(label: "DeskBridge Shared", path: rootURL.path)]
        guard let target = resolveSafeURL(path) else {
            return DirListResult(path: rootURL.path, parentPath: nil, shortcuts: shortcuts, entries: [], error: "Access restricted to DeskBridge Shared folder.")
        }
        do {
            let urls = try fm.contentsOfDirectory(
                at: target,
                includingPropertiesForKeys: [.isDirectoryKey, .fileSizeKey, .contentModificationDateKey],
                options: [.skipsHiddenFiles]
            )
            let entries: [FileEntry] = urls.compactMap { url in
                let vals = try? url.resourceValues(forKeys: [.isDirectoryKey, .fileSizeKey, .contentModificationDateKey])
                let isDir = vals?.isDirectory ?? false
                let size = Int64(vals?.fileSize ?? 0)
                let mod = Int64((vals?.contentModificationDate?.timeIntervalSince1970 ?? 0) * 1000)
                return FileEntry(name: url.lastPathComponent, path: url.path, isDirectory: isDir, size: size, modifiedAt: mod)
            }
            .sorted { a, b in
                if a.isDirectory != b.isDirectory { return a.isDirectory }
                return a.name.localizedCaseInsensitiveCompare(b.name) == .orderedAscending
            }

            let parent: String? = (target.path == rootURL.path) ? nil : target.deletingLastPathComponent().path
            return DirListResult(path: target.path, parentPath: parent, shortcuts: shortcuts, entries: entries, error: nil)
        } catch {
            return DirListResult(path: target.path, parentPath: nil, shortcuts: shortcuts, entries: [], error: error.localizedDescription)
        }
    }

    public func makeDirectory(path: String) -> (ok: Bool, error: String?) {
        guard let target = resolveSafeURL(path) else {
            return (false, "Access restricted to DeskBridge Shared folder.")
        }
        do {
            try fm.createDirectory(at: target, withIntermediateDirectories: true)
            return (true, nil)
        } catch {
            return (false, error.localizedDescription)
        }
    }

    public func startUpload(transferId: String, fileName: String, targetDir: String?, totalChunks: Int64) -> String? {
        let dir = resolveSafeURL(targetDir) ?? rootURL
        let safeName = URL(fileURLWithPath: fileName).lastPathComponent
        let dest = dir.appendingPathComponent(safeName)
        let count = max(1, min(50_000, Int(totalChunks)))
        incomingUploads[transferId] = IncomingUpload(fileURL: dest, totalChunks: count, chunks: Array(repeating: nil, count: count))
        return nil
    }

    public func appendUploadChunk(transferId: String, index: Int64, dataBase64: String) -> String? {
        guard var upload = incomingUploads[transferId],
              index >= 0, Int(index) < upload.chunks.count else {
            return "Invalid upload chunk"
        }
        guard let bytes = Data(base64Encoded: dataBase64.trimmingCharacters(in: .whitespacesAndNewlines), options: .ignoreUnknownCharacters) else {
            return "Invalid Base64 chunk"
        }
        if upload.chunks[Int(index)] == nil {
            upload.chunks[Int(index)] = bytes
            upload.received += 1
            incomingUploads[transferId] = upload
        }
        return nil
    }

    public func finishUpload(transferId: String) -> (savedPath: String?, error: String?) {
        guard let upload = incomingUploads.removeValue(forKey: transferId) else {
            return (nil, "Upload session not found")
        }
        guard upload.received == upload.totalChunks else {
            return (nil, "Incomplete upload")
        }
        var data = Data()
        for part in upload.chunks {
            if let part { data.append(part) }
        }
        do {
            try data.write(to: upload.fileURL)
            return (upload.fileURL.path, nil)
        } catch {
            return (nil, error.localizedDescription)
        }
    }

    public func readFileForDownload(remotePath: String) -> (fileName: String, data: Data)? {
        guard let url = resolveSafeURL(remotePath),
              let data = try? Data(contentsOf: url) else {
            return nil
        }
        return (url.lastPathComponent, data)
    }

    public func listLocalFiles() -> [URL] {
        (try? fm.contentsOfDirectory(at: rootURL, includingPropertiesForKeys: nil, options: [.skipsHiddenFiles])) ?? []
    }
}
