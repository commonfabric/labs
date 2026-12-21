import CryptoKit
import MetalKit
import SwiftUI

#if os(macOS)
  import AppKit
  private typealias DrawOptions = NSString.DrawingOptions
  private typealias LabelFont = NSFont
  private typealias LabelColor = NSColor
  private typealias CanvasHost = NSViewRepresentable
#else
  import UIKit
  private typealias DrawOptions = NSStringDrawingOptions
  private typealias LabelFont = UIFont
  private typealias LabelColor = UIColor
  private typealias CanvasHost = UIViewRepresentable
#endif

private struct Package: Decodable {
  struct Layout: Decodable {
    let points, mobile: [[Float]]
    let edges: [[Int]]
    let insets, mobileInsets, motion, hit, smallHit: [Float]
    let compactAt: Float
    let byOrder: Bool
  }
  struct Pass: Decodable {
    let primitive, vertex, fragment, blend: String
    let width: Float?
    let extent, smallExtent, offset, smallOffset: [Float]?
    let line, smallLine, lines, smallLines: Int?
    let color, muted, highlight: String?
    let font, smallFont, secondary, smallSecondary, shadow: String?
    let blur: CGFloat?
  }
  struct Design: Decodable {
    let layout: Layout
    let embeddedInsets: [Float]
    let passes: [Pass]
  }
  let design: Design
  let files: [String: String]
}

// The demo dialect uses GLSL vector arithmetic, a quad vertex stage, and a
// fixed set of uniforms. Compile only local code pinned by the signed surface.
// Treat each stage as a struct so helpers can read the same uniform fields.
private func metalSource(vertex: String, fragment: String) -> String {
  func stage(_ source: String) -> String {
    source.components(separatedBy: .newlines).filter { line in
      !["#version", "precision ", "uniform ", "in ", "out "].contains { line.hasPrefix($0) }
    }.joined(separator: "\n").replacingOccurrences(of: "void main()", with: "void run()")
  }
  return """
    #include <metal_stdlib>
    using namespace metal;
    using vec2 = float2;
    using vec3 = float3;
    using vec4 = float4;
    using mat2 = float2x2;
    float mod(float a, float b) { return a-b*floor(a/b); }
    #define atan(y,x) atan2(y,x)
    #define texture(t,coord) t.sample(sampler(filter::linear),coord)
    struct Varyings { float4 position [[position]]; float2 local, uv; };
    struct Params { float4 bounds, shape, clock, flags; };
    struct Vertex {
        float2 resolution, center, extent;
        float rotation;
        uint gl_VertexID;
        float2 local, uv;
        float4 gl_Position;
        \(stage(vertex))
    };
    vertex Varyings drawQuad(uint id [[vertex_id]], constant Params &u [[buffer(0)]]) {
        Vertex v{u.bounds.xy,u.bounds.zw,u.shape.xy,u.shape.z,id};
        v.run();
        return {v.gl_Position,v.local,v.uv};
    }
    struct Pixel {
        float2 local, uv, resolution, extent, shift;
        float time, seed, weight, selected, hover, change;
        texture2d<float> glyphs;
        float4 outColor;
        \(stage(fragment))
    };
    #undef texture
    fragment float4 paint(Varyings in [[stage_in]], constant Params &u [[buffer(0)]],
                          texture2d<float> glyphs [[texture(0)]]) {
        Pixel p{in.local,in.uv,u.bounds.xy,u.shape.xy,u.clock.zw,u.clock.x,u.clock.y,
                u.shape.w,u.flags.x,u.flags.y,u.flags.z,glyphs};
        p.run();
        return p.outColor;
    }
    """
}

private typealias Point = SIMD2<Float>
private struct Params {
  var bounds, shape, clock, flags: SIMD4<Float>
}

@MainActor private final class Painter {
  let device: MTLDevice
  let queue: MTLCommandQueue
  let design: Package.Design
  let passes: [(Package.Pass, MTLRenderPipelineState)]
  private struct LabelKey: Hashable {
    let pass: Int
    let value: Int
  }
  private var labels: [LabelKey: (String, MTLTexture)] = [:]
  private lazy var context = CIContext(mtlDevice: device)

  init(_ digest: String) throws {
    #if os(macOS)
      let url = URL(fileURLWithPath: "scene.assets")
    #else
      let url = Bundle.main.bundleURL.appendingPathComponent("scene.assets")
    #endif
    let bytes = try Data(contentsOf: url)
    guard SHA256.hash(data: bytes).map({ String(format: "%02x", $0) }).joined() == digest,
      let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue()
    else { throw CocoaError(.fileReadCorruptFile) }
    self.device = device
    self.queue = queue
    let package = try JSONDecoder().decode(Package.self, from: bytes)
    design = package.design
    passes = try package.design.passes.map { pass in
      guard let vertex = package.files[pass.vertex], let fragment = package.files[pass.fragment],
        ["edge", "point", "screen", "label"].contains(pass.primitive),
        ["add", "over", "opaque"].contains(pass.blend)
      else { throw CocoaError(.fileReadCorruptFile) }
      let library = try device.makeLibrary(
        source: metalSource(vertex: vertex, fragment: fragment), options: nil)
      let pipeline = MTLRenderPipelineDescriptor()
      pipeline.vertexFunction = library.makeFunction(name: "drawQuad")
      pipeline.fragmentFunction = library.makeFunction(name: "paint")
      let color = pipeline.colorAttachments[0]!
      color.pixelFormat = .bgra8Unorm
      color.isBlendingEnabled = pass.blend != "opaque"
      color.destinationRGBBlendFactor = pass.blend == "add" ? .one : .oneMinusSourceAlpha
      color.destinationAlphaBlendFactor = color.destinationRGBBlendFactor
      return (pass, try device.makeRenderPipelineState(descriptor: pipeline))
    }
  }

  func compact(_ size: Point) -> Bool { size.x < design.layout.compactAt || size.y < 500 }

  func positions(_ node: Node, _ size: Point, _ expanded: Bool, _ time: Float) -> [Point] {
    let layout = design.layout
    let small = compact(size)
    let insets = expanded ? (small ? layout.mobileInsets : layout.insets) : design.embeddedInsets
    let origin = Point(insets[3], insets[0])
    let area = size - origin - Point(insets[1], insets[2])
    let spots = small ? layout.mobile : layout.points
    return node.children.enumerated().map { index, child in
      let id = Float(child.value)
      let slot = layout.byOrder ? index : child.value - 1
      let spot = spots.indices.contains(slot) ? Point(spots[slot]) : Point(repeating: 0.5)
      let phase = time * layout.motion[1]
      return origin + area * spot + layout.motion[0]
        * Point(sin(id * 5 + phase), cos(id * 4 + phase))
    }
  }

  private func label(_ index: Int, _ node: Node, _ pass: Package.Pass, _ extent: Point, _ small: Bool) throws
    -> MTLTexture
  {
    let signature = [node.text, node.key, node.style, String(small)].joined(separator: "\u{0}")
    let key = LabelKey(pass: index, value: node.value)
    if let old = labels[key], old.0 == signature { return old.1 }
    let w = CGFloat(extent.x)
    let h = CGFloat(extent.y)
    let active = node.style == "active"
    func color(_ hex: String?) -> LabelColor {
      let c = UInt32((hex ?? "").dropFirst(), radix: 16) ?? 0xffffff
      let red = CGFloat(c >> 16) / 255
      let green = CGFloat(c >> 8 & 255) / 255
      let blue = CGFloat(c & 255) / 255
      #if os(macOS)
        return NSColor(srgbRed: red, green: green, blue: blue, alpha: 1)
      #else
        return UIColor(red: red, green: green, blue: blue, alpha: 1)
      #endif
    }
    #if os(macOS)
      guard
        let bitmap = NSBitmapImageRep(
          bitmapDataPlanes: nil, pixelsWide: Int(w * 2), pixelsHigh: Int(h * 2),
          bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
          colorSpaceName: .deviceRGB,
          bytesPerRow: 0, bitsPerPixel: 0), let context = NSGraphicsContext(bitmapImageRep: bitmap)
      else { throw CocoaError(.fileReadUnknown) }
      NSGraphicsContext.saveGraphicsState()
      NSGraphicsContext.current = context
      context.cgContext.scaleBy(x: 2, y: 2)
      func top(_ y: CGFloat, _ height: CGFloat) -> CGFloat { h - y - height }
    #else
      let format = UIGraphicsImageRendererFormat()
      format.scale = 2
      let renderer = UIGraphicsImageRenderer(size: CGSize(width: w, height: h), format: format)
      func top(_ y: CGFloat, _ height: CGFloat) -> CGFloat { y }
    #endif
    // The scene uses CSS pixel sizes, optional numeric weight and a short
    // fallback list. Use the first family available on the current platform.
    func font(_ spec: String?) -> LabelFont {
      let parts = (spec ?? "").split(separator: " ")
      guard let i = parts.firstIndex(where: { $0.hasSuffix("px") }),
        let size = Double(parts[i].dropLast(2)), (1...256).contains(size)
      else { return LabelFont.systemFont(ofSize: 12) }
      let weight: LabelFont.Weight = i > 0 && parts[0] == "500" ? .medium : .regular
      let families = parts.dropFirst(i + 1).joined(separator: " ").split(separator: ",")
      for family in families {
        let name = family.trimmingCharacters(in: .whitespaces)
        switch name {
        case "ui-monospace", "monospace":
          return LabelFont.monospacedSystemFont(ofSize: CGFloat(size), weight: weight)
        case "-apple-system", "BlinkMacSystemFont", "sans-serif":
          return LabelFont.systemFont(ofSize: CGFloat(size), weight: weight)
        default:
          if let native = LabelFont(name: name, size: CGFloat(size)) { return native }
        }
      }
      return LabelFont.systemFont(ofSize: CGFloat(size), weight: weight)
    }
    func drawText() {
      let shadow = NSShadow()
      shadow.shadowOffset = .zero
      shadow.shadowColor = pass.shadow.map { color($0) }
      shadow.shadowBlurRadius = pass.blur ?? 0
      let paragraph = NSMutableParagraphStyle()
      paragraph.alignment = .center
      let step = CGFloat((small ? pass.smallLine : pass.line) ?? 15)
      let lines = (small ? pass.smallLines : pass.lines) ?? 2
      paragraph.maximumLineHeight = step
      paragraph.minimumLineHeight = step
      let attributes: [NSAttributedString.Key: Any] = [
        .font: font(small ? pass.smallFont : pass.font), .shadow: shadow,
        .foregroundColor: color(active ? pass.highlight : pass.color), .paragraphStyle: paragraph,
      ]
      let title = node.text as NSString
      let options: DrawOptions = [.usesLineFragmentOrigin, .truncatesLastVisibleLine]
      let box = CGSize(width: w - 6, height: CGFloat(lines) * step)
      let used = min(
        box.height,
        ceil(
          title.boundingRect(with: box, options: options, attributes: attributes, context: nil)
            .height))
      title.draw(
        with: CGRect(x: 3, y: top(0, box.height), width: box.width, height: box.height),
        options: options,
        attributes: attributes, context: nil)
      paragraph.lineBreakMode = .byTruncatingTail
      (node.key as NSString).draw(
        in: CGRect(x: 2, y: top(used + 1, step + 1), width: w - 4, height: step + 1),
        withAttributes: [
          .foregroundColor: color(pass.muted),
          .font: font(small ? pass.smallSecondary : pass.secondary), .shadow: shadow,
          .paragraphStyle: paragraph,
        ])
    }
    #if os(macOS)
      drawText()
      NSGraphicsContext.restoreGraphicsState()
    #else
      let bitmap = renderer.image { _ in drawText() }
    #endif
    guard let image = bitmap.cgImage else { throw CocoaError(.fileReadUnknown) }
    let texture = try MTKTextureLoader(device: device).newTexture(
      cgImage: image, options: [.SRGB: false])
    labels[key] = (signature, texture)
    return texture
  }

  func draw(
    _ node: Node, size: Point, expanded: Bool, time: Float,
    into texture: MTLTexture, drawable: CAMetalDrawable? = nil
  ) throws {
    let target = MTLRenderPassDescriptor()
    target.colorAttachments[0].texture = texture
    target.colorAttachments[0].loadAction = .clear
    target.colorAttachments[0].storeAction = .store
    guard let command = queue.makeCommandBuffer(),
      let encoder = command.makeRenderCommandEncoder(descriptor: target)
    else { throw CocoaError(.fileWriteUnknown) }
    do {
      defer { encoder.endEncoding() }
      // Keep the points aligned with the fixed native hit targets.
      // The shader passes still receive the animation clock.
      let spots = positions(node, size, expanded, 0)
      let small = compact(size)
      labels = labels.filter { key, _ in node.children.contains { $0.value == key.value } }
      for (index, (pass, pipeline)) in passes.enumerated() {
        encoder.setRenderPipelineState(pipeline)
        func quad(
          _ at: Point, _ extent: Point, angle: Float = 0, seed: Int = 0, weight: Int = 0,
          selected: Bool = false
        ) {
          var u = Params(
            bounds: .init(size.x, size.y, at.x, at.y),
            shape: .init(extent.x, extent.y, angle, Float(weight)),
            clock: .init(time, Float(seed), 0, 0), flags: .init(selected ? 1 : 0, 0, 100, 0))
          encoder.setVertexBytes(&u, length: MemoryLayout<Params>.stride, index: 0)
          encoder.setFragmentBytes(&u, length: MemoryLayout<Params>.stride, index: 0)
          encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }
        switch pass.primitive {
        case "screen": quad(size * 0.5, size)
        case "edge":
          for edge in design.layout.edges {
            func index(_ id: Int) -> Int {
              design.layout.byOrder ? id - 1 : node.children.firstIndex { $0.value == id } ?? -1
            }
            let a = index(edge[0])
            let b = index(edge[1])
            if !spots.indices.contains(a) || !spots.indices.contains(b) { continue }
            let d = spots[b] - spots[a]
            quad(
              (spots[a] + spots[b]) * 0.5, Point(simd_length(d), pass.width ?? 1),
              angle: atan2(d.y, d.x),
              seed: edge[0] + edge[1],
              selected: node.children[a].style == "active" || node.children[b].style == "active")
          }
        default:
          let extent = Point((small ? pass.smallExtent : pass.extent) ?? [1, 1])
          let offset = Point((small ? pass.smallOffset : pass.offset) ?? [0, 0])
          for (i, n) in node.children.enumerated() {
            if pass.primitive == "label" {
              encoder.setFragmentTexture(try label(index, n, pass, extent, small), index: 0)
            }
            quad(
              spots[i] + offset, extent, seed: n.value, weight: n.size,
              selected: n.style == "active")
          }
        }
      }
    }
    if let drawable { command.present(drawable) }
    command.commit()
    if drawable == nil {
      command.waitUntilCompleted()
      if let error = command.error { throw error }
    }
  }

  func snapshot(_ node: Node, _ size: Point) throws -> CGImage {
    let desc = MTLTextureDescriptor.texture2DDescriptor(
      pixelFormat: .bgra8Unorm,
      width: Int(size.x * 2), height: Int(size.y * 2), mipmapped: false)
    desc.usage = [.renderTarget, .shaderRead]
    guard let texture = device.makeTexture(descriptor: desc) else {
      throw CocoaError(.fileWriteUnknown)
    }
    try draw(node, size: size, expanded: false, time: 0, into: texture)
    let color = CGColorSpace(name: CGColorSpace.sRGB)!
    guard
      let ci = CIImage(mtlTexture: texture, options: [.colorSpace: color])?.oriented(.downMirrored),
      let image = context.createCGImage(ci, from: ci.extent)
    else { throw CocoaError(.fileWriteUnknown) }
    return image
  }
}

@MainActor final class SceneMode: ObservableObject {
  @Published var expanded: String?
  func toggle(_ key: String) {
    expanded = expanded == nil ? key : nil
  }
}

private final class CanvasView: MTKView {
  private let epoch = CACurrentMediaTime()
  var painter: Painter?
  var node: Node?
  var expanded = false
  override func draw(_ dirtyRect: CGRect) {
    guard let painter, let node, bounds.width > 0, bounds.height > 0, let drawable = currentDrawable
    else { return }
    do {
      try painter.draw(
        node, size: Point(Float(bounds.width), Float(bounds.height)), expanded: expanded,
        time: isPaused ? 0 : Float(CACurrentMediaTime() - epoch),
        into: drawable.texture, drawable: drawable)
    } catch {
      isPaused = true
      NSLog("Scene rendering failed: %@", String(describing: error))
    }
  }
}

private struct LiveCanvas: CanvasHost {
  let painter: Painter
  let node: Node
  let expanded: Bool
  @Environment(\.accessibilityReduceMotion) var reduced
  #if os(iOS)
    func makeUIView(context: Context) -> CanvasView { make() }
    func updateUIView(_ view: CanvasView, context: Context) { update(view) }
  #else
    func makeNSView(context: Context) -> CanvasView { make() }
    func updateNSView(_ view: CanvasView, context: Context) { update(view) }
  #endif
  func make() -> CanvasView {
    let view = CanvasView(frame: .zero, device: painter.device)
    view.preferredFramesPerSecond = 30
    return view
  }
  func update(_ view: CanvasView) {
    view.painter = painter
    view.node = node
    view.expanded = expanded
    view.isPaused = reduced
    view.enableSetNeedsDisplay = reduced
    #if os(macOS)
      view.needsDisplay = true
    #else
      view.setNeedsDisplay()
    #endif
  }
}

struct ScenePanel: View {
  let node: Node
  let snapshot: Bool
  let send: (Event) -> Void
  var expanded = false
  @EnvironmentObject var mode: SceneMode

  // The local installation has one pinned bundle. A new digest must match
  // the installed bytes before compiling any shader.
  private static var cached: (String, Painter)?
  private static func painter(_ digest: String) throws -> Painter {
    if let cached, cached.0 == digest { return cached.1 }
    let painter = try Painter(digest)
    cached = (digest, painter)
    return painter
  }
  static func check(_ node: Node) throws {
    if node.kind == "gpu-surface" { _ = try painter(node.style) }
    for child in node.children { try check(child) }
  }
  var body: some View {
    GeometryReader { geometry in
      let size = Point(Float(geometry.size.width), Float(geometry.size.height))
      if let painter = try? Self.painter(node.style), size.x > 0, size.y > 0 {
        if snapshot {
          if let image = try? painter.snapshot(node, size) {
            Image(decorative: image, scale: 2).resizable()
          }
        } else {
          let layout = painter.design.layout
          let hit = painter.compact(size) ? layout.smallHit : layout.hit
          let spots = painter.positions(node, size, expanded, 0)
          ZStack(alignment: .topTrailing) {
            LiveCanvas(painter: painter, node: node, expanded: expanded)
            ForEach(node.children.indices, id: \.self) { i in
              let child = node.children[i]
              Button {
                send(Event(child))
              } label: {
                Color.clear.frame(width: CGFloat(hit[0]), height: CGFloat(hit[1])).contentShape(
                  Rectangle())
              }.buttonStyle(.plain).disabled(child.action.isEmpty)
                .accessibilityLabel(child.text + " · " + child.key)
                .accessibilityAddTraits(child.style == "active" ? .isSelected : [])
                .position(x: CGFloat(spots[i].x), y: CGFloat(spots[i].y + hit[1] * 0.16))
            }
            Button {
              mode.toggle(node.key)
            } label: {
              Image(
                systemName: expanded
                  ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right"
              )
              .padding(8).foregroundStyle(.white).background(.black.opacity(0.45), in: Circle())
            }.buttonStyle(.plain).padding(6).accessibilityLabel(expanded ? "Collapse" : "Expand")
          }
        }
      } else {
        Text("Scene unavailable").foregroundStyle(.secondary)
      }
    }.frame(height: expanded ? nil : CGFloat(node.size)).clipShape(
      RoundedRectangle(cornerRadius: expanded ? 0 : 16))
  }
}
