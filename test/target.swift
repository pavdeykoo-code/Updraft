import AppKit
final class V: NSView {
  override var acceptsFirstResponder: Bool { true }
  override func acceptsFirstMouse(for e: NSEvent?) -> Bool { true }
  override func mouseDown(with e: NSEvent) { print("got a click"); window?.makeKey(); window?.makeFirstResponder(self) }
  override func keyDown(with e: NSEvent) { print("got \(e.characters ?? "")") }
}
final class P: NSPanel { override var canBecomeKey: Bool { true } }
setbuf(stdout, nil)
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let p = P(contentRect: NSRect(x: 40, y: 40, width: 240, height: 110), styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
p.level = .screenSaver
p.contentView = V()
p.backgroundColor = .darkGray
p.orderFrontRegardless()
print("spot 160,\(Int(NSScreen.screens[0].frame.height) - 95)")
DispatchQueue.main.asyncAfter(deadline: .now() + 20) { exit(0) }
app.run()
