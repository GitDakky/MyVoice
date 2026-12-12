// Draw the application icon with Core Graphics; no Xcode asset compiler required.
import AppKit
let out = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let pixels = size * scale
        let ctx = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
                            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        ctx.scaleBy(x: CGFloat(pixels)/1024, y: CGFloat(pixels)/1024)
        ctx.addPath(CGPath(roundedRect: CGRect(x: 76, y: 76, width: 872, height: 872), cornerWidth: 192, cornerHeight: 192, transform: nil))
        ctx.clip()
        let colors = [CGColor(red: 0.04, green: 0.22, blue: 0.25, alpha: 1), CGColor(red: 0.03, green: 0.63, blue: 0.55, alpha: 1)] as CFArray
        ctx.drawLinearGradient(CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors, locations: [0,1])!, start: .zero, end: CGPoint(x: 920, y: 970), options: [.drawsAfterEndLocation])
        ctx.setLineCap(.round); ctx.setLineWidth(64)
        for (i,h) in [64, 212, 408, 282, 130, 30].enumerated() {
            let x = CGFloat(232 + i * 112)
            ctx.setStrokeColor(i == 5 ? CGColor(red: 0.81, green: 1, blue: 0.52, alpha: 1) : CGColor(gray: 1, alpha: 1))
            ctx.move(to: CGPoint(x:x, y:512-CGFloat(h)/2)); ctx.addLine(to: CGPoint(x:x,y:512+CGFloat(h)/2)); ctx.strokePath()
        }
        let data = NSBitmapImageRep(cgImage: ctx.makeImage()!).representation(using:.png, properties:[:])!
        try data.write(to: out.appendingPathComponent("icon_\(size)x\(size)"+(scale == 2 ? "@2x" : "")+".png"))
    }
}
