// swift-tools-version: 6.0
// The macOS app. Build it with `macos/build.sh`, which first builds the Rust core
// (crates/fw-mac) and generates its Swift bindings into Sources/.

import Foundation
import PackageDescription

let repoRoot = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().path
// The Rust core: this Mac's own build, or the one for both Apple silicon and Intel that
// build.sh makes for a release (FW_UNIVERSAL=1).
let rustLib = ProcessInfo.processInfo.environment["FW_RUST_LIB"] ?? "\(repoRoot)/target/mac/release/libfw_mac.a"

let package = Package(
    name: "Foldwick",
    platforms: [.macOS("26.0")],
    targets: [
        // The C header UniFFI generates for the Rust core (copied in by build.sh).
        .target(name: "fw_macFFI", path: "Sources/fw_macFFI"),
        .executableTarget(
            name: "Foldwick",
            dependencies: ["fw_macFFI"],
            path: "Sources/Foldwick",
            linkerSettings: [
                // The static library by full path, so the linker never picks the .dylib next to it.
                .unsafeFlags([rustLib]),
                .linkedFramework("AppKit"),
                .linkedFramework("Quartz"),
                .linkedFramework("CoreWLAN"),
                .linkedFramework("CoreFoundation"),
                .linkedLibrary("iconv"),
            ]
        ),
    ],
    swiftLanguageModes: [.v5]
)
