// Conditional compilation by platform ---------------------------------
// Only the declaration whose `@Platform` set contains the compilation target
// is kept. Repeated annotations union their targets, and one annotation can
// list several platforms at once.

import { Console } from "std/process"
import { Platform, PlatformTarget } from "std"

@Platform(PlatformTarget.MacOS)
function platformName(): String {
  return "macOS"
}

@Platform(PlatformTarget.Linux)
function platformName(): String {
  return "Linux"
}

@Platform(PlatformTarget.Windows)
function platformName(): String {
  return "Windows"
}

// `MacOS`, `Linux`, and `Windows` share one declaration.
@Platform(PlatformTarget.MacOS, PlatformTarget.Linux, PlatformTarget.Windows)
function supportedTargets(): String {
  return "macos+linux+windows"
}

function main(): void {
  Console.info("platform=" + platformName())
  Console.info("supported=" + supportedTargets())
}

main()
