import AppKit

/// Asks once for a star on GitHub, after a week and 30 starts. Off until `repo` is a web address.
@MainActor
enum Support {
    static let repo = URL(fileURLWithPath: "/")

    private static var d: UserDefaults { .standard }
    private static let day: Double = 24 * 3600

    private static func changed() {
        NotificationCenter.default.post(name: .fwSettingsChanged, object: nil, userInfo: ["key": "support"])
    }

    static var firstStart: Double { d.double(forKey: "firstStart") }
    static var starts: Int { d.integer(forKey: "starts") }

    /// Counted at each start of the app (not for the self-test or other development runs).
    static func countStart() {
        let env = ProcessInfo.processInfo.environment
        guard env["FW_SELFTEST"] == nil, env["FW_SNAPSHOT"] == nil, env["FW_NOFERRY"] == nil else { return }
        if firstStart == 0 { d.set(Date().timeIntervalSince1970, forKey: "firstStart") }
        d.set(starts + 1, forKey: "starts")
    }

    static func starDue(now: Double = Date().timeIntervalSince1970) -> Bool {
        repo.scheme == "https" && !d.bool(forKey: "starAsked") && firstStart > 0 && starts >= 30 && now - firstStart >= 7 * day
    }

    static func starAnswered(star: Bool) {
        if star { NSWorkspace.shared.open(repo) }
        d.set(true, forKey: "starAsked")
        changed()
    }

    /// What the strip at the bottom of a window shows now, if anything.
    static var strip: SupportStrip.Kind? {
        starDue() ? .star : nil
    }
}

/// The strip at the bottom of a browser window: the star question with its buttons.
@MainActor
final class SupportStrip: FlippedView {
    static let height: CGFloat = 30

    enum Kind { case star }

    var kind: Kind? {
        didSet { if kind != oldValue { rebuild() } }
    }

    private let icon = NSImageView()
    private let label = NSTextField(labelWithString: "")
    private var buttons: [NSButton] = []

    override init(frame: NSRect) {
        super.init(frame: frame)
        label.font = Metrics.textXs
        label.lineBreakMode = .byTruncatingTail
        label.cell?.truncatesLastVisibleLine = true
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        icon.imageScaling = .scaleProportionallyUpOrDown
        addSubview(icon)
        addSubview(label)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    private func button(_ title: String, primary: Bool, _ action: @escaping () -> Void) -> NSButton {
        let b = ClosureButton(title: title, action: action)
        b.bezelStyle = .inline
        b.isBordered = false
        b.font = Metrics.textXs
        b.contentTintColor = primary ? Palette.of(self).accent : Palette.of(self).textSecondary
        b.sizeToFit()
        return b
    }

    private func rebuild() {
        buttons.forEach { $0.removeFromSuperview() }
        buttons = []
        switch kind {
        case .star:
            icon.image = Icons.menu("star")
            label.stringValue = String(localized: "Is foldwick useful to you? A star on GitHub helps others find it too.")
            buttons = [
                button(String(localized: "Star"), primary: true) { Support.starAnswered(star: true) },
                button(String(localized: "Don't show again"), primary: false) { Support.starAnswered(star: false) },
            ]
        case nil:
            break
        }
        label.toolTip = label.stringValue
        buttons.forEach(addSubview)
        needsLayout = true
        needsDisplay = true
    }

    override func layout() {
        super.layout()
        let p = Palette.of(self)
        icon.contentTintColor = p.accent
        label.textColor = p.textSecondary
        var x = bounds.width - 8
        for b in buttons.reversed() {
            let w = b.fittingSize.width + 12
            x -= w
            b.frame = NSRect(x: x, y: (bounds.height - 22) / 2, width: w, height: 22)
            x -= 2
        }
        icon.frame = NSRect(x: 12, y: (bounds.height - 14) / 2, width: 14, height: 14)
        let h = label.fittingSize.height
        label.frame = NSRect(x: 34, y: (bounds.height - h) / 2, width: max(0, x - 34 - 8), height: h)
    }

    override func draw(_ dirtyRect: NSRect) {
        let p = Palette.of(self)
        p.divider.setFill()
        NSRect(x: 0, y: 0, width: bounds.width, height: 1).fill()
    }
}
