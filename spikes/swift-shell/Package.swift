// swift-tools-version: 6.0
// FORK(swift-shell): the CAM-3350 spike. Not part of the app's build; `./run` builds it.
import Foundation
import PackageDescription

let here = URL(fileURLWithPath: #filePath).deletingLastPathComponent().path
let headers = "\(here)/.vt/include"  // not the submodule's: its module.modulemap would claim them for the app's GhosttyKit
let vtLib = "\(here)/.vt/lib"
// The app target needs AppKit and libghostty-vt; `swift test` of the wire code needs neither.
let coreOnly = ProcessInfo.processInfo.environment["SPIKE_CORE_ONLY"] == "1"

var targets: [Target] = [
    .target(name: "ShellCore"),
    .testTarget(name: "ShellCoreTests", dependencies: ["ShellCore"]),
]
if !coreOnly {
    targets += [
        .target(name: "CGhosttyVt", cSettings: [.unsafeFlags(["-I", headers])]),
        .target(
            name: "GhosttyTerm", dependencies: ["CGhosttyVt"],
            swiftSettings: [.unsafeFlags(["-Xcc", "-I", "-Xcc", headers])],
            linkerSettings: [.unsafeFlags(["-L", vtLib]), .linkedLibrary("ghostty-vt")]),
    ]
    #if os(macOS)
        targets.append(
            .executableTarget(
                name: "AstrolabeSpike", dependencies: ["ShellCore", "GhosttyTerm"],
                swiftSettings: [.unsafeFlags(["-Xcc", "-I", "-Xcc", headers])],
                linkerSettings: [
                    .linkedFramework("AppKit"), .linkedFramework("Metal"), .linkedFramework("QuartzCore"),
                ]))
    #endif
}

let package = Package(
    name: "swift-shell",
    platforms: [.macOS(.v14)],
    targets: targets,
    swiftLanguageModes: [.v5]
)
