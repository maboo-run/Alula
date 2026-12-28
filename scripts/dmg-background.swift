import CoreGraphics
import CoreText
import Foundation
import ImageIO

guard CommandLine.arguments.count == 3 else {
  print("Usage: swift scripts/dmg-background.swift OUTPUT_DIRECTORY VERSION")
  exit(1)
}
let dir = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let version = CommandLine.arguments[2]
try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
let target = dir.appendingPathComponent("install.tiff")
let tiff = CGImageDestinationCreateWithURL(target as CFURL, "public.tiff" as CFString, 2, nil)!
let space = CGColorSpace(name: CGColorSpace.sRGB)!
let width = 640
let height = 350
// Finder's saved height includes the title bar and frame.
let visibleHeight = CGFloat(height - 35)
func color(_ hex: Int, _ opacity: CGFloat = 1) -> CGColor {
  CGColor(
    colorSpace: space,
    components: [
      CGFloat(hex >> 16) / 255, CGFloat((hex >> 8) & 255) / 255, CGFloat(hex & 255) / 255, opacity,
    ])!
}
for scale in [1, 2] {
  let g = CGContext(
    data: nil, width: width * scale, height: height * scale, bitsPerComponent: 8,
    bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
  g.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
  let gradient = CGGradient(
    colorsSpace: space, colors: [color(0xf6fbff), color(0xe6f2ff), color(0xddebff)] as CFArray,
    locations: [0, 0.58, 1])!
  g.drawLinearGradient(
    gradient, start: CGPoint(x: 90, y: 340), end: CGPoint(x: 530, y: 0),
    options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
  // Thin, curved edges follow the wing motif in the Alula icon.
  for i in 0..<5 {
    let d = CGFloat(i) * 13
    g.setStrokeColor(color(0x619bee, 0.11 - CGFloat(i) * 0.015))
    g.setLineWidth(1)
    g.move(to: CGPoint(x: -20, y: 208 + d))
    g.addCurve(
      to: CGPoint(x: 228 + d, y: -15), control1: CGPoint(x: 18 + d, y: 100),
      control2: CGPoint(x: 96, y: 32 + d))
    g.strokePath()
    g.move(to: CGPoint(x: 408 - d, y: 366))
    g.addCurve(
      to: CGPoint(x: 652, y: 154 - d), control1: CGPoint(x: 552, y: 317 - d),
      control2: CGPoint(x: 604 - d, y: 270))
    g.strokePath()
  }
  func label(_ string: String, font: String, pts: CGFloat, baseline: CGFloat, ink: Int) {
    let attrs =
      [
        kCTFontAttributeName: CTFontCreateWithName(font as CFString, pts, nil),
        kCTForegroundColorAttributeName: color(ink),
      ] as CFDictionary
    let line = CTLineCreateWithAttributedString(
      CFAttributedStringCreate(nil, string as CFString, attrs))
    let len = CTLineGetTypographicBounds(line, nil, nil, nil)
    g.textPosition = CGPoint(x: (CGFloat(width) - len) / 2, y: CGFloat(height) - baseline)
    CTLineDraw(line, g)
  }
  label("安装 Alula", font: "PingFangSC-Semibold", pts: 25, baseline: 60, ink: 0x102f55)
  label("将 Alula 拖入「应用程序」文件夹", font: "PingFangSC-Regular", pts: 15, baseline: 91, ink: 0x35577e)
  label(
    "Alula \(version)   ·   Apple Silicon   ·   macOS 13+", font: "HelveticaNeue-Medium", pts: 12,
    baseline: visibleHeight - 27, ink: 0x496887)
  let y = CGFloat(height - 188)
  g.setLineCap(.round)
  g.setLineJoin(.round)
  g.setLineWidth(3.6)
  g.setStrokeColor(color(0x3575da))
  g.move(to: CGPoint(x: 288, y: y))
  g.addLine(to: CGPoint(x: 352, y: y))
  g.move(to: CGPoint(x: 339, y: y + 13))
  g.addLine(to: CGPoint(x: 352, y: y))
  g.addLine(to: CGPoint(x: 339, y: y - 13))
  g.strokePath()
  let dpi = 72 * scale
  let options: [CFString: Any] = [
    kCGImagePropertyDPIWidth: dpi, kCGImagePropertyDPIHeight: dpi,
    kCGImagePropertyTIFFDictionary: [
      kCGImagePropertyTIFFXResolution: dpi, kCGImagePropertyTIFFYResolution: dpi,
      kCGImagePropertyTIFFResolutionUnit: 2, kCGImagePropertyTIFFCompression: 5,
    ],
  ]
  CGImageDestinationAddImage(tiff, g.makeImage()!, options as CFDictionary)
}
precondition(CGImageDestinationFinalize(tiff))

// Derive both previews from the file Finder will actually read.
let source = CGImageSourceCreateWithURL(target as CFURL, nil)!
precondition(CGImageSourceGetCount(source) == 2)
for scale in [1, 2] {
  let image = CGImageSourceCreateImageAtIndex(source, scale - 1, nil)!
  let url = dir.appendingPathComponent("layout-\(scale)x.png")
  let dst = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil)!
  CGImageDestinationAddImage(dst, image, nil)
  precondition(CGImageDestinationFinalize(dst))
}
