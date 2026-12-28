import AppKit

let folder = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
func color(_ rgb: Int) -> NSColor {
    NSColor(srgbRed: CGFloat((rgb >> 16) & 255) / 255, green: CGFloat((rgb >> 8) & 255) / 255, blue: CGFloat(rgb & 255) / 255, alpha: 1)
}
func box(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat) -> NSBezierPath {
    NSBezierPath(roundedRect: NSRect(x:x,y:y,width:w,height:h), xRadius:r, yRadius:r)
}
let mobile = CommandLine.arguments.contains("--ios")
for side in (mobile ? [60,76] : [16,32,128,256,512]) {
    for density in (mobile ? (side == 60 ? [2,3] : [2]) : [1,2]) {
        let n=side*density
        let pixels=NSBitmapImageRep(bitmapDataPlanes:nil,pixelsWide:n,pixelsHigh:n,bitsPerSample:8,samplesPerPixel:4,hasAlpha:true,isPlanar:false,colorSpaceName:.deviceRGB,bytesPerRow:0,bitsPerPixel:0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current=NSGraphicsContext(bitmapImageRep:pixels)
        let scale=CGFloat(n)/1024
        NSGraphicsContext.current!.cgContext.scaleBy(x:scale,y:scale)
        let bg = mobile ? box(0,0,1024,1024,0) : box(101,101,822,822,187)
        NSGraphicsContext.saveGraphicsState()
        let shadow=NSShadow()
        shadow.shadowBlurRadius=25
        shadow.shadowOffset=NSSize(width:0,height:-18)
        shadow.shadowColor=NSColor.black.withAlphaComponent(0.22)
        shadow.set()
        color(0x315ad4).setFill()
        bg.fill()
        NSGraphicsContext.restoreGraphicsState()
        NSGradient(starting:color(0x628aff),ending:color(0x294ed2))!.draw(in:bg,angle:-90)
        let back=box(268,375,360,389,70)
        back.lineWidth=50
        color(0xbdd9ff).setStroke()
        back.stroke()
        let front=box(386,235,390,423,73)
        NSColor.white.setFill()
        front.fill()
        color(0x4168e4).setFill()
        box(461,485,238,52,26).fill()
        box(461,375,154,52,26).fill()
        NSGraphicsContext.restoreGraphicsState()
        let suffix=density==1 ? "" : "@\(density)x"
        let file=folder.appendingPathComponent("icon_\(side)x\(side)\(suffix).png")
        try pixels.representation(using:.png,properties:[:])!.write(to:file)
    }
}

if CommandLine.arguments.contains("--windows") {
    let faces = [16,32,64,128,256]
    var bytes = Data()
    func append<T:FixedWidthInteger>(_ value:T) {
        var le = value.littleEndian
        withUnsafeBytes(of:&le) { bytes.append(contentsOf:$0) }
    }
    append(UInt16(0))
    append(UInt16(1))
    append(UInt16(faces.count))
    var images = Data()
    for n in faces {
        let name = n == 64 || n == 256 ? "icon_\(n/2)x\(n/2)@2x" : "icon_\(n)x\(n)"
        let data = try Data(contentsOf:folder.appendingPathComponent(name+".png"))
        append(UInt8(n % 256))
        append(UInt8(n % 256))
        append(UInt16(0))
        append(UInt16(1))
        append(UInt16(32))
        append(UInt32(data.count))
        append(UInt32(6 + 16 * faces.count + images.count))
        images.append(data)
    }
    bytes.append(images)
    try bytes.write(to:folder.appendingPathComponent("Tap2V.ico"))
}
