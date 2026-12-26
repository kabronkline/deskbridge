import Darwin
import Foundation
import UIKit

public enum iOSSystemDiagnostics {
    @MainActor
    public static func collect(broadcastActive: Bool) -> SystemTelemetry {
        let device = UIDevice.current
        device.isBatteryMonitoringEnabled = true
        let info = ProcessInfo.processInfo

        let osPrefix = device.userInterfaceIdiom == .pad ? "iPadOS" : "iOS"
        let osRelease = "\(osPrefix) \(device.systemVersion)"

        let totalMem = info.physicalMemory
        let usedMem = currentAppMemoryBytes()

        var disks: [DiskTelemetry] = []
        let homeURL = URL(fileURLWithPath: NSHomeDirectory())
        if let vals = try? homeURL.resourceValues(forKeys: [.volumeTotalCapacityKey, .volumeAvailableCapacityForImportantUsageKey]),
           let total = vals.volumeTotalCapacity {
            let free = UInt64(max(0, vals.volumeAvailableCapacityForImportantUsage ?? 0))
            disks.append(DiskTelemetry(mount: "iOS Storage", totalBytes: UInt64(max(0, total)), freeBytes: free))
        }

        let nets = collectNetworkInterfaces()

        // Actionable iOS device status rows displayed cleanly in the Technician Diagnostics panel
        let batteryLevel = device.batteryLevel >= 0 ? "\(Int((device.batteryLevel * 100).rounded()))%" : "Unknown"
        let batteryStateStr: String = {
            switch device.batteryState {
            case .charging: return "Charging"
            case .full: return "Full"
            case .unplugged: return "Unplugged"
            default: return "Unknown"
            }
        }()
        let thermalStr: String = {
            switch info.thermalState {
            case .nominal: return "Nominal"
            case .fair: return "Fair"
            case .serious: return "Serious"
            case .critical: return "Critical"
            @unknown default: return "Unknown"
            }
        }()

        let statusRows: [ProcessTelemetry] = [
            ProcessTelemetry(pid: 1, name: "Battery: \(batteryLevel) (\(batteryStateStr))", cpu: batteryLevel, memory: nil),
            ProcessTelemetry(pid: 2, name: "Thermal State: \(thermalStr)", cpu: nil, memory: nil),
            ProcessTelemetry(pid: 3, name: "Low Power Mode: \(info.isLowPowerModeEnabled ? "ON" : "OFF")", cpu: nil, memory: nil),
            ProcessTelemetry(pid: 4, name: "ReplayKit Screen Share: \(broadcastActive ? "LIVE" : "Idle")", cpu: nil, memory: nil),
            ProcessTelemetry(pid: 5, name: "DeskBridge App Memory", cpu: nil, memory: CodeUtils.formatBytes(usedMem)),
        ]

        return SystemTelemetry(
            hostname: device.name,
            platform: "darwin",
            osRelease: osRelease,
            arch: "arm64",
            uptimeSeconds: UInt64(max(0, info.systemUptime)),
            cpuModel: hardwareIdentifier(),
            cpuCores: info.processorCount,
            cpuLoadPercent: 0,
            memoryTotalBytes: totalMem,
            memoryUsedBytes: usedMem,
            disks: disks,
            networkInterfaces: nets,
            processes: statusRows,
            timestamp: Int64(Date().timeIntervalSince1970 * 1000)
        )
    }

    private static func hardwareIdentifier() -> String {
        var sysinfo = utsname()
        uname(&sysinfo)
        return withUnsafePointer(to: &sysinfo.machine) {
            $0.withMemoryRebound(to: CChar.self, capacity: 1) {
                String(cString: $0)
            }
        }
    }

    private static func currentAppMemoryBytes() -> UInt64 {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size) / 4
        let result = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        return (result == KERN_SUCCESS) ? UInt64(info.phys_footprint) : 0
    }

    private static func collectNetworkInterfaces() -> [NetTelemetry] {
        var results: [NetTelemetry] = []
        var ifaddr: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddr) == 0, let firstAddr = ifaddr else { return results }
        defer { freeifaddrs(ifaddr) }

        var ptr: UnsafeMutablePointer<ifaddrs>? = firstAddr
        while let current = ptr {
            let flags = Int32(current.pointee.ifa_flags)
            let isUp = (flags & IFF_UP) != 0
            let isLoopback = (flags & IFF_LOOPBACK) != 0
            if isUp && !isLoopback, let sa = current.pointee.ifa_addr {
                let family = sa.pointee.sa_family
                if family == UInt8(AF_INET) || family == UInt8(AF_INET6) {
                    var hostname = [CChar](repeating: 0, count: Int(NI_MAXHOST))
                    if getnameinfo(sa, socklen_t(sa.pointee.sa_len), &hostname, socklen_t(hostname.count), nil, 0, NI_NUMERICHOST) == 0 {
                        let name = String(cString: current.pointee.ifa_name)
                        let addr = String(cString: hostname)
                        results.append(NetTelemetry(name: name, address: addr, family: family == UInt8(AF_INET) ? "IPv4" : "IPv6"))
                    }
                }
            }
            ptr = current.pointee.ifa_next
        }
        return results
    }
}
