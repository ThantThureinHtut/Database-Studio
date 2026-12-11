import AppKit
import Foundation

enum IconError: Error {
  case invalidSVG
  case renderingFailed(pixels: Int)
  case iconutilFailed(status: Int32)
}

@MainActor
func renderPNG(from icon: NSImage, pixels: Int) throws -> Data {
  guard
    let bitmap = NSBitmapImageRep(
      bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels,
      bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
      colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
    ),
    let context = NSGraphicsContext(bitmapImageRep: bitmap)
  else { throw IconError.renderingFailed(pixels: pixels) }

  NSGraphicsContext.saveGraphicsState()
  defer { NSGraphicsContext.restoreGraphicsState() }
  NSGraphicsContext.current = context
  context.imageInterpolation = .high
  icon.draw(in: NSRect(x: 0, y: 0, width: pixels, height: pixels))

  guard let png = bitmap.representation(using: .png, properties: [:]) else {
    throw IconError.renderingFailed(pixels: pixels)
  }
  return png
}

@MainActor
func writeIcon(from source: URL, to output: URL) throws {
  guard let icon = NSImage(contentsOf: source), icon.isValid, icon.size.width == icon.size.height
  else { throw IconError.invalidSVG }

  let files = FileManager.default
  let work = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
  let iconset = work.appendingPathComponent("DataStudio.iconset")
  try files.createDirectory(at: iconset, withIntermediateDirectories: true)
  defer { try? files.removeItem(at: work) }

  for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
      let suffix = scale == 2 ? "@2x" : ""
      let png = try renderPNG(from: icon, pixels: size * scale)
      try png.write(to: iconset.appendingPathComponent("icon_\(size)x\(size)\(suffix).png"))
    }
  }

  let generated = work.appendingPathComponent("DataStudio.icns")
  let iconutil = Process()
  iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
  iconutil.arguments = ["--convert", "icns", "--output", generated.path, iconset.path]
  try iconutil.run()
  iconutil.waitUntilExit()
  guard iconutil.terminationStatus == 0 else {
    throw IconError.iconutilFailed(status: iconutil.terminationStatus)
  }
  try Data(contentsOf: generated).write(to: output, options: .atomic)
}

guard CommandLine.arguments.count == 3 else {
  FileHandle.standardError.write(Data("Usage: swift draw-icon.swift source.svg output.icns\n".utf8))
  exit(2)
}

do {
  try writeIcon(
    from: URL(fileURLWithPath: CommandLine.arguments[1]),
    to: URL(fileURLWithPath: CommandLine.arguments[2])
  )
} catch {
  FileHandle.standardError.write(Data("Could not generate the DataStudio icon: \(error)\n".utf8))
  exit(1)
}
