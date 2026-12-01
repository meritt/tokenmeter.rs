// swift-tools-version: 6.4
import Foundation
import PackageDescription

let release: (url: String, checksum: String)? = (url: "https://github.com/meritt/tokenmeter.rs/releases/download/v0.2.0/tokenmeter-v0.2.0-xcframework.zip", checksum: "bb7097e02fada05768df70cf395664abf41f78c173e6cfa9dd4f91a2df69f23c")

let local = "packages/swift/TokenMeterFFI.xcframework"
let ffi: Target
if FileManager.default.fileExists(atPath: Context.packageDirectory + "/" + local) {
    ffi = .binaryTarget(name: "TokenMeterFFI", path: local)
} else if let release {
    ffi = .binaryTarget(name: "TokenMeterFFI", url: release.url, checksum: release.checksum)
} else {
    fatalError("no released TokenMeterFFI yet: build \(local) with `cargo xtask xcframework`")
}

let package = Package(
    name: "TokenMeter",
    platforms: [.macOS(.v27)],
    products: [
        .library(name: "TokenMeter", targets: ["TokenMeter"]),
    ],
    targets: [
        ffi,
        .target(name: "TokenMeter", dependencies: ["TokenMeterFFI"], path: "packages/swift/Sources/TokenMeter"),
        .testTarget(name: "TokenMeterTests", dependencies: ["TokenMeter"], path: "packages/swift/Tests/TokenMeterTests"),
    ]
)
