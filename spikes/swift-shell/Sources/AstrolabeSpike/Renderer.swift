import AppKit
import CoreText
import GhosttyTerm
import Metal
import QuartzCore

/// The cell grid's measurements in device pixels, from the font's own metrics.
struct CellMetrics {
    var width: Int, height: Int
    var baseline: CGFloat  // from the cell's bottom
    var underline: CGFloat  // from the cell's bottom
    var thickness: CGFloat

    init(font: CTFont) {
        var characters = Array(" MWgjx".utf16)
        var glyphs = [CGGlyph](repeating: 0, count: characters.count)
        CTFontGetGlyphsForCharacters(font, &characters, &glyphs, characters.count)
        var advances = [CGSize](repeating: .zero, count: glyphs.count)
        CTFontGetAdvancesForGlyphs(font, .horizontal, glyphs, &advances, glyphs.count)
        let (ascent, descent, leading) = (CTFontGetAscent(font), CTFontGetDescent(font), CTFontGetLeading(font))
        width = max(1, Int((advances.map(\.width).max() ?? 8).rounded()))
        height = max(1, Int((ascent + descent + leading).rounded()))
        baseline = (descent + leading / 2).rounded()
        thickness = max(1, CTFontGetUnderlineThickness(font).rounded())
        underline = max(0, (baseline + CTFontGetUnderlinePosition(font) - thickness / 2).rounded())
    }
}

private struct GlyphKey: Hashable {
    var text: String
    var bold: Bool, italic: Bool, wide: Bool
}

private struct Glyph {
    var origin: SIMD2<Float>, size: SIMD2<Float>
    var color: Bool
    var empty: Bool
}

/// Matches `Quad` in the shader.
private struct Quad {
    var position: SIMD2<Float>
    var size: SIMD2<Float>
    var uv: SIMD2<Float>
    var color: SIMD4<Float>
    /// 0 fills with the color, 1 tints a glyph's mask, 2 draws the picture (emoji) as it is.
    var kind: Float
    var pad: Float = 0
}

private let shader = """
    #include <metal_stdlib>
    using namespace metal;
    struct Quad { float2 position; float2 size; float2 uv; float4 color; float kind; float pad; };
    struct Out { float4 position [[position]]; float2 uv; float4 color [[flat]]; float kind [[flat]]; };
    vertex Out quad_vertex(uint v [[vertex_id]], uint i [[instance_id]],
                           const device Quad *quads [[buffer(0)]], constant float2 &view [[buffer(1)]]) {
        const float2 corner = float2(v & 1, v >> 1);
        const device Quad &q = quads[i];
        const float2 p = (q.position + corner * q.size) / view * 2.0 - 1.0;
        return { float4(p.x, -p.y, 0, 1), q.uv + corner * q.size, q.color, q.kind };
    }
    fragment float4 quad_fragment(Out in [[stage_in]], texture2d<float> atlas [[texture(0)]]) {
        if (in.kind < 0.5) return float4(in.color.rgb * in.color.a, in.color.a);
        constexpr sampler s(coord::pixel, filter::nearest);
        const float4 t = atlas.sample(s, in.uv);
        return in.kind < 1.5 ? float4(in.color.rgb * in.color.a, in.color.a) * t.a : t * in.color.a;
    }
    """

/// Draws a `Screen` with one instanced draw: backgrounds, glyphs from an atlas, then the cursor.
/// Rows that did not change reuse the quads built for them last time.
@MainActor
final class Renderer {
    let device: MTLDevice
    private let queue: MTLCommandQueue
    private let pipeline: MTLRenderPipelineState
    private var atlas: MTLTexture
    private static let atlasSide = 2048
    private var fonts: [CTFont] = []
    private(set) var metrics: CellMetrics
    private var glyphs: [GlyphKey: Glyph] = [:]
    private var shelf = (x: 0, y: 0)
    private var built: [RowID: (version: UInt64, back: [Quad], front: [Quad])] = [:]
    private var buffers: [MTLBuffer?] = [nil, nil, nil]
    private var turn = 0
    private let inFlight = DispatchSemaphore(value: 3)
    private(set) var rowsBuilt = 0

    init(fontSize: CGFloat, scale: CGFloat) {
        guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue() else { fatalError("no Metal device") }
        (self.device, self.queue) = (device, queue)
        do {
            // From source, so building the spike does not need Xcode's separate Metal compiler.
            let library = try device.makeLibrary(source: shader, options: nil)
            let d = MTLRenderPipelineDescriptor()
            d.vertexFunction = library.makeFunction(name: "quad_vertex")
            d.fragmentFunction = library.makeFunction(name: "quad_fragment")
            let target = d.colorAttachments[0]!
            target.pixelFormat = .bgra8Unorm
            target.isBlendingEnabled = true
            target.sourceRGBBlendFactor = .one
            target.sourceAlphaBlendFactor = .one
            target.destinationRGBBlendFactor = .oneMinusSourceAlpha
            target.destinationAlphaBlendFactor = .oneMinusSourceAlpha
            pipeline = try device.makeRenderPipelineState(descriptor: d)
        } catch { fatalError("the terminal's shader: \(error)") }
        atlas = Self.makeAtlas(device)
        fonts = Self.makeFonts(size: fontSize * scale)
        metrics = CellMetrics(font: fonts[0])
    }

    func setFont(size: CGFloat, scale: CGFloat) {
        fonts = Self.makeFonts(size: size * scale)
        metrics = CellMetrics(font: fonts[0])
        forget()
    }

    private func forget() {
        glyphs = [:]
        built = [:]
        shelf = (0, 0)
        atlas = Self.makeAtlas(device)
    }

    private static func makeAtlas(_ device: MTLDevice) -> MTLTexture {
        let d = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: atlasSide, height: atlasSide, mipmapped: false)
        d.usage = .shaderRead
        return device.makeTexture(descriptor: d)!
    }

    /// Regular, bold, italic, bold italic.
    private static func makeFonts(size: CGFloat) -> [CTFont] {
        let base = NSFont(name: "JetBrains Mono", size: size) ?? NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
        let manager = NSFontManager.shared
        let bold = manager.convert(base, toHaveTrait: .boldFontMask)
        let italic = manager.convert(base, toHaveTrait: .italicFontMask)
        return [base, bold, italic, manager.convert(bold, toHaveTrait: .italicFontMask)]
    }

    private func glyph(_ key: GlyphKey) -> Glyph {
        if let known = glyphs[key] { return known }
        let pad = 2
        let (w, h) = (metrics.width * (key.wide ? 2 : 1) + pad * 2, metrics.height + pad * 2)
        if shelf.x + w > Self.atlasSide { shelf = (0, shelf.y + h) }
        if shelf.y + h > Self.atlasSide { forget() }  // full: start again with what is on screen
        var pixels = [UInt8](repeating: 0, count: w * h * 4)
        var colored = false
        pixels.withUnsafeMutableBytes { bytes in
            let context = CGContext(
                data: bytes.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
            context.setAllowsFontSmoothing(false)
            let font = fonts[(key.bold ? 1 : 0) + (key.italic ? 2 : 0)]
            let text = NSAttributedString(string: key.text, attributes: [
                .init(kCTFontAttributeName as String): font, .init(kCTForegroundColorAttributeName as String): CGColor(gray: 1, alpha: 1),
            ])
            let line = CTLineCreateWithAttributedString(text)
            for run in CTLineGetGlyphRuns(line) as! [CTRun] {
                let used = (CTRunGetAttributes(run) as NSDictionary)[kCTFontAttributeName] as! CTFont
                if CTFontGetSymbolicTraits(used).contains(.traitColorGlyphs) { colored = true }
            }
            context.textPosition = CGPoint(x: CGFloat(pad), y: CGFloat(pad) + metrics.baseline)
            CTLineDraw(line, context)
        }
        let region = MTLRegionMake2D(shelf.x, shelf.y, w, h)
        pixels.withUnsafeBytes { atlas.replace(region: region, mipmapLevel: 0, withBytes: $0.baseAddress!, bytesPerRow: w * 4) }
        let made = Glyph(
            origin: SIMD2(Float(shelf.x), Float(shelf.y)), size: SIMD2(Float(w), Float(h)), color: colored,
            empty: !pixels.contains { $0 != 0 })
        shelf.x += w
        glyphs[key] = made
        return made
    }

    private static func rgba(_ c: RGB, _ alpha: Float = 1) -> SIMD4<Float> {
        SIMD4(Float(c.r) / 255, Float(c.g) / 255, Float(c.b) / 255, alpha)
    }

    private func build(_ row: Row) -> (back: [Quad], front: [Quad]) {
        rowsBuilt += 1
        var back: [Quad] = []
        var front: [Quad] = []
        let (w, h) = (Float(metrics.width), Float(metrics.height))
        var run: (from: Int, color: RGB)?
        func endRun(_ x: Int) {
            guard let r = run else { return }
            back.append(Quad(position: SIMD2(Float(r.from) * w, 0), size: SIMD2(Float(x - r.from) * w, h), uv: .zero, color: Self.rgba(r.color), kind: 0))
            run = nil
        }
        for (x, cell) in row.cells.enumerated() {
            if run?.color != cell.bg {
                endRun(x)
                if let bg = cell.bg { run = (x, bg) }
            }
            let color = Self.rgba(cell.fg, cell.faint ? 0.6 : 1)
            let cellWidth = cell.wide ? w * 2 : w
            if !cell.text.isEmpty, cell.text != " " {
                let g = glyph(GlyphKey(text: cell.text, bold: cell.bold, italic: cell.italic, wide: cell.wide))
                if !g.empty { front.append(Quad(position: SIMD2(Float(x) * w - 2, -2), size: g.size, uv: g.origin, color: color, kind: g.color ? 2 : 1)) }
            }
            let line = { (bottom: CGFloat) in
                Quad(position: SIMD2(Float(x) * w, h - Float(bottom + self.metrics.thickness)), size: SIMD2(cellWidth, Float(self.metrics.thickness)), uv: .zero, color: color, kind: 0)
            }
            if cell.underline { front.append(line(metrics.underline)) }
            if cell.strike { front.append(line((metrics.baseline + CGFloat(metrics.height) * 0.25).rounded())) }
        }
        endRun(row.cells.count)
        return (back, front)
    }

    /// The quads of a frame, back to front, with the grid shifted up by `shift` pixels.
    private func quads(_ screen: Screen, shift: Float, inset: SIMD2<Float>, focused: Bool) -> [Quad] {
        var kept: [RowID: (version: UInt64, back: [Quad], front: [Quad])] = [:]
        let height = Float(metrics.height)
        for row in screen.lines {
            if let known = built[row.id], known.version == row.version {
                kept[row.id] = known
            } else {
                let made = build(row)
                kept[row.id] = (row.version, made.back, made.front)
            }
        }
        built = kept
        var all: [Quad] = []
        all.reserveCapacity(screen.cols * (screen.rows + 2))
        let place = { (quads: [Quad], y: Int) in
            let move = inset + SIMD2(0, Float(y) * height - shift)
            for var q in quads {
                q.position += move
                all.append(q)
            }
        }
        for row in screen.lines { place(kept[row.id]!.back, row.y) }
        if let c = screen.cursor {
            let (w, t) = (Float(metrics.width), max(2, Float(metrics.thickness)))
            let at = inset + SIMD2(Float(c.x) * w, Float(c.y) * height - shift)
            let color = Self.rgba(c.color)
            let bar = { (x: Float, y: Float, bw: Float, bh: Float) in
                all.append(Quad(position: at + SIMD2(x, y), size: SIMD2(bw, bh), uv: .zero, color: color, kind: 0))
            }
            switch focused ? c.shape : .hollow {
            case .block: all.append(Quad(position: at, size: SIMD2(w, height), uv: .zero, color: Self.rgba(c.color, 0.75), kind: 0))
            case .bar: bar(0, 0, t, height)
            case .underline: bar(0, height - t, w, t)
            case .hollow:
                bar(0, 0, w, t)
                bar(0, height - t, w, t)
                bar(0, 0, t, height)
                bar(w - t, 0, t, height)
            }
        }
        for row in screen.lines { place(kept[row.id]!.front, row.y) }
        return all
    }

    /// Draws into `texture`; `finish` gets the command buffer before it is committed.
    @discardableResult
    func draw(_ screen: Screen, into texture: MTLTexture, shift: CGFloat, inset: CGPoint, focused: Bool, finish: (MTLCommandBuffer) -> Void) -> MTLCommandBuffer {
        let before = glyphs.count
        var quads = quads(screen, shift: Float(shift), inset: SIMD2(Float(inset.x), Float(inset.y)), focused: focused)
        if glyphs.count < before {
            // The atlas was emptied half way: the quads built before that point at nothing.
            built = [:]
            quads = self.quads(screen, shift: Float(shift), inset: SIMD2(Float(inset.x), Float(inset.y)), focused: focused)
        }
        inFlight.wait()
        let bytes = max(1, quads.count) * MemoryLayout<Quad>.stride
        if (buffers[turn]?.length ?? 0) < bytes { buffers[turn] = device.makeBuffer(length: bytes * 3 / 2, options: .storageModeShared) }
        let buffer = buffers[turn]!
        turn = (turn + 1) % buffers.count
        quads.withUnsafeBytes { if let from = $0.baseAddress { buffer.contents().copyMemory(from: from, byteCount: $0.count) } }

        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = texture
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].storeAction = .store
        let bg = screen.background
        pass.colorAttachments[0].clearColor = MTLClearColor(red: Double(bg.r) / 255, green: Double(bg.g) / 255, blue: Double(bg.b) / 255, alpha: 1)
        let commands = queue.makeCommandBuffer()!
        let encoder = commands.makeRenderCommandEncoder(descriptor: pass)!
        var view = SIMD2(Float(texture.width), Float(texture.height))
        encoder.setRenderPipelineState(pipeline)
        encoder.setVertexBuffer(buffer, offset: 0, index: 0)
        encoder.setVertexBytes(&view, length: MemoryLayout<SIMD2<Float>>.size, index: 1)
        encoder.setFragmentTexture(atlas, index: 0)
        if !quads.isEmpty { encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4, instanceCount: quads.count) }
        encoder.endEncoding()
        commands.addCompletedHandler { [inFlight] _ in inFlight.signal() }
        finish(commands)
        commands.commit()
        return commands
    }
}
