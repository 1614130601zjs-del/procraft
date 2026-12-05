import Foundation
import Observation
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// Which panel hangs from the top bar.
enum Panel {
    case none, layers, color, brushes, actions, adjustments
}

/// Which slider's panel shows beside it: the size's or the opacity's.
enum SliderPanel {
    case size, opacity
}

/// A passing message under the top bar (what undo and redo did, and the like); `id` tells repeats
/// apart; a `warning` stays longer.
struct Notice: Equatable {
    let text: String
    let id: Int
    let warning: Bool
}

/// The current layer turned a change away, and why: a dialog offers to unlock or show it, or open
/// Layers.
struct BlockedLayer {
    let why: Blocked
    let layer: LayerInfo
    /// What hides it, while `why` says it is hidden.
    let by: HiddenBy?
}

/// A question over everything before something that can't be undone: what it asks, and what
/// happens on yes.
struct Question {
    let title: String
    var message = "It can't be brought back."
    var action = "Delete"
    var icon: PcIcon? = PcIcons.trash
    let perform: () -> Void
}

/// The layers under a point held with Layer Select, the first of them made current.
struct LayerChoiceAt {
    let at: CGPoint
    let ids: [UInt64]
}

/// The open artwork as the interface shows it: what the bars and panels show, read from the core
/// and changed through it.
@Observable
final class CanvasModel {
    /// How near a slider value pulls onto a notch (the core's NOTCH_NEAR).
    static let notchNear: Float = 0.04
    /// A press on □ shorter than this, nothing using it, is a tap (seconds).
    static let modifyTapSeconds: TimeInterval = 0.5

    let session: CanvasSession
    /// The artwork's folder in the gallery.
    let dir: String
    /// Back to the gallery, the artwork kept.
    @ObservationIgnored var onClose: () -> Void = {}
    /// What follows leaving the artwork (a file brought in), once it is left: dropped if it stays.
    @ObservationIgnored var afterLeaving: (() -> Void)?
    /// The artwork couldn't be saved to leave it (the storage full, say): what is asked, Stay or
    /// Leave Without Saving, while it stays open.
    var leaveUnsaved: (title: String, message: String)?
    /// Leaves the artwork that couldn't be saved without saving it (the canvas's screen does).
    @ObservationIgnored var leaveWithoutSaving: () -> Void = {}

    private(set) var tool: ToolKind = .paint
    private(set) var size: Float = 0
    private(set) var opacity: Float = 1
    /// The colour panel's mode, kept from one session to the next.
    var colorMode: ColorMode {
        get {
            let all = ColorMode.allCases
            return all.indices.contains(AppSettings.shared.colorMode) ? all[AppSettings.shared.colorMode] : .disc
        }
        set { AppSettings.shared.colorMode = ColorMode.allCases.firstIndex(of: newValue) ?? 0 }
    }
    /// The second colour (0xRRGGBB), beside the current one in the colour panel: swapped with it,
    /// and mixed in by brushes whose colour dynamics say so. Kept for the next start with the
    /// others (white at first).
    private(set) var secondaryRgb: UInt32 = CanvasModel.rgb(ofKept: CanvasModel.keptColours.second())
    /// The paint colour as hue (0..1), saturation and brightness.
    private(set) var hue: Float = 0
    private(set) var saturation: Float = 0
    private(set) var brightness: Float = 0
    private(set) var panel: Panel = .none {
        didSet {
            if panel != .none {
                lastPanel = panel
            }
        }
    }
    /// The panel shown last, for one fading away.
    @ObservationIgnored private(set) var lastPanel = Panel.none
    /// The panel just closed is fading away (an adjustment picked from its list), not gone at once.
    private(set) var panelFading = false
    /// The colour panel floating, dragged out by its grabber: its window's top left.
    var floatingColorsAt: CGPoint?
    /// The floating panels' places, the core's to work out while a plugin lays them out (see
    /// PanelLayoutModel.swift); how the plugins lay them out, as last asked; and what goes up as the
    /// layout changes, for what shows it to show it again.
    @ObservationIgnored let panelLayout = PanelLayout()
    var layoutLook = PanelLayoutLook(on: false, snap: 0, fold: false, makeRoom: false, edit: false, belt: false, collapse: false)
    /// The interface's bars as Edit layout moves them (see PanelLayoutModel.swift), whether it is
    /// on, and what goes up as a bar moves.
    @ObservationIgnored let barLayout = BarLayout()
    /// Edit layout's named layouts (see PanelLayoutModel.swift), and what goes up as they change.
    @ObservationIgnored let namedLayouts = NamedLayouts()
    var namedChanges = 0
    var editingLayout = false
    var barChanges = 0
    /// Where the bar or window piece held was pressed (interface points): the finger is there plus
    /// the drag, which decides where a bar turns and goes, and where a window is let go (a tab, a
    /// park on the Tool Belt).
    @ObservationIgnored var heldAt = CGPoint.zero
    @ObservationIgnored var barsLandscape: Bool?
    var layoutChanges = 0
    /// The colour panel's grabber is being dragged out: the panel stays, unseen, until let go.
    var colorsUndocking = false
    private(set) var canUndo = false
    private(set) var canRedo = false
    private(set) var currentBrush: BrushInfo?
    /// The current brush's saved sizes and opacities: the side sliders' notches (0..1).
    private(set) var sizeNotches: [Float] = []
    private(set) var opacityNotches: [Float] = []
    /// The panel beside a slider: it comes up as the slider is dragged or held, and stays up when
    /// the finger lifts, for its + to be tapped, until the next touch off it and the side bar, a
    /// tap on the slider's thumb or a tap elsewhere on its track.
    var sliderPanel: SliderPanel?
    private(set) var notice: Notice?
    @ObservationIgnored private var notices = 0

    /// Window pixels to a point, as the canvas's view has it.
    var pixels: CGFloat = 2
    /// The interface is hidden (four fingers, or Full Screen).
    private(set) var barsHidden = false
    /// The eyedropper, while it is open.
    private(set) var picking: PickState?
    /// Liquify's ring where its brush is on the canvas or the Pencil hovers, while it shows.
    private(set) var liquifyRing: LiquifyRing?
    @ObservationIgnored private var pendingPick: (x: Float, y: Float)?
    @ObservationIgnored private var pickRunning = false
    @ObservationIgnored private var pickEnding = false
    /// A stroke held still and snapped to a shape; `quickShapeEditing` shows its handles.
    private(set) var quickShape: QuickShapeInfo?
    /// The core's touches take the handles only while they show: a touch on one drags it.
    var quickShapeEditing = false {
        didSet {
            if quickShapeEditing != oldValue {
                session.setShapeEditing(editing: quickShapeEditing)
            }
        }
    }
    /// The current layer turned a change away.
    private(set) var blocked: BlockedLayer?
    /// A stroke began on a text layer: it takes paint once rasterized.
    var askRasterize = false
    /// Layer Select found more than one layer under the finger.
    var layerChoice: LayerChoiceAt?
    /// Colours painted with lately (0xRRGGBB), newest first.
    private(set) var history: [UInt32] = []
    /// Whether a mask is current, the colour then the one masks paint with.
    @ObservationIgnored private var onMask = false
    /// The colour not in use (hue, saturation, brightness): masks' while a layer of another kind is
    /// current, the brush's while a mask is.
    @ObservationIgnored private var otherColour: [Float] = CanvasModel.keptColours.mask()
    /// What is drawn over the canvas follows the view while it moves into place.
    @ObservationIgnored private var settling: Timer?
    /// A save failed and was told of: the next isn't, until one succeeds again.
    @ObservationIgnored private var saveFailing = false
    @ObservationIgnored private var saveWatch: Timer?

    /// The colour history, kept across artworks and, in its file, from one run of the app to the
    /// next: each canvas's paint strokes add to it.
    static let colourHistory: ColourHistory = {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory())
        try? FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
        return ColourHistory.open(path: support.appendingPathComponent("colour-history.json").path)
    }()

    /// The brush colour, the masks' and the second colour, kept by the shared core in their file as
    /// each changes, so the next start finds them however this run ends (killed, nothing runs on
    /// the way out).
    static let keptColours: KeptColours = {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory())
        try? FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
        let kept = KeptColours.open(path: support.appendingPathComponent("colour").path)
        // the colours earlier versions kept in the app's settings, once
        if !kept.wasKept() {
            kept.keep(brush: AppSettings.shared.brushColor, mask: AppSettings.shared.maskColor)
        }
        return kept
    }()

    /// The modify button was pressed: the next touch on the canvas picks a colour (the touches
    /// know too).
    var pickNext: Bool {
        get { pickNextShown }
        set {
            pickNextShown = newValue
            session.setPickNext(on: newValue)
        }
    }

    private var pickNextShown = false

    /// □ is held down: a canvas touch now does what □ + Touch (or □ + Pen) is set to.
    private(set) var modifyHeld = false
    @ObservationIgnored private var modifyDownAt = Date.distantPast
    @ObservationIgnored private var modifyUsed = false

    // the modes the top bar's buttons open (each still to come on the iPad)
    private(set) var transforming = false
    private(set) var selecting = false
    /// The export card, and its Cancel tapped.
    var exportShown: ProgressShown?
    /// The import card while a file's brushes come in: how far, and its name.
    var importShown: ProgressShown?
    @ObservationIgnored var importCancelled = false
    @ObservationIgnored var exportCancelled = false
    /// An export is under way, or one cancelled is still ending: the next waits for it.
    @ObservationIgnored var exportBusy = false
    /// How a picture is being brought in; what waits for a PDF's quality; what a small alert says.
    var insertAsk: InsertAsk?
    var insertPrivate = false
    var pdfAsking: ShareKind?
    var saying: (title: String, message: String)?
    /// The Layers panel and the brush library floating in windows of their own, while a plugin lets
    /// them (FloatingPanels.swift).
    @ObservationIgnored let floating = FloatingPanels()
    /// The size and opacity side bar shows.
    var showSideBar = true {
        didSet { applyFitInsets() }
    }
    /// The side bar's centre down its edge, a share of the window's height, kept from one start to
    /// the next (the same for either edge and either way up). Moved by dragging the modify button.
    var sideBarCentre = sideBarKeptCentre(
        kept: (UserDefaults.standard.object(forKey: sideBarCentreKey()) as? NSNumber)?.floatValue ?? sideBarFirstCentre()
    )
    /// Where the side bar shows while the modify button drags it (none at its place).
    var sideBarMoving: SideBarShown?
    /// Share's animated export, while its screen is up.
    var animatedExport: AnimatedFormat?
    /// A CMYK canvas's inks for the Value picker: the inks a canvas colour prints with, and back.
    private(set) var inks: Inks?
    /// The single touch gestures companion shows, and what a lone finger on the canvas does with it.
    var singleTouchCompanion = false
    var companionMode: CompanionMode?
    @ObservationIgnored var colorNames = false
    @ObservationIgnored var feedbackSounds = false
    @ObservationIgnored var naming: Task<Void, Never>?
    @ObservationIgnored var namedAt = Date.distantPast

    /// The QuickMenu, open around this window point (in points); the Copy & Paste panel.
    var quickMenuAt: CGPoint?
    /// The button the touch that opened the QuickMenu aims at while it is still down (it shows
    /// pressed).
    var quickMenuAimed: Int?
    /// Where the QuickMenu's ring is drawn (its middle, in points) while its buttons take aim: none
    /// while a button's Set Action or the menus' list shows. Set by the ring as it is laid out.
    @ObservationIgnored var quickRing: CGPoint?
    var copyPasteOpen = false

    /// The adjustment open, its values as the core has them, the menu a tap on the canvas opened
    /// during it (where, in points), and liquify's list (1) or adjust slider (2).
    private(set) var adjustment: Adjustment?
    private(set) var adjustShown: AdjustShown?
    var adjustMenuAt: CGPoint?
    var liquifyPopup = 0
    /// Layer or Pencil shows under the bar.
    var adjustModesOpen = false
    /// The touch coming down closed that menu: the tap it makes doesn't open it again.
    @ObservationIgnored private(set) var closedAdjustMenu = false

    var adjusting: Bool {
        adjustment != nil
    }
    private(set) var recoloring = false

    /// The Actions panel's tab, kept from one session to the next.
    var actionsTab: Int {
        get { AppSettings.shared.actionsTab }
        set { AppSettings.shared.actionsTab = newValue }
    }
    /// What was last cut or copied here, for pasting, kept as it is; it goes on the system's
    /// clipboard too, in place of what that held, as a picture other apps paste.
    @ObservationIgnored private var clipboard: ThumbnailImage?
    /// The system clipboard's count of changes when the last copy here was made, and once its
    /// picture went on it: a count past both is another app's copy, made since.
    @ObservationIgnored private var clipboardCount = -1
    @ObservationIgnored private var clipboardOwnCount = -1
    /// Which copy went to the system's clipboard last: one still on its way is left out once a
    /// newer one is made.
    @ObservationIgnored private var clipTurn = 0
    /// Paste has something to take: a copy made here, or a picture on the system's clipboard.
    private(set) var canPaste = false
    /// The drawing guide is on.
    var guideOn: Bool {
        guide.info.on
    }

    // the layers, top first, the background under them, and their thumbnails
    private(set) var layers: [LayerInfo] = []
    private(set) var background = BackgroundInfo(r: 1, g: 1, b: 1, visible: true)
    private(set) var thumbnails: [UInt64: UIImage] = [:]
    /// The pixels' version each thumbnail was read at: read again only once its layer's is new.
    @ObservationIgnored private var thumbnailVersions: [UInt64: UInt64] = [:]
    /// The blend modes, for the letters on the layers' rows.
    @ObservationIgnored let blendModeList = blendModes()

    // the brush library
    private(set) var brushSets: [BrushSetInfo] = []
    /// The set the library shows.
    private(set) var shownSet = 0
    /// Each set's last chosen brush (its place in the set).
    private(set) var setChoice: [Int: Int] = [:]
    /// The brushes' sample strokes, by `brushKey`, and those whose stroke runs under its name.
    private(set) var previews: [String: UIImage] = [:]
    private(set) var shadedNames: [String: Bool] = [:]
    @ObservationIgnored private var previewsAsked: Set<String> = []
    /// The sample strokes held, the last drawn last: past `previewsMost` (by the device's memory)
    /// the first go, and a row showing one draws it again. Kept all, every set looked through would
    /// hold some 100 MB of pictures.
    @ObservationIgnored private var previewOrder: [String] = []
    private static let previewsMost = Int(brushPreviewsKept(memory: ProcessInfo.processInfo.physicalMemory, width: 530, height: 162))
    /// Goes up as the library changes: a preview drawn for a place that has since moved is dropped.
    @ObservationIgnored private var previewsMade = 0
    /// The Recent set's place among the sets.
    static let recentSet = -1
    /// The Recent set: the brushes last painted with, and those pinned there.
    private(set) var recentBrushes: [RecentBrush] = []
    /// The library's brush swiped open to its buttons (its key), if one is.
    var swipedBrush: String?
    /// The brushes of the shown set picked by sliding them right, by place ("set-index").
    var pickedBrushes: [String] = []
    /// The set whose name is being edited.
    var renamingSet: Int?
    /// The brush whose name is being edited in place, from its menu (its key).
    var renamingBrush: String?
    /// A brush found from the Recent set, to be scrolled to in its own.
    var foundBrush: String?
    /// The brush chosen before the current one, for Previous brush.
    @ObservationIgnored private var lastBrush: (set: UInt32, index: UInt32)?
    /// Brushes read from files, waiting to join the library.
    @ObservationIgnored private var brushesRead: [BrushesRead] = []
    /// Every brush library, the one in use among them: for the libraries' cards and the title.
    private(set) var brushLibraries: [BrushLibraryInfo] = []
    /// The library panel shows every library's card rather than the one in use.
    var showingLibraries = false
    /// The library whose name is being edited (its place), if one is.
    var renamingLibrary: Int?
    /// Library cards' brush strokes, drawn small, by "library-set-index".
    private(set) var cardPreviews: [String: UIImage] = [:]
    @ObservationIgnored private var cardPreviewsAsked: Set<String> = []
    /// Goes up as the libraries are read again: a card's stroke drawn for a place that has since
    /// moved is dropped.
    @ObservationIgnored private var cardPreviewsMade = 0
    /// The library couldn't be kept and that was told: not again until it is kept once more.
    @ObservationIgnored private var libraryFailing = false
    /// Writes of the library, one at a time: each takes the library as it is when it runs.
    private static let libraryWrites = DispatchQueue(label: "ProCraft.brushLibrary", qos: .utility)
    /// The brush studio.
    @ObservationIgnored private(set) lazy var studio = StudioModel(model: self)
    @ObservationIgnored private(set) lazy var drop = ColorDrop(model: self)
    @ObservationIgnored private(set) lazy var selection = SelectionTool(model: self)
    @ObservationIgnored private(set) lazy var transform = TransformTool(model: self)
    @ObservationIgnored private(set) lazy var gradientMap = GradientMapTool(model: self)
    @ObservationIgnored private(set) lazy var crop = CropTool(model: self)
    @ObservationIgnored private(set) lazy var recolor = RecolorTool(model: self)
    @ObservationIgnored private(set) lazy var guide = GuideTool(model: self)
    @ObservationIgnored private(set) lazy var reference = ReferenceTool(model: self)
    @ObservationIgnored private(set) lazy var timeLapse = TimeLapseTool(model: self)
    @ObservationIgnored private(set) lazy var animationAssist = AnimationAssist(model: self)
    @ObservationIgnored private(set) lazy var text = TextTool(model: self)
    /// The model the artwork paints on, if it is one.
    @ObservationIgnored private(set) lazy var scene = ModelScene(model: self)
    /// The middle of the screen, window pixels.
    @ObservationIgnored var screenCentre = CGPoint.zero
    /// The layer whose opacity a drag changes, while the mode is on, and its opacity as it is dragged.
    private(set) var opacityLayer: LayerInfo?
    private(set) var opacityValue: Float = 1
    /// The view as the core has it: `[a, b, c, d, e, f]`, canvas pixels to window pixels.
    private(set) var viewMatrix: [Float] = []
    /// Delete on a locked layer: why not, OK alone.
    var lockedDeleteTold = false
    /// Gesture controls are open, on this page: it opens on the page it was last on.
    var gestureControlsOpen = false
    var canvasInfoOpen = false
    var licencesOpen = false
    var gesturePage = GesturePurpose.eyedropper
    /// The palettes, kept by the shared core across artworks.
    static let paletteStore: Palettes = {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory())
        try? FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
        return Palettes.open(path: support.appendingPathComponent("palettes.json").path)
    }()
    private(set) var palettes: [PaletteInfo] = []
    /// The palette shown under the history in the other colour modes.
    private(set) var defaultPalette = 0
    var harmonyKind = HarmonyKind.complementary
    /// Where the colour painted with stands in the colour model, kept while it is still the colour.
    @ObservationIgnored let colourPlace = ColourPlace()
    /// The background's colour being picked, instead of the layers.
    var backgroundPick: HeldColor?
    /// A question open over everything.
    var question: Question? {
        didSet {
            // while it is up, brushes read from a file wait to join the library: it may hold a
            // brush by its place
            if question == nil {
                addBrushesRead()
            }
        }
    }

    init(session: CanvasSession, dir: String) {
        self.session = session
        self.dir = dir
        CanvasLife.made(.model)
        // the artwork open: where layers held out of another's layers panel land
        HeldLayers.shared.canvas = self
        CanvasLife.follow(self)
        _ = session.openBrushes(dir: Self.brushesDir)
        // the plugins on first: their brush engines make brushes of the files waiting too
        applyPlugins()
        PluginsModel.shared.onChange = { [weak self] in self?.applyPlugins() }
        PluginsModel.shared.onWake = { [weak self] in self?.pluginsWoke() }
        readLayout()
        addPendingBrushes()
        brushSets = session.brushLibrary()
        readLibraries()
        readSetChoices()
        let settings = AppSettings.shared
        session.setSelectionVisibility(visibility: settings.selectionVisibility)
        refreshCanvasSpace()
        readAppSettings()
        session.setBrushScaling(onScreen: settings.brushOnScreen)
        session.setLightInterface(on: settings.lightInterface)
        applyInput()
        session.useColourHistory(history: Self.colourHistory)
        history = Self.colourHistory.colours()
        refreshPalettes()
        // the colour as it was last left
        let brush = Self.keptColours.brush()
        hue = brush.first ?? AppSettings.defaultHue
        saturation = brush.dropFirst().first ?? 1
        brightness = brush.dropFirst(2).first ?? 1
        applyColor()
        tool = session.info().tool
        currentBrush = session.currentBrush()
        if let current = currentBrush {
            shownSet = Int(current.set)
        }
        readSliders()
        refresh()
        pushSecondary()
        // a model is lit, and its meshes read, as it opens
        scene.start()
        // time on it counts from now (the core counts it, and each save keeps what has counted)
        session.setTracking(on: true)
        watchSaves()
    }

    deinit {
        CanvasLife.gone(.model)
        // (one left: the log says how long after)
        CanvasLife.modelGone(ObjectIdentifier(self))
    }

    /// Where the brush library and the brushes in use are kept.
    static var brushesDir: String {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory())
        let dir = support.appendingPathComponent("brushes")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir.path
    }

    // MARK: tools and panels

    /// A tool button: the first tap picks the tool, the next opens its brush library.
    func toolPressed(_ pressed: ToolKind) {
        // leaving a mode for a tool keeps what it made, and only picks the tool
        guard switchModes(.tool) else {
            select(pressed)
            return
        }
        if tool == pressed {
            toggle(.brushes)
        } else {
            select(pressed)
            if panel == .brushes {
                panel = .none
            }
        }
    }

    /// A tool button held: that tool takes the brush the current one has (erasing with the
    /// painting brush, say), and becomes the tool.
    func toolHeld(_ target: ToolKind) {
        guard let brush = currentBrush, target != tool, switchModes(.toolHeld) else { return }
        select(target)
        if session.selectBrush(set: brush.set, index: brush.index) {
            currentBrush = session.currentBrush()
            readSliders()
        }
        if panel == .brushes {
            panel = .none
        }
        let doing: String
        switch target {
        case .paint: doing = "Painting"
        case .smudge: doing = "Smudging"
        case .erase: doing = "Erasing"
        }
        showDone("\(doing) with the current brush")
    }

    func select(_ next: ToolKind) {
        feedback()
        session.setTool(tool: next)
        tool = next
        readSliders()
        currentBrush = session.currentBrush()
    }

    // MARK: the brush library

    /// A brush's key among the previews: its set and place.
    static func brushKey(_ b: BrushInfo) -> String {
        "\(b.set)-\(b.index)"
    }

    /// The icon a set shows.
    func setIcon(_ set: BrushSetInfo) -> PcIcon {
        let i = Int(set.icon)
        return PcIcons.setIcons.indices.contains(i) ? PcIcons.setIcons[i] : PcIcons.brushSet
    }

    /// Whether the library lights `b`: the current brush, or the brush last chosen in its set.
    func highlighted(_ b: BrushInfo) -> Bool {
        if let c = currentBrush, c.set == b.set {
            return c.index == b.index
        }
        return setChoice[Int(b.set)] == Int(b.index)
    }

    /// Shows set `index`; its last chosen brush becomes the current one, as choosing it again
    /// would (as the core keeps it: chosen here or anywhere else, a tool's brush held to it too).
    func showSet(_ index: Int) {
        shownSet = index
        pickedBrushes = []
        if index == Self.recentSet {
            recentBrushes = session.recentBrushes()
            return
        }
        guard index >= 0, let choice = session.brushSetChoice(set: UInt32(index)) else { return }
        chooseBrush(choice)
    }

    func chooseBrush(_ b: BrushInfo) {
        let before = currentBrush
        guard session.selectBrush(set: b.set, index: b.index) else { return }
        // the set left behind keeps showing the brush it had
        if let before {
            if before.set != b.set || before.index != b.index {
                lastBrush = (before.set, before.index)
            }
            setChoice[Int(before.set)] = Int(before.index)
        }
        currentBrush = session.currentBrush()
        setChoice[Int(b.set)] = Int(b.index)
        readSliders()
        keepChoices()
    }

    /// The colour and the brush as a plugin's action or panel left them (it may set either).
    func followPluginBrush() {
        let c = session.color()
        if c.count >= 3 {
            let rgb = c.prefix(3).map { UInt32((min(max($0, 0), 1) * 255).rounded()) }
            let packed = rgb[0] << 16 | rgb[1] << 8 | rgb[2]
            if packed != colorRgb() {
                setRgb(packed)
            }
        }
        let brush = session.currentBrush()
        if brush.set != currentBrush?.set || brush.index != currentBrush?.index {
            currentBrush = brush
            readSliders()
            keepChoices()
        }
    }

    /// Each set's last choice, as the library read last has it.
    private func readSetChoices() {
        var choices: [Int: Int] = [:]
        for (i, set) in brushSets.enumerated() {
            if let chosen = set.chosen {
                choices[i] = Int(chosen)
            }
        }
        setChoice = choices
    }

    /// As `keepChoices`, for the artwork being left.
    func keepChoicesNow() {
        keepChoices()
    }

    /// Keeps the tools' brushes, the sets' choices and each brush's sliders for the next session.
    private func keepChoices() {
        let session = session
        let dir = Self.brushesDir
        Self.libraryWrites.async { [weak self] in
            let kept = session.keepBrushChoices(dir: dir)
            DispatchQueue.main.async { self?.libraryKept(kept) }
        }
    }

    /// Tells, once until the library is kept again, that it couldn't be (the storage full, say).
    private func libraryKept(_ kept: Bool) {
        if kept {
            libraryFailing = false
        } else if !libraryFailing {
            libraryFailing = true
            showNotice("The brush library couldn't be kept.", warning: true)
        }
    }

    /// After a change to the library: read it again, keep it, and draw previews again (they go by
    /// place); or, with the core's `moved` places of a drop, keep each sample stroke with its brush
    /// (a copy its original's), drawing none again.
    func libraryChanged(moved: [BrushPlaceChange]? = nil) {
        // the strokes going with their brushes, in the order they were kept (each copy after its
        // original), taken before they are let go
        let key = { (p: BrushPlace) in "\(p.set)-\(p.index)" }
        let rank = Dictionary(previewOrder.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
        let kept: [(String, UIImage, Bool)] = (moved ?? []).enumerated()
            .compactMap { i, c in rank[key(c.was)].map { ($0, i, c) } }
            .sorted { ($0.0, $0.1) < ($1.0, $1.1) }
            .compactMap { _, _, c in previews[key(c.was)].map { (key(c.now), $0, shadedNames[key(c.was)] ?? false) } }
        // picks go by place, which may hold another brush now
        pickedBrushes = []
        brushSets = session.brushLibrary()
        readLibraries()
        currentBrush = session.currentBrush()
        readSetChoices()
        if shownSet != Self.recentSet {
            shownSet = min(max(shownSet, 0), max(brushSets.count - 1, 0))
        }
        recentBrushes = session.recentBrushes()
        readSliders()
        previewsMade += 1
        previews = [:]
        shadedNames = [:]
        previewsAsked = []
        previewOrder = []
        for (now, image, shaded) in kept {
            keepPreview(now, image, shaded: shaded)
        }
        keepBrushLibrary()
    }

    func duplicateBrush(_ b: BrushInfo) {
        guard session.duplicateBrush(set: b.set, index: b.index) != nil else { return }
        libraryChanged()
    }

    func deleteBrush(_ b: BrushInfo) {
        if session.deleteBrush(set: b.set, index: b.index) {
            libraryChanged()
        }
    }

    /// The places in the shown set of the brushes that came with the app and are changed: their
    /// rows offer Reset. Asked of the core once a library change (or another set shown).
    var resettableBrushes: Set<UInt32> {
        guard shownSet != Self.recentSet, shownSet >= 0 else { return [] }
        if let kept = resettableKept, kept.set == shownSet, kept.made == previewsMade {
            return kept.places
        }
        let places = Set(session.resettableBrushes(set: UInt32(shownSet)))
        resettableKept = (shownSet, previewsMade, places)
        return places
    }

    @ObservationIgnored private var resettableKept: (set: Int, made: Int, places: Set<UInt32>)?

    /// A changed brush that came with the app back to how it came (its name kept); a tool using it
    /// paints so.
    func resetBrush(_ b: BrushInfo) {
        if session.resetBrush(set: b.set, index: b.index) {
            libraryChanged()
        }
    }

    /// A brush of the shown set slid right: picked, or no longer.
    func togglePickedBrush(_ b: BrushInfo) {
        let key = Self.brushKey(b)
        if let i = pickedBrushes.firstIndex(of: key) {
            pickedBrushes.remove(at: i)
        } else {
            pickedBrushes.append(key)
        }
    }

    /// A picked brush's place ("set-index").
    private func pickedPlace(_ key: String) -> (set: UInt32, index: UInt32)? {
        let parts = key.split(separator: "-").compactMap { UInt32($0) }
        guard parts.count == 2 else { return nil }
        return (parts[0], parts[1])
    }

    /// One brush is picked, in the current brush's set (which counts as picked): two, so Combine
    /// shows beside Delete.
    var canCombinePicked: Bool {
        guard let c = currentBrush, pickedBrushes.count == 1, let p = pickedBrushes.first.flatMap(pickedPlace) else { return false }
        return p.set == c.set
    }

    /// The picked brush becomes the current brush's second; a tool on either has the pair. Either
    /// a pair already, or one the app comes with: said so, nothing done.
    func combinePicked() {
        guard let c = currentBrush, pickedBrushes.count == 1, let p = pickedBrushes.first.flatMap(pickedPlace) else { return }
        if let refusal = session.combineRefusal(set: c.set, first: c.index, second: p.index) {
            showNotice(refusal)
            return
        }
        pickedBrushes = []
        if session.combineBrushes(set: c.set, first: c.index, second: p.index) {
            libraryChanged()
        }
    }

    /// The picked brushes deleted, from the last up so the places of the rest hold.
    func deletePickedBrushes() {
        let places = pickedBrushes.compactMap(pickedPlace).sorted { $0.index > $1.index }
        pickedBrushes = []
        let deleted = places.filter { session.deleteBrush(set: $0.set, index: $0.index) }
        if !deleted.isEmpty {
            libraryChanged()
        }
    }

    /// `brushes` (of one set) dragged together and let go `over` a set's row, a brush of the set
    /// shown (its upper or lower half) or its list: along their own set they move there, the first
    /// there and the rest after it; onto another set they are copied there, those dragged staying
    /// where they were (the core's `brushDropPlace` says where).
    func dropBrushesOver(_ brushes: [BrushInfo], over: BrushDropOver) {
        guard let first = brushes.first else { return }
        let indices = brushes.filter { $0.set == first.set }.map(\.index)
        // the sample strokes held go with their brushes, none drawn again (the rows would show
        // blank meanwhile)
        let kept: [BrushPlace] = previews.keys.compactMap { key in
            let parts = key.split(separator: "-").compactMap { UInt32($0) }
            return parts.count == 2 ? BrushPlace(set: parts[0], index: parts[1]) : nil
        }
        if let moved = session.dropBrushesOverKeeping(set: first.set, indices: indices, over: over, kept: kept) {
            libraryChanged(moved: moved)
        }
    }

    /// A new brush at the top of the shown set, opened in the studio.
    func newBrush() {
        if shownSet == Self.recentSet {
            shownSet = currentBrush.map { Int($0.set) } ?? 0
        }
        guard session.newBrush(set: UInt32(shownSet)) != nil else { return }
        libraryChanged()
        studio.brandNew = true
        studio.open()
    }

    /// A new set at the top of the library, shown, with its name ready to edit.
    func newBrushSet() {
        shownSet = Int(session.newBrushSet())
        libraryChanged()
        renamingSet = shownSet
    }

    /// Names brush `b` (from its menu in the library).
    func renameBrush(_ b: BrushInfo, name: String) {
        renamingBrush = nil
        if session.renameBrush(set: b.set, index: b.index, name: name) {
            libraryChanged()
        }
    }

    func renameBrushSet(_ i: Int, name: String) {
        renamingSet = nil
        if session.renameBrushSet(set: UInt32(i), name: name) {
            libraryChanged()
        }
    }

    func changeBrushSetIcon(_ i: Int, icon: Int) {
        if session.setBrushSetIcon(set: UInt32(i), icon: UInt32(icon)) {
            libraryChanged()
        }
    }

    /// Moves set `from` to place `to` (a set held and dragged onto another); the shown set stays
    /// shown.
    func moveBrushSet(from: Int, to: Int) {
        guard from != to, session.moveBrushSet(set: UInt32(from), to: UInt32(to)) else { return }
        if shownSet == from {
            shownSet = to
        } else if shownSet > from, shownSet <= to {
            shownSet -= 1
        } else if shownSet >= to, shownSet < from {
            shownSet += 1
        }
        libraryChanged()
    }

    func duplicateBrushSet(_ i: Int) {
        guard let made = session.duplicateBrushSet(set: UInt32(i)) else { return }
        shownSet = Int(made)
        libraryChanged()
    }

    func deleteBrushSet(_ i: Int) {
        guard session.deleteBrushSet(set: UInt32(i)) else { return }
        if shownSet >= i {
            shownSet = max(shownSet - 1, 0)
        }
        libraryChanged()
    }

    // the brush libraries

    /// The library in use's name, and its place among them.
    var libraryName: String {
        brushLibraries.first { $0.current }?.name ?? "Brush library"
    }

    var libraryPlace: Int {
        brushLibraries.firstIndex { $0.current } ?? 0
    }

    private func readLibraries() {
        brushLibraries = session.brushLibraries()
        // the cards' strokes go by place, which may have changed
        cardPreviews = [:]
        cardPreviewsAsked = []
        cardPreviewsMade += 1
    }

    /// Draws brush `index` of set `set` of library `library` small for its card, once, off the
    /// main thread.
    func loadCardPreview(library: Int, set: UInt32, index: UInt32) {
        let key = "\(library)-\(set)-\(index)"
        guard cardPreviews[key] == nil, !cardPreviewsAsked.contains(key) else { return }
        cardPreviewsAsked.insert(key)
        let session = session
        let made = cardPreviewsMade
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let t = session.brushLibraryPreview(library: UInt32(library), set: set, index: index, width: 240, height: 74)
            let image = t.flatMap { Self.image($0) }
            DispatchQueue.main.async {
                guard let self, let image, self.cardPreviewsMade == made else { return }
                self.cardPreviews[key] = image
            }
        }
    }

    /// Runs `work` on the libraries off the main thread (it reads and writes their files, one write
    /// at a time with the library's own), then reads them again; `changed`: the library in use may
    /// be another, so everything shown of it is read again. Tells `failure` if it didn't work.
    private func libraryWork(changed: Bool, failure: String, _ work: @escaping (CanvasSession) -> Bool) {
        let session = session
        Self.libraryWrites.async { [weak self] in
            let ok = work(session)
            DispatchQueue.main.async {
                guard let self else { return }
                if !ok {
                    self.showNotice(failure, warning: true)
                }
                if ok, changed {
                    self.libraryChanged()
                    let set = self.currentBrush.map { Int($0.set) } ?? 0
                    self.shownSet = min(max(set, 0), max(self.brushSets.count - 1, 0))
                }
                self.readLibraries()
            }
        }
    }

    /// Brings library `i` into use and shows it.
    func openLibrary(_ i: Int) {
        showingLibraries = false
        guard brushLibraries.indices.contains(i), !brushLibraries[i].current else { return }
        libraryWork(changed: true, failure: "This library can't be opened.") { $0.openBrushLibrary(index: UInt32(i)) }
    }

    func renameLibrary(_ i: Int, name: String) {
        renamingLibrary = nil
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, brushLibraries.indices.contains(i), brushLibraries[i].name != trimmed else { return }
        libraryWork(changed: false, failure: "The library couldn't be renamed.") { $0.renameBrushLibrary(index: UInt32(i), name: name) }
    }

    func newLibrary() {
        libraryWork(changed: false, failure: "A new library couldn't be made.") { $0.newBrushLibrary() != nil }
    }

    func duplicateLibrary(_ i: Int) {
        libraryWork(changed: false, failure: "The library couldn't be copied.") { $0.duplicateBrushLibrary(index: UInt32(i)) != nil }
    }

    func deleteLibrary(_ i: Int) {
        let current = brushLibraries.indices.contains(i) && brushLibraries[i].current
        libraryWork(changed: current, failure: "The library couldn't be deleted.") { $0.deleteBrushLibrary(index: UInt32(i)) }
    }

    /// The library as it ships, back beside the others.
    func restoreLibraries() {
        libraryWork(changed: false, failure: "The library couldn't be put back.") { $0.restoreStockBrushLibrary() != nil }
    }

    /// The library in use written to a library file and handed to the share sheet; told if it
    /// couldn't be (it has no brushes, say). It is written a brush at a time, so however big the
    /// library, only one brush's pictures are held.
    func shareLibrary() {
        let session = session
        let name = libraryName
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let file = Sharing.exportsDir
                .appendingPathComponent(Sharing.safeName(name, otherwise: "Brushes"))
                .appendingPathExtension("brushlibrary")
            let made: URL? = (try? session.writeBrushLibraryFile(path: file.path, writing: nil)) != nil ? file : nil
            DispatchQueue.main.async {
                if let made {
                    Sharing.share([made])
                } else {
                    self?.showNotice("This library couldn't be shared.", warning: true)
                }
            }
        }
    }

    /// Pins a brush of the Recent set there, or unpins it.
    func pinRecentBrush(_ b: BrushInfo, pinned: Bool) {
        guard session.pinRecentBrush(set: b.set, index: b.index, pinned: pinned) else { return }
        recentBrushes = session.recentBrushes()
        keepChoices()
    }

    /// Takes a brush out of the Recent set.
    func clearRecentBrush(_ b: BrushInfo) {
        guard session.clearRecentBrush(set: b.set, index: b.index) else { return }
        recentBrushes = session.recentBrushes()
        keepChoices()
    }

    /// Empties the Recent set, its pinned brushes too.
    func clearRecentBrushes() {
        session.clearRecentBrushes()
        recentBrushes = []
        keepChoices()
    }

    /// A brush of the Recent set shown in its own set, chosen there.
    func findBrush(_ b: BrushInfo) {
        shownSet = Int(b.set)
        chooseBrush(b)
        foundBrush = Self.brushKey(b)
    }

    /// Back to the brush chosen before this one (and Previous brush again comes back here). Nothing
    /// calls this until the gesture controls are on the iPad.
    func previousBrush() {
        guard let last = lastBrush else { return }
        let now = currentBrush
        guard session.selectBrush(set: last.set, index: last.index) else { return }
        lastBrush = now.map { ($0.set, $0.index) }
        currentBrush = session.currentBrush()
        setChoice[Int(last.set)] = Int(last.index)
        readSliders()
        keepChoices()
    }

    /// A brush, or (no brush) the shown set, written to a file and handed to the share sheet.
    func shareBrush(_ b: BrushInfo?) {
        let session = session
        let set = shownSet
        guard b != nil || brushSets.indices.contains(set) else { return }
        let name = b?.name ?? brushSets[set].name
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            // written straight to the file, a set a brush at a time (whole, or not at all)
            let file = Sharing.exportsDir
                .appendingPathComponent(Sharing.safeName(name, otherwise: "Brush"))
                .appendingPathExtension(b != nil ? "brush" : "brushset")
            let written: Void?
            if let b {
                written = try? session.writeBrushFile(set: b.set, index: b.index, path: file.path)
            } else {
                written = try? session.writeBrushSetFile(set: UInt32(set), path: file.path, writing: nil)
            }
            let made: URL? = written != nil ? file : nil
            DispatchQueue.main.async {
                if let made {
                    Sharing.share([made])
                } else {
                    self?.showNotice("The brush couldn't be exported.", warning: true)
                }
            }
        }
    }

    /// The import card over layers brought in from another artwork: `name` under "Importing", the
    /// pie full with its check at once (they are in already), gone after a moment as an import's is.
    func showBroughtIn(_ name: String) {
        guard importShown == nil, exportShown == nil else { return }
        importCancelled = false
        importShown = ProgressShown(progress: 1, done: true, detail: name)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { [weak self] in
            self?.importShown = nil
        }
    }

    /// A brush or set file from elsewhere: read off the main thread, it joins the library and its
    /// set is shown.
    func importBrushes(from url: URL, then: (() -> Void)? = nil) {
        let name = url.lastPathComponent
        // the import card: its pie creeps on while the file is read, full with a check once done
        guard importShown == nil, exportShown == nil else {
            then?()
            return
        }
        importCancelled = false
        importShown = ProgressShown(progress: 0, detail: name)
        // the pie follows the reading, a brush at a time, then a plugin's brush engine's; Cancel
        // stops it
        let reading = BrushFileReading()
        let creeping = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] _ in
            guard let self else { return }
            if self.importCancelled {
                reading.cancel()
                return
            }
            let engine = reading.engineSize() > 0
            self.importShown = ProgressShown(progress: engine ? reading.engineProgress() : reading.progress(), detail: name)
        }
        let session = session
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            // copied first and read from the copy, so a set of gigabytes is never held whole (the
            // picker's own copy going once it is copied)
            let copied = Result { try url.copyPickedOrWhy() }
            url.dropPickedCopy()
            let copy = try? copied.get()
            let read = copy.flatMap { readBrushesFile(path: $0.path, fileName: name, reading: reading) }
            // plugins' brush engines make theirs of the file here too, off the main thread, with what
            // the app may still take
            if let read {
                DeviceMemory.tell()
                session.makeEngineBrushes(read: read, reading: reading)
            }
            if let copy {
                try? FileManager.default.removeItem(at: copy)
            }
            then?()
            DispatchQueue.main.async {
                creeping.invalidate()
                guard let self else { return }
                guard !self.importCancelled else {
                    self.importShown = nil
                    return
                }
                if read != nil {
                    self.importShown = ProgressShown(progress: 1, done: true, detail: name)
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { self.importShown = nil }
                } else {
                    self.importShown = nil
                }
                if case let .failure(error) = copied {
                    ImportProblem.tell("\(name): this file couldn't be read.", reason: ImportProblem.reason(error))
                } else if let read {
                    self.brushesRead.append(read)
                    self.addBrushesRead()
                    self.tellEngine(reading)
                } else {
                    self.showNotice("This file has no brushes in it.", warning: true)
                }
            }
        }
    }

    /// What a plugin's brush engine said of a file it had: one that went wrong (a title of its own)
    /// as an alert, else in passing.
    private func tellEngine(_ reading: BrushFileReading) {
        guard let notice = reading.notice() else { return }
        if let title = reading.noticeTitle() {
            saying = (title, notice)
        } else {
            showNotice(notice)
        }
    }

    /// Brush files brought in with no artwork open join the library now: off the main thread, each
    /// read a brush at a time (a big set is never held whole), oldest first. A file not read yet
    /// stays for the next canvas if this one closes first.
    private func addPendingBrushes() {
        let session = session
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let manager = FileManager.default
            let files = ((try? manager.contentsOfDirectory(at: Gallery.pendingBrushes, includingPropertiesForKeys: [.creationDateKey])) ?? [])
                .sorted { a, b in
                    let at = { (u: URL) in (try? u.resourceValues(forKeys: [.creationDateKey]).creationDate) ?? .distantPast }
                    return at(a) < at(b)
                }
            for file in files {
                guard self != nil else { return }
                // the name it came with, after what kept it apart
                let name = String(file.lastPathComponent.dropFirst(37))
                let reading = BrushFileReading()
                let read = readBrushesFile(path: file.path, fileName: name, reading: nil)
                if let read {
                    DeviceMemory.tell()
                    session.makeEngineBrushes(read: read, reading: reading)
                }
                try? manager.removeItem(at: file)
                DispatchQueue.main.async {
                    guard let self, let read else { return }
                    self.brushesRead.append(read)
                    self.addBrushesRead()
                    // only what went wrong: what came in is said as it joins
                    if reading.noticeTitle() != nil {
                        self.tellEngine(reading)
                    }
                }
            }
        }
    }

    /// Brushes read meanwhile join the library (a set of their own at the top, or a brush at the
    /// top of a set), that set shown; not while the studio or a question holds a brush by its
    /// place, which they would move: then once that ends.
    func addBrushesRead() {
        guard !studio.isOpen, question == nil, !brushesRead.isEmpty else { return }
        if shownSet == Self.recentSet {
            shownSet = currentBrush.map { Int($0.set) } ?? 0
        }
        var joined = false
        for read in brushesRead {
            // a library of its own is brought into use off the main thread (its files written)
            if read.isLibrary() {
                libraryWork(changed: true, failure: "This library couldn't be added.") { $0.addBrushesRead(read: read, shown: 0) != nil }
                continue
            }
            joined = true
            if let set = session.addBrushesRead(read: read, shown: UInt32(shownSet)) {
                shownSet = Int(set)
            }
        }
        brushesRead = []
        libraryChanged()
        if joined {
            showDone("Brushes added to the library.")
        }
    }

    /// Draws `b`'s sample stroke off the main thread (half its own canvas: the cell shows it across
    /// its width), and whether it runs under the brush's name. None comes until the canvas has its
    /// GPU, so one that doesn't is asked for again a little later, a few times.
    func loadPreview(_ b: BrushInfo, tries: Int = 8) {
        let key = Self.brushKey(b)
        guard previews[key] == nil, !previewsAsked.contains(key) else { return }
        previewsAsked.insert(key)
        let session = session
        let name = b.name
        let made = previewsMade
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let t = session.brushPreview(set: b.set, index: b.index, width: 530, height: 162),
                  let image = Self.image(t) else {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                    guard self?.previewsMade == made else { return }
                    self?.previewsAsked.remove(key)
                    if tries > 1 {
                        self?.loadPreview(b, tries: tries - 1)
                    }
                }
                return
            }
            // the name's box (19.5 in, 14 to 26 down, about 7.7 a letter wide, in a cell the
            // picture fills 80 high) covered more than 2/255 on average
            let k: Float = 162 / 80
            let x0 = Int((19.5 + 6.85) * k)
            let x1 = min(Int((19.5 + 6.85 + 7.7 * Float(name.count)) * k), Int(t.width))
            let y0 = Int(14 * k)
            let y1 = Int(26 * k)
            var cover = 0
            if x1 > x0 {
                for y in y0 ..< y1 {
                    for x in x0 ..< x1 {
                        cover += Int(t.rgba[(y * Int(t.width) + x) * 4 + 3])
                    }
                }
            }
            let under = x1 > x0 && cover > 2 * (x1 - x0) * (y1 - y0)
            DispatchQueue.main.async {
                guard self?.previewsMade == made else { return }
                self?.keepPreview(key, image, shaded: under)
            }
        }
    }

    /// The library closed, its lists standing as `spot` says (kept for when it opens again on the
    /// same set): the core lets go of the canvas its sample strokes are drawn on (100 MB and more
    /// of the GPU's memory after a heavy set), made again for the next. The pictures stay, so it
    /// opens again at once.
    func libraryClosed(_ spot: LibraryScroll?) {
        if let spot {
            session.libraryClosed(scroll: spot)
        }
        let session = session
        DispatchQueue.global(qos: .utility).async { session.letGoOfPreviews() }
    }

    /// Where the brush library's lists start as it opens: as they stood when it last closed on
    /// the set it shows now, else none (the shown set and the brush in use are brought into sight).
    func libraryStart() -> LibraryScroll? {
        session.libraryOpens(shownSet: Int32(clamping: shownSet))
    }

    /// `image` kept as brush `key`'s sample stroke, the oldest let go past the most kept.
    private func keepPreview(_ key: String, _ image: UIImage, shaded: Bool) {
        previews[key] = image
        shadedNames[key] = shaded
        previewOrder.removeAll { $0 == key }
        previewOrder.append(key)
        while previewOrder.count > Self.previewsMost {
            let old = previewOrder.removeFirst()
            previews[old] = nil
            shadedNames[old] = nil
            previewsAsked.remove(old)
        }
    }

    /// A picture the core made (premultiplied RGBA rows).
    static func image(_ t: ThumbnailImage) -> UIImage? {
        let width = Int(t.width)
        let height = Int(t.height)
        guard width > 0, height > 0, t.rgba.count >= width * height * 4,
              let provider = CGDataProvider(data: Data(t.rgba) as CFData),
              let image = CGImage(
                  width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                  space: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                  provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent
              ) else { return nil }
        return UIImage(cgImage: image)
    }

    /// A picture the core made with nothing see-through in it.
    static func opaqueImage(_ t: ThumbnailImage) -> UIImage? {
        let width = Int(t.width)
        let height = Int(t.height)
        guard width > 0, height > 0, t.rgba.count >= width * height * 4,
              let provider = CGDataProvider(data: Data(t.rgba) as CFData),
              let image = CGImage(
                  width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                  space: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                  provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent
              ) else { return nil }
        return UIImage(cgImage: image)
    }

    func toggle(_ p: Panel) {
        // with a brush swiped open, its button only closes the swipe
        if p == .brushes, panel == .brushes, swipedBrush != nil {
            swipedBrush = nil
            return
        }
        feedback()
        _ = switchModes(.panel(colour: p == .color))
        // the colour button with the panel floating hidden: it shows again
        if p == .color, floatingColorsAt != nil, layoutLook.on, panelLayout.isHidden(piece: .colours) {
            hidePiece(.colours, false)
            return
        }
        // the colour button with the panel floating: it goes back in its place
        if p == .color, floatingColorsAt != nil {
            closeColours()
            panel = .none
        }
        panelFading = false
        // a panel's button with its window hidden shows the window again
        let piece = floatingPiece(p)
        if let piece, panelLayout.mayFloat(piece: piece), panelLayout.isOpen(piece: piece), panelLayout.isHidden(piece: piece) {
            hidePiece(piece, false)
            return
        }
        // as do the Layers and the brush library's buttons with theirs floating, and the others' with theirs
        if let piece, shownPiece(piece) != nil {
            closePiece(piece)
            panel = .none
        }
        panel = panel == p ? .none : p
        if panel == .layers {
            refreshThumbnails()
        }
        if p == .brushes, panel == .brushes {
            libraryOpens()
        }
    }

    /// The brush library opens, from its tool's button, a gesture or the QuickMenu alike: on the
    /// current brush's set, or on the Recent set if it was shown (read again), not on a set tapped
    /// last time that the brush didn't come from.
    private func libraryOpens() {
        if shownSet != Self.recentSet, let current = currentBrush {
            shownSet = Int(current.set)
        }
        recentBrushes = session.recentBrushes()
    }

    /// The Layers panel shows: hanging from its button, or floating.
    var layersShown: Bool {
        panel == .layers || floatingWindow(.layers) != nil
    }

    func closePanels() {
        panel = .none
        swipedBrush = nil
    }

    /// Closes the open panel by fading it away, as picking something that takes the screen does.
    func fadePanels() {
        guard panel != .none else { return }
        panel = .none
        withAnimation(Motion.panelFade, completionCriteria: .logicallyComplete) {
            panelFading = true
        } completion: { [weak self] in
            self?.panelFading = false
        }
    }

    /// The list of adjustments fades away rather than going at once as one is picked.
    private func closeForAdjustment() {
        if panel == .adjustments {
            fadePanels()
        } else {
            panel = .none
        }
    }

    /// Something is about to show over the canvas: all that hangs over it goes first.
    func closePopovers() {
        closePanels()
        sliderPanel = nil
        layerChoice = nil
        copyPasteOpen = false
    }

    /// A tap outside the open panel closes it; with a brush swiped open, only the swipe.
    func tapOutsidePanel() {
        if panel == .brushes, swipedBrush != nil {
            swipedBrush = nil
        } else {
            closePanels()
        }
    }

    /// Whether the side bar shows: a mode taking the screen slides it off its edge.
    var sideBarShown: Bool {
        showSideBar && !transforming && !selecting && crop.shown == nil && opacityLayer == nil && !guide.editing && text.info == nil
            && !scene.studioOpen
            && (!adjusting || adjustShown?.pencil == true)
    }

    /// The modes open now, as the core's `modeSwitch` takes them.
    private func openModes() -> Modes {
        Modes(
            quickshape: quickShape != nil,
            filling: drop.band == .filling,
            recolor: recoloring,
            layerOpacity: opacityLayer != nil,
            transform: transforming,
            selection: selecting,
            adjustment: adjusting
        )
    }

    /// `button` pressed: the modes it leaves behind end first (keeping what they made), as the
    /// core says; true if it goes on to do what it does.
    private func switchModes(_ button: ModeButton) -> Bool {
        let open = openModes()
        let change = modeSwitch(button: button, open: open)
        // the Selection button closing the selection tool lets go of the selection too (with
        // Color Fill, the fill as it closes does)
        if modeSwitchDeselects(button: button, open: open, colourFill: selection.colorFill) {
            selection.clear()
        }
        if change.end.quickshape { endQuickShape() }
        if change.end.filling { drop.endBand() }
        if change.end.recolor { endRecolor() }
        if change.end.layerOpacity { endLayerOpacity() }
        if change.end.transform { endTransform(commit: true) }
        if change.end.selection { closeSelecting() }
        if change.end.adjustment { endAdjustment(commit: true) }
        return change.goesOn
    }

    // MARK: Recolor and Layer Opacity

    /// Recolor on, the reticle in the middle of the screen, or off (keeping what it filled).
    func toggleRecolor() {
        if recoloring {
            _ = switchModes(.recolor)
            return
        }
        guard currentTakesChanges() else { return }
        // text takes no colour until it is rasterized
        if layers.first(where: { $0.current })?.text == true {
            askRasterize = true
            return
        }
        _ = switchModes(.recolor)
        closePanels()
        recoloring = true
        // the reticle is placed through the view
        refreshView()
        recolor.start(at: screenCentre)
    }

    /// Recolor ends, keeping what it filled.
    func endRecolor() {
        guard recoloring else { return }
        recolor.end()
        recoloring = false
        refresh()
    }

    /// A drag across the canvas changes the current layer's opacity, read in the band under the top
    /// bar; the shared touches drag it, each drag one undo step.
    func startLayerOpacity() {
        guard let l = layers.first(where: { $0.current }), l.kind == .paint || l.kind == .group else { return }
        _ = switchModes(.layerOpacity)
        closePanels()
        opacityLayer = l
        opacityValue = l.opacity
        session.setTouchLayerOpacity(id: l.id)
    }

    /// The shared touches dragged the opacity: shown as it is; let go, the layers read again.
    func layerOpacityTouched(ended: Bool) {
        guard opacityLayer != nil else { return }
        if let value = session.touchLayerOpacity() {
            opacityValue = value
        }
        if ended {
            refresh()
        }
    }

    func endLayerOpacity() {
        guard opacityLayer != nil else { return }
        session.setTouchLayerOpacity(id: nil)
        opacityLayer = nil
    }

    // MARK: transform and selection

    /// The transform button: opens transform on the current layer, or keeps it and closes.
    func toggleTransform() {
        // a picture being placed on a model is kept
        if scene.placing {
            scene.endPicture(keep: true)
            return
        }
        if transforming {
            _ = switchModes(.transform)
            return
        }
        guard currentTakesChanges() else { return }
        _ = switchModes(.transform)
        panel = .none
        pickNext = false
        guard transform.begin() else { return }
        refreshView()
        transforming = true
    }

    /// Ends transform: `commit` keeps the change as one undo step, otherwise the layer goes back.
    func endTransform(commit: Bool) {
        guard transforming else { return }
        session.transformEnd(commit: commit)
        transforming = false
        transform.ended()
        refresh()
    }

    /// The selection button: opens or closes the selection tool (a selection made stays).
    func toggleSelecting() {
        // open, it closes; else the other modes end
        guard switchModes(.selection) else { return }
        panel = .none
        pickNext = false
        selection.opened()
        selecting = true
        // the touches select from now on: the Pencil hovering shows the tool's mark, not the
        // brush's outline, before any touch
        session.setTouchSelecting(how: selection.touch())
        refreshView()
        selection.showLook()
    }

    func closeSelecting() {
        guard selecting else { return }
        selection.closed()
        selecting = false
        session.setTouchSelecting(how: nil)
        selection.showLook()
    }

    /// The Selection button held: the selection last made is selected again (the tool opening if
    /// it isn't open), and a notice says so.
    func reloadSelection() {
        if !selecting {
            toggleSelecting()
        }
        guard session.reloadSelection() else { return }
        feedback()
        selection.reloaded()
        showDone("Selection reloaded")
    }

    /// Window pixels to canvas pixels through the view, or none when it cannot be inverted.
    func windowToCanvas(_ p: CGPoint) -> CGPoint? {
        guard viewMatrix.count == 6 else { return nil }
        let m = viewMatrix.map { CGFloat($0) }
        let det = m[0] * m[3] - m[1] * m[2]
        guard abs(det) >= 1e-9 else { return nil }
        let x = p.x - m[4]
        let y = p.y - m[5]
        return CGPoint(x: (m[3] * x - m[2] * y) / det, y: (m[0] * y - m[1] * x) / det)
    }

    /// Canvas pixels to window points through the view.
    func canvasToWindow(_ p: CGPoint) -> CGPoint {
        guard viewMatrix.count == 6 else { return p }
        let m = viewMatrix.map { CGFloat($0) }
        return CGPoint(
            x: (m[0] * p.x + m[2] * p.y + m[4]) / pixels,
            y: (m[1] * p.x + m[3] * p.y + m[5]) / pixels
        )
    }

    // MARK: the adjustments

    /// The adjustment's values as the core has them now.
    func readAdjust() {
        let shown = session.adjustmentShown()
        adjustShown = shown
        adjustment = shown.adjustment
    }

    /// Opens adjustment `a` on the current layer (keeping one already open).
    func startAdjustment(_ a: Adjustment) {
        guard currentTakesChanges(adjustment: a) else { return }
        _ = switchModes(.adjustment)
        closeForAdjustment()
        // Gradient Map maps by the library
        if a == .gradientMap {
            _ = gradientMap
        }
        guard session.adjustmentStart(adjustment: a) else { return }
        adjustModesOpen = false
        liquifyPopup = 0
        readAdjust()
        // cloning paints with the brush: its sliders show
        if a == .clone {
            readSliders()
        }
    }

    /// Opens the plugin's filter on the current layer. The core saves the artwork ahead of the
    /// session's first one and compiles it, which isn't for the main thread.
    func startPluginFilter(_ filter: PluginInfo) {
        guard currentTakesChanges() else { return }
        _ = switchModes(.adjustment)
        closeForAdjustment()
        let session = session
        let dir = dir
        let id = filter.id
        let plugins = PluginsModel.shared.store
        Task { @MainActor in
            let why = await Task.detached(priority: .userInitiated) {
                session.pluginFilterStart(plugins: plugins, id: id, savedIn: dir)
            }.value
            if let why {
                showNotice(why, warning: true)
            }
            adjustModesOpen = false
            liquifyPopup = 0
            readAdjust()
            refresh()
            // stopped already: no panel comes up to look for that
            if adjustment == nil, let failure = session.takeFailure() {
                showNotice(failure, warning: true)
            }
        }
    }

    /// The current filter layer's settings (`l`'s, made current, if given) in its filter's panel,
    /// as an adjustment is open (interface 17).
    func startFilterLayerSettings(_ l: LayerInfo? = nil) {
        if let l {
            selectLayer(l.id)
        }
        _ = switchModes(.adjustment)
        closeForAdjustment()
        guard session.filterLayerSettings() else { return }
        adjustModesOpen = false
        liquifyPopup = 0
        readAdjust()
        refresh()
    }

    /// Ends the adjustment: `commit` keeps it as one undo step, otherwise the layer goes back.
    func endAdjustment(commit: Bool) {
        guard adjustment != nil else { return }
        // a gradient being edited is kept as it is
        if adjustment == .gradientMap {
            gradientMap.endEdit()
        }
        adjustMenuAt = nil
        adjustModesOpen = false
        liquifyPopup = 0
        liquifyRing = nil
        let painted = adjustShown?.pencil == true
        _ = session.adjustmentEnd(commit: commit)
        if commit {
            showDone("Adjustment applied")
        }
        readAdjust()
        adjustment = nil
        if painted {
            readSliders()
        }
        refresh()
    }

    /// Keeps what the adjustment did as one undo step and starts it again from there.
    func applyAdjustment() {
        guard adjustment != nil else { return }
        session.adjustmentApply()
        showDone("Adjustment applied")
        readAdjust()
        refresh()
    }

    /// Takes back the adjustment's changes, or with none, the last one kept.
    func undoAdjustment() {
        guard adjustment != nil else { return }
        session.adjustmentUndo()
        readAdjust()
        refresh()
    }

    func previewAdjustment(_ held: Bool) {
        session.adjustmentPreview(original: held)
    }

    /// Every value back to where the adjustment started.
    func resetAdjustment() {
        guard adjustment != nil else { return }
        let painted = adjustShown?.pencil == true
        session.adjustmentReset()
        readAdjust()
        if painted, adjustShown?.pencil != true {
            readSliders()
        }
        refresh()
    }

    /// Liquify's slider `index` (size, pressure, distortion, momentum), 0..1.
    func liquifyValue(_ index: Int) -> Float {
        let values = adjustShown?.liquify ?? []
        return values.indices.contains(index) ? values[index] : 0
    }

    func chooseLiquifyKind(_ kind: LiquifyKind) {
        session.adjustmentLiquifyKind(kind: kind)
        liquifyPopup = 0
        readAdjust()
    }

    func setLiquifyValue(_ index: Int, _ value: Float) {
        session.adjustmentLiquifyValue(index: UInt32(min(max(index, 0), 3)), value: value)
        readAdjust()
    }

    func changeLiquifyAmount(_ amount: Float) {
        session.adjustmentLiquifyAmount(amount: amount)
        readAdjust()
    }

    /// The finger let go of Adjust's slider: that drag is an undo step of its own.
    func letGoLiquifyAmount() {
        session.adjustmentLiquifyAmountEnd()
        refreshFlags()
    }

    /// Shows Liquify's ring at `at` (points; none hides it), as big as its brush reaches at the
    /// zoom, while Liquify is open.
    func showLiquifyRing(_ at: CGPoint?) {
        guard let at, adjustment == .liquify else {
            if liquifyRing != nil {
                liquifyRing = nil
            }
            return
        }
        let reach = CGFloat(liquifyReach(size: liquifyValue(0)) * session.info().zoom) / pixels
        liquifyRing = LiquifyRing(at: at, radius: reach)
    }

    func resetLiquify() {
        session.adjustmentLiquifyReset()
        liquifyPopup = 0
        readAdjust()
    }

    // MARK: the side bar

    func changeSize(_ value: Float) {
        size = value
        session.setBrushSize(slider: value)
    }

    func changeOpacity(_ value: Float) {
        opacity = value
        session.setBrushOpacity(slider: value)
    }

    /// The notch `value` is on, of the size or opacity slider's (`size`), if any.
    func notchAt(size: Bool, value: Float) -> Float? {
        session.sliderNotchAt(size: size, value: value)
    }

    /// Whether the slider's panel offers to save its value: not when it is on a notch or the
    /// slider is full.
    func canSaveNotch(size: Bool) -> Bool {
        session.canSaveSliderNotch(size: size)
    }

    /// The slider panel's button: saves the value as a notch, or takes away the notch it is on.
    func toggleNotch(size: Bool) {
        session.toggleSliderNotch(size: size)
        readNotches()
        keepBrushLibrary()
    }

    /// The brush's diameter on the screen now, in pixels.
    func brushScreenDiameter() -> Float {
        let info = session.info()
        return info.brushDiameter * info.zoom
    }

    /// The brush's own shape as loops across its diameter (none: the round tip's circle).
    func brushOutline() -> [[Float]] {
        session.brushOutline()
    }

    /// The canvas's touches changed the brush's size or opacity: the sliders show it.
    func brushTouched() {
        readSliders()
    }

    /// A Pencil gesture chose another tool (the eraser and back): the top bar lights it, and the
    /// sliders and brush are its own.
    func toolTouched() {
        let now = session.info().tool
        guard now != tool else { return }
        feedback()
        tool = now
        readSliders()
        currentBrush = session.currentBrush()
    }

    func readSliders() {
        let info = session.info()
        size = info.size
        opacity = info.opacity
        readNotches()
    }

    private func readNotches() {
        sizeNotches = session.sliderNotches(size: true)
        opacityNotches = session.sliderNotches(size: false)
    }

    /// Keeps the library as it is now, with the brushes in use, in its folder, off the main
    /// thread.
    private func keepBrushLibrary() {
        let session = session
        let dir = Self.brushesDir
        Self.libraryWrites.async { [weak self] in
            let kept = session.keepBrushes(dir: dir)
            DispatchQueue.main.async { self?.libraryKept(kept) }
        }
    }

    /// □ pressed: held, it changes what a canvas touch does.
    func modifyPressed() {
        modifyHeld = true
        modifyUsed = false
        modifyDownAt = Date()
        _ = session.setModifyHeld(held: true)
    }

    /// □ let go: a short press nothing used is a tap (`cancelled` when the finger slid off).
    func modifyReleased(cancelled: Bool) {
        modifyHeld = false
        // a touch the canvas's touches took meanwhile used it too
        if session.setModifyHeld(held: false) {
            modifyUsed = true
        }
        if !cancelled, !modifyUsed, Date().timeIntervalSince(modifyDownAt) < Self.modifyTapSeconds {
            // Tap □ as it is set at first: the eyedropper
            pickNext.toggle()
        }
    }

    // MARK: undo and redo

    func undo() {
        feedback()
        // a finished text's step goes back to editing that text first, as a step of its own
        if text.info == nil, !transforming, let id = session.textUndoLayer(), text.resume(id) {
            return
        }
        // editing text, a change to its box's width goes back a step at a time, still editing
        if text.info != nil, text.stepBox(undo: true) {
            return
        }
        // undoing while editing text otherwise undoes the whole edit
        if text.info != nil {
            text.drop()
        }
        if transforming {
            transform.apply(.undo)
            return
        }
        let could = canUndo
        // recoloring, the core takes the fill under the reticle back first (after the fills queued)
        let name = recoloring ? recolor.afterFills { session.undo() } : session.undo()
        if recoloring {
            recolor.readPoint()
        }
        if could || name != nil {
            // (as the core words it, unless a plugin hides undo's notices)
            if let said = session.stepNotice(undo: true, name: name) {
                showNotice(said)
            }
        }
        // a freehand selection being drawn: the core took its last stretch or point back; a kept
        // selection deleted comes back
        if selecting {
            selection.freehandChanged()
            selection.followSaved()
        }
        // a model's tile chosen before comes back, with its channel's colour
        scene.followStep()
        // cloning, the core put the source back where it was before the stroke
        if adjustment != nil {
            readAdjust()
        }
        refresh()
    }

    func redo() {
        feedback()
        if transforming {
            return
        }
        if text.info != nil, text.stepBox(undo: false) {
            return
        }
        // text being edited is kept first
        let editing = text.info != nil
        text.drop()
        // a text edit redone is edited again
        let textLayer = editing ? nil : session.textRedoLayer()
        defer {
            if let textLayer {
                _ = text.resume(textLayer)
            }
        }
        let could = canRedo
        // recoloring, the core steps the open fill aside and makes it again over what comes back
        let name = recoloring ? recolor.afterFills { session.redo() } : session.redo()
        if could {
            if let said = session.stepNotice(undo: false, name: name) {
                showNotice(said)
            }
        }
        if selecting {
            selection.freehandChanged()
            selection.followSaved()
        }
        scene.followStep()
        if adjustment != nil {
            readAdjust()
        }
        refresh()
    }

    /// Reads again what the core may have changed (a stroke, an undo).
    /// The layers' rows read again (a plugin turned on or off may label them).
    func readLayers() {
        layers = session.layers()
    }

    func refresh() {
        reference.refresh()
        timeLapse.record()
        animationAssist.refresh()
        refreshFlags()
        // undo and redo step through a snapped shape: its handles where they now are, and past its
        // drags it gives way to the stroke as drawn and ends
        if quickShape != nil {
            quickShape = session.quickshapeInfo()
            if quickShape == nil {
                quickShapeEditing = false
            }
        }
        layers = session.layers()
        followMaskColour()
        background = session.background()
        // the strokes a selection takes on a plugin's layer may have moved, or be others now
        if selecting {
            selection.refreshTaken()
        }
        // undoing may put the canvas back in another profile
        refreshCanvasSpace()
        if layersShown {
            refreshThumbnails()
        }
    }

    // MARK: Actions

    /// Keeps `copy` to paste, and puts it on the system's clipboard in place of what that held: a
    /// PNG other apps paste, its transparency kept, in the colour profile its colours are in. Made
    /// off the main thread, as a big canvas takes a moment.
    private func keepCopy(_ copy: ThumbnailImage) {
        clipboard = copy
        canPaste = true
        clipboardCount = UIPasteboard.general.changeCount
        clipTurn += 1
        let turn = clipTurn
        let profile = session.copyProfile()
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let file = FileManager.default.temporaryDirectory.appendingPathComponent("copy-\(UUID().uuidString).png")
            var png: Data?
            if writeCopyPng(image: copy, icc: profile, path: file.path) {
                png = try? Data(contentsOf: file)
            }
            try? FileManager.default.removeItem(at: file)
            DispatchQueue.main.async {
                guard let self, let png, turn == self.clipTurn else { return }
                UIPasteboard.general.setItems([[UTType.png.identifier: png]])
                self.clipboardOwnCount = UIPasteboard.general.changeCount
            }
        }
    }

    /// Looks again whether there is anything to paste: a copy made here, or a picture on the
    /// system's clipboard, told by the kinds it holds (nothing is read from it, so the system
    /// doesn't ask the user).
    func lookAtSystemClipboard() {
        canPaste = clipboard != nil || UIPasteboard.general.hasImages
    }

    /// The system's clipboard holds a picture copied after the last copy here (another app's, or
    /// one copied here in another artwork).
    private var systemPictureNewer: Bool {
        let board = UIPasteboard.general
        guard board.hasImages else { return false }
        return clipboard == nil || (board.changeCount != clipboardCount && board.changeCount != clipboardOwnCount)
    }

    /// What was last cut or copied here as a source image (only where it is painted, cut to that),
    /// unless another app's picture went on the system's clipboard since; none if nothing was.
    func copySource() -> Data? {
        guard let clipboard, !systemPictureNewer else { return nil }
        let made = sourceFromCopy(image: clipboard)
        return made.isEmpty ? nil : made
    }

    /// The picture on the system's clipboard as a file's bytes (its own kind first, which keeps
    /// its transparency); none if it can't be read.
    private func systemPictureBytes() -> Data? {
        let board = UIPasteboard.general
        for kind in [UTType.png, .heic, .tiff, .gif, .webP, .jpeg] where board.contains(pasteboardTypes: [kind.identifier]) {
            if let bytes = board.data(forPasteboardType: kind.identifier) {
                return bytes
            }
        }
        return board.image?.pngData()
    }

    /// The current layer within the selection, cut; none if nothing was.
    private func layerCut() -> ThumbnailImage? {
        guard currentTakesChanges(cut: true) else {
            closePanels()
            return nil
        }
        let cut = session.cutLayer()
        closePanels()
        refresh()
        if cut != nil {
            showDone("Layer cut")
        }
        return cut
    }

    /// The current layer within the selection, copied; none if nothing was.
    private func layerCopied() -> ThumbnailImage? {
        guard currentTakesChanges(copy: true) else {
            closePanels()
            return nil
        }
        let copied = session.copyLayer()
        closePanels()
        if copied != nil {
            showDone("Layer copied")
        }
        return copied
    }

    func cutLayer() {
        if let cut = layerCut() {
            keepCopy(cut)
        }
    }

    func copyLayer() {
        if let copied = layerCopied() {
            keepCopy(copied)
        }
    }

    func copyLayerContents(_ l: LayerInfo) {
        if let copied = session.copyLayerContents(id: l.id) {
            keepCopy(copied)
        }
    }

    func copyCanvas() {
        closePanels()
        let session = session
        // off the main thread: the picture waits for the canvas to finish any remaking first
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let copied = session.copyCanvas()
            DispatchQueue.main.async {
                guard let self, let copied else { return }
                self.keepCopy(copied)
                self.showDone("Canvas copied")
            }
        }
    }

    /// What was cut or copied last, here or in another app, on a new layer ready to transform; a
    /// private one is left out of the gallery's thumbnail. Another app's picture comes in as an
    /// inserted one does.
    func paste(isPrivate: Bool = false) {
        // a picture copied after the last copy here goes first (only then is the clipboard read)
        if systemPictureNewer {
            pasteSystemPicture(isPrivate: isPrivate)
            return
        }
        guard let image = clipboard else { return }
        paste(image, isPrivate: isPrivate)
    }

    /// The system clipboard's picture, pasted: into the current mask if a plugin says so, else as
    /// an inserted picture.
    private func pasteSystemPicture(isPrivate: Bool) {
        closePanels()
        guard let bytes = systemPictureBytes() else {
            showNotice("This picture can't be opened.", warning: true)
            return
        }
        // a mask that takes what is pasted has no use for a copy of the picture (on a model it is
        // placed on the surface)
        if !isPrivate, !scene.shown, session.pastesIntoMask(),
           let image = GalleryModel.decode(bytes, p3: CanvasSpace.shared.p3)?.image {
            let session = session
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                let pasted = session.pastePictureIntoMask(image: image)
                DispatchQueue.main.async {
                    guard let self else { return }
                    if pasted {
                        self.refresh()
                    } else {
                        self.insertPicture(bytes, name: nil, isPrivate: isPrivate)
                    }
                }
            }
            return
        }
        insertPicture(bytes, name: nil, isPrivate: isPrivate)
    }

    /// A copy (`image`) on a new layer, ready to move (Transform on) as a picture brought in is; a
    /// private one is left out of the gallery's thumbnail. A copy of what is selected put back at
    /// once (`fromSelection`: Cut & Paste, Duplicate) is named for it and just placed.
    private func paste(_ image: ThumbnailImage, isPrivate: Bool, fromSelection: Bool = false) {
        // on a model it is placed on the surface, not in the texture
        if scene.shown {
            scene.beginPicture(image, straight: false)
            return
        }
        // through a plugin it takes a moment on a big canvas: the screen doesn't wait for it
        if !isPrivate, session.pastesIntoMask() {
            closePanels()
            let session = session
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                let pasted = session.paste(image: image)
                DispatchQueue.main.async {
                    if pasted == nil {
                        self?.noRoomForLayers()
                    }
                    self?.refresh()
                }
            }
            return
        }
        // a move under way is kept first: the new layer is what moves next
        if !fromSelection, transforming {
            endTransform(commit: true)
        }
        let pasted = fromSelection ? session.pasteFromSelection(image: image)
            : isPrivate ? session.pastePrivate(image: image) : session.paste(image: image)
        if pasted == nil {
            noRoomForLayers()
        }
        closePanels()
        refresh()
        if pasted != nil, !fromSelection {
            toggleTransform()
        }
    }

    /// Cut & Paste: what is selected (or the layer) cut out and put back as a new layer; what is
    /// on the clipboard stays there.
    func cutAndPaste() {
        if let cut = layerCut() {
            paste(cut, isPrivate: false, fromSelection: true)
        }
    }

    /// Duplicate: the selection copied to a new layer (what is on the clipboard stays there), or
    /// without one the current layer.
    func duplicateCurrent() {
        if session.hasSelection() {
            if let copied = layerCopied() {
                paste(copied, isPrivate: false, fromSelection: true)
            }
        } else if let l = layers.first(where: { $0.current }) {
            duplicate(l)
        }
    }

    func flipCanvas(horizontal: Bool) {
        session.flipCanvas(horizontal: horizontal)
        refresh()
    }

    func setGuideOn(_ on: Bool) {
        guide.setOn(on)
    }

    // MARK: the layers

    /// The side the layers' thumbnails are read at, in pixels.
    static let thumbSide: UInt32 = 192

    /// Reads the background alone: a picker moving changes nothing else.
    func readBackground() {
        background = session.background()
    }

    /// The palettes as the store has them now.
    func setPalettes(_ list: [PaletteInfo], defaultPalette: Int) {
        palettes = list
        self.defaultPalette = defaultPalette
    }

    func addLayer() {
        if session.addLayer() == 0 {
            noRoomForLayers()
        }
        refresh()
    }

    /// Says how many layers this canvas holds, there being no room for another.
    /// Says the canvas holds no more layers, and how many it holds.
    func noRoomSaid() -> String {
        let info = session.info()
        return "This canvas holds at most \(layersFor(width: max(info.width, 1), height: max(info.height, 1))) layers."
    }

    func noRoomForLayers() {
        let info = session.info()
        showNotice("This canvas holds at most \(layersFor(width: max(info.width, 1), height: max(info.height, 1))) layers.", warning: true)
    }

    func selectLayer(_ id: UInt64) {
        _ = session.selectLayer(id: id)
        refresh()
    }

    /// `l`'s box tapped: it shows or hides, saying so in the notice band as measured ("Hide
    /// layer"), or, with a layer shown alone, every layer shows again (the core decides and words it).
    func toggleVisible(_ l: LayerInfo) {
        if let said = session.tapVisibility(id: l.id) {
            showDone(said)
        }
        refresh()
    }

    func toggleBackground() {
        _ = session.setBackgroundVisible(visible: !background.visible)
        refresh()
    }

    /// Opens or closes a group's rows.
    func toggleCollapsed(_ l: LayerInfo) {
        _ = session.setGroupCollapsed(id: l.id, collapsed: !l.collapsed)
        refresh()
    }

    /// Whether a closed group hides `l`'s row.
    func hidden(_ l: LayerInfo) -> Bool {
        let byId = Dictionary(layers.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        // from a mask, its layer's place
        var at = l.kind == .mask ? byId[l.parent ?? 0]?.parent : l.parent
        for _ in 0 ..< layers.count {
            guard let id = at, let group = byId[id] else { return false }
            if group.kind == .group, group.collapsed {
                return true
            }
            at = group.parent
        }
        return false
    }

    /// Whether `l` has a mask (the row under it is its mask).
    func hasMask(_ l: LayerInfo) -> Bool {
        layers.contains { $0.kind == .mask && $0.parent == l.id }
    }

    /// Reads again the thumbnails of the layers whose pixels changed since theirs was read (or have
    /// none), off the main thread.
    func refreshThumbnails() {
        let session = session
        let known = thumbnailVersions
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            var read: [(UInt64, UInt64, UIImage)] = []
            for v in session.layerVersions() where known[v.id] != v.version {
                if let t = session.layerThumbnail(id: v.id, maxSide: Self.thumbSide), let image = Self.image(t) {
                    read.append((v.id, v.version, image))
                }
            }
            guard !read.isEmpty else { return }
            DispatchQueue.main.async {
                for (id, version, image) in read {
                    self?.thumbnails[id] = image
                    self?.thumbnailVersions[id] = version
                }
            }
        }
    }

    private func refreshFlags() {
        let info = session.info()
        canUndo = info.canUndo
        canRedo = info.canRedo
    }

    // MARK: the colour

    /// The colour as 0xRRGGBB.
    func colorRgb() -> UInt32 {
        Self.rgb(hue: hue, saturation: saturation, brightness: brightness)
    }

    func setColor(hue h: Float, saturation s: Float, brightness v: Float) {
        hue = min(max(h, 0), 1)
        saturation = min(max(s, 0), 1)
        brightness = min(max(v, 0), 1)
        applyColor()
    }

    func setRgb(_ rgb: UInt32) {
        let channel = { (shift: UInt32) in Float((rgb >> shift) & 0xFF) / 255 }
        let (h, s, v) = Self.hsv(channel(16), channel(8), channel(0))
        // a grey keeps the hue it had, so the hue slider does not jump
        hue = s > 0 ? h : hue
        saturation = s
        brightness = v
        applyColor()
    }

    /// The current and second colours trade places.
    func swapColors() {
        let current = colorRgb()
        setRgb(secondaryRgb)
        secondaryRgb = current
        pushSecondary()
        let c = secondaryRgb
        Self.keptColours.keepSecond(second: [16, 8, 0].map { Float((c >> UInt32($0)) & 0xFF) / 255 })
    }

    private func pushSecondary() {
        let c = secondaryRgb
        let channel = { (shift: UInt32) in Float((c >> shift) & 0xFF) / 255 }
        session.setSecondaryColor(r: channel(16), g: channel(8), b: channel(0))
    }

    /// The second colour (0xRRGGBB) from the red, green and blue (0..1) the core keeps it as; white
    /// for anything that isn't three numbers.
    static func rgb(ofKept kept: [Float]) -> UInt32 {
        guard kept.count == 3, kept.allSatisfy({ $0.isFinite }) else { return 0xFFFFFF }
        return kept.reduce(UInt32(0)) { ($0 << 8) | UInt32((min(max($1, 0), 1) * 255).rounded()) }
    }

    private func applyColor() {
        let c = colorRgb()
        let channel = { (shift: UInt32) in Float((c >> shift) & 0xFF) / 255 }
        session.setColor(r: channel(16), g: channel(8), b: channel(0))
        // editing text, the letters chosen take it (and what is typed next): drawn again
        text.colourChosen()
        if colorNames {
            nameColourSoon()
        }
        // recoloring, the area under the reticle takes the new colour
        if recoloring {
            recolor.changeColour(r: channel(16), g: channel(8), b: channel(0))
        }
        keepColour()
    }

    /// Keeps the brush colour and the masks' for the next start (the core writes them soon, off
    /// this thread).
    private func keepColour() {
        let now = [hue, saturation, brightness]
        Self.keptColours.keep(brush: onMask ? otherColour : now, mask: onMask ? now : otherColour)
    }

    /// A mask became current, or stopped being: the colour trades places with the other kind's, as
    /// masks paint with a colour of their own.
    private func followMaskColour() {
        let mask = layers.first { $0.current }?.kind == .mask
        guard mask != onMask else { return }
        onMask = mask
        let now = [hue, saturation, brightness]
        let next = otherColour
        otherColour = now
        setColor(hue: next[0], saturation: next[1], brightness: next[2])
    }

    /// The colour button held: back to the colour painted with before this one, if there was one.
    func previousColor() {
        guard let before = Self.colourHistory.previous(current: colorRgb()) else { return }
        setRgb(before)
        showDone("Previous colour")
    }

    func clearHistory() {
        Self.colourHistory.clear()
        history = []
    }

    /// Hue (0..1), saturation and brightness to 0xRRGGBB, each channel rounded.
    static func rgb(hue: Float, saturation s: Float, brightness v: Float) -> UInt32 {
        let h = (hue * 6).truncatingRemainder(dividingBy: 6)
        let sector = Int(h)
        let f = h - Float(sector)
        let p = v * (1 - s)
        let q = v * (1 - s * f)
        let t = v * (1 - s * (1 - f))
        let (r, g, b): (Float, Float, Float)
        switch sector {
        case 0: (r, g, b) = (v, t, p)
        case 1: (r, g, b) = (q, v, p)
        case 2: (r, g, b) = (p, v, t)
        case 3: (r, g, b) = (p, q, v)
        case 4: (r, g, b) = (t, p, v)
        default: (r, g, b) = (v, p, q)
        }
        let byte = { (x: Float) in UInt32(min(max((x * 255).rounded(), 0), 255)) }
        return byte(r) << 16 | byte(g) << 8 | byte(b)
    }

    /// Red, green and blue (0..1) to hue (0..1), saturation and brightness.
    static func hsv(_ r: Float, _ g: Float, _ b: Float) -> (Float, Float, Float) {
        let most = max(r, g, b)
        let least = min(r, g, b)
        let range = most - least
        var h: Float = 0
        if range > 0 {
            if most == r {
                h = ((g - b) / range).truncatingRemainder(dividingBy: 6)
            } else if most == g {
                h = (b - r) / range + 2
            } else {
                h = (r - g) / range + 4
            }
            h /= 6
            if h < 0 {
                h += 1
            }
        }
        return (h, most > 0 ? range / most : 0, most)
    }

    // MARK: the canvas's touches

    /// A touch is coming down on an idle canvas: the touches take the settings as they are now.
    func prepareTouches() {
        // a slider's panel goes with a touch off it and the side bar; the touch goes on to do what
        // it does here (a stroke is drawn)
        sliderPanel = nil
        session.setTouchSettings(settings: Gestures.shared.touchSettings())
        // the companion's Zoom or Move: a lone press zooms or moves the canvas
        session.setTouchCompanion(mode: companionMode)
        // Continue filling: each touch fills where it lands; slid, it changes the threshold
        session.setTouchFilling(fill: drop.touchFill())
        // the selection tool's touch selects as the tool is set
        session.setTouchSelecting(how: selection.touch())
        if selecting {
            selection.setPopup(.none)
        }
        // a transform's touch takes the node it lands on (the warp's inner points with the advanced mesh)
        session.setTouchTransforming(transforming: transforming ? TransformTouch(advancedMesh: transform.advancedMesh) : nil)
        // the guide editor's touch drags a handle; fingers only move the view
        session.setTouchGuideEditing(editing: guide.editing)
        // Crop and Resize's touch drags its frame; fingers move the canvas with it
        session.setTouchCropping(cropping: crop.shown != nil)
        // a touch on the canvas closes an adjustment's menu and liquify's popups
        closedAdjustMenu = adjustMenuAt != nil
        if adjustment != nil {
            adjustMenuAt = nil
            adjustModesOpen = false
            liquifyPopup = 0
        }
    }

    /// A stroke finished: its layer's thumbnail and the undo state changed.
    func strokeEnded() {
        // a snapped shape the Pencil moved: its handles where it now is
        if quickShape != nil {
            quickShape = session.quickshapeInfo() ?? quickShape
        }
        // a stroke on a locked or hidden layer, or a group, drew nothing: say why (text layers ask
        // to rasterize)
        if !adjusting, layers.first(where: { $0.current })?.text != true {
            _ = currentTakesChanges(paint: true)
        }
        refreshFlags()
        reference.refresh()
        timeLapse.record()
        // the stroke's colour went into the history
        history = Self.colourHistory.colours()
        if layersShown {
            refreshThumbnails()
        }
    }

    /// Fits the canvas to the window again; what is over it follows the view as it settles.
    func settleToFit() {
        session.settleToFit()
        followView()
    }

    /// One canvas pixel to a screen pixel; what is over it follows the view as it settles.
    func settleToActualSize() {
        session.settleToActualSize()
        followView()
    }

    func followView() {
        settling?.invalidate()
        let session = session
        let until = Date().addingTimeInterval(Double(session.viewSettleSeconds()) + 0.05)
        settling = Timer.scheduledTimer(withTimeInterval: 1.0 / 60, repeats: true) { [weak self] timer in
            self?.refreshView()
            if Date() >= until || !session.viewMoving() {
                timer.invalidate()
                self?.refreshView()
            }
        }
    }

    /// The view moved: what is drawn over the canvas follows.
    func refreshView() {
        viewMatrix = session.viewMatrix()
        // the guide's lines follow the canvas
        if guide.info.on || guide.editing {
            guide.read()
        }
        // the perspective and clone pucks follow the canvas
        if adjustment == .perspectiveBlur || adjustment == .clone {
            readAdjust()
        }
        // the shape's handles follow the canvas
        if quickShape != nil {
            quickShape = session.quickshapeInfo()
        }
        // and the crop's frame, what it darkens and what it shows past the canvas
        if crop.shown != nil {
            crop.read()
        }
    }

    /// The interface hidden or shown again (not while transforming).
    func toggleBars() {
        guard switchModes(.bars) else { return }
        barsHidden.toggle()
        autoHidBars = false
        if barsHidden {
            panel = .none
        }
    }

    /// Automatic Full Screen hid the bars (they come back after its delay; hidden by hand they
    /// stay), when a stroke was last laid, and the look once the delay has gone.
    @ObservationIgnored private var autoHidBars = false
    @ObservationIgnored private var lastLaid = Date.distantPast
    @ObservationIgnored private var autoBarsBack: DispatchWorkItem?

    /// Automatic Full Screen, after each touch: while a stroke is laid the bars step aside if they
    /// cover any of the canvas; once none has been laid for the delay set they come back (the
    /// shared core decides: `autoBarsStep`).
    func followAutoBars() {
        if !barsHidden {
            autoHidBars = false
        }
        let gestures = Gestures.shared
        let on = gestures.isOn(.fullScreen, "AUTO")
        guard on || autoHidBars else { return }
        let painting = session.layingStroke()
        let now = Date()
        if painting {
            lastLaid = now
        }
        let delay = Double(gestures.delay(.fullScreen))
        let shown = !barsHidden
        let cover = painting && shown && barsOverCanvas()
        let step = autoBarsStep(
            on: on, painting: painting, shown: shown, hidThem: autoHidBars, cover: cover,
            idle: now.timeIntervalSince(lastLaid), delay: delay
        )
        switch step {
        case .hide:
            barsHidden = true
            autoHidBars = true
        case .show:
            barsHidden = false
            autoHidBars = false
        case .stay:
            break
        }
        // let go: looked at again once the delay has gone
        autoBarsBack?.cancel()
        if autoHidBars, !painting {
            let back = DispatchWorkItem { [weak self] in self?.followAutoBars() }
            autoBarsBack = back
            DispatchQueue.main.asyncAfter(deadline: .now() + max(delay, 0) + 0.001, execute: back)
        }
    }

    /// Whether the top bar or the side bar covers any of the canvas on the window.
    private func barsOverCanvas() -> Bool {
        let info = session.info()
        let (w, h) = (CGFloat(info.width), CGFloat(info.height))
        let corners = [CGPoint(x: 0, y: 0), CGPoint(x: w, y: 0), CGPoint(x: 0, y: h), CGPoint(x: w, y: h)].map(canvasToWindow)
        let xs = corners.map(\.x)
        let ys = corners.map(\.y)
        let canvas = [xs.min() ?? 0, ys.min() ?? 0, xs.max() ?? 0, ys.max() ?? 0].map { Float($0) }
        // the side bar down its edge, where it is laid out
        let points = max(pixels, 0.001)
        let windowWidth = screenCentre.x * 2 / points
        let fit = sideBarPlace(height: screenCentre.y * 2 / points)
        let left = AppSettings.shared.rightHanded ? windowWidth - Pc.sideBarShown : 0
        let tall = Pc.sideBarHeight * Look.shared.scale(.sideBar)
        let side = [left, CGFloat(fit.top), left + Pc.sideBarShown, CGFloat(fit.top) + tall].map { Float($0) }
        return barsCoverCanvas(canvas: canvas, top: Float(Pc.barShown), side: side)
    }

    func clearCurrentLayer() {
        refresh()
        guard let l = layers.first(where: { $0.current }), currentTakesChanges() else { return }
        _ = session.selectLayer(id: l.id)
        session.clearLayer()
        refresh()
        showDone("Layer cleared")
    }

    /// Layer Select held at window point (`x`, `y`): the layer drawn there becomes current; more
    /// than one there, a list offers the rest.
    func layerSelect(x: Float, y: Float) {
        // on a model, the mesh there is picked
        if scene.shown {
            scene.pickAt(x: x, y: y)
            return
        }
        let ids = session.layersAt(x: x, y: y)
        guard let first = ids.first else {
            showNotice("Nothing is drawn there.")
            return
        }
        selectLayer(first)
        let at = CGPoint(x: CGFloat(x) / pixels, y: CGFloat(y) / pixels)
        layerChoice = ids.count > 1 ? LayerChoiceAt(at: at, ids: ids) : nil
    }

    /// Whether the current layer takes a change (a stroke, a transform, an adjustment, clearing,
    /// cutting); if not (locked, hidden, or an empty group), a dialog says why. What was tried is
    /// not done afterwards. With `paint` (a stroke or a fill) a group current says so too; an
    /// adjustment or a `copy` (or a cut, `cut`) takes one layer, so a group current or several
    /// layers chosen say so.
    func currentTakesChanges(paint: Bool = false, adjustment: Adjustment? = nil, copy: Bool = false, cut: Bool = false) -> Bool {
        // the shared core decides
        let asked: Blocked? = if paint {
            session.whyUnpainted()
        } else if let adjustment {
            session.whyNotAdjusted(adjustment: adjustment)
        } else if copy || cut {
            session.whyNotCopied(cut: cut)
        } else {
            session.whyBlocked()
        }
        guard let current = layers.first(where: { $0.current }), let why = asked else { return true }
        // Liquify's alert is about the layer chosen whose alpha is locked
        let l = why == .alphaLocked ? session.alphaLockedChosen().flatMap { id in layers.first { $0.id == id } } ?? current : current
        blocked = BlockedLayer(why: why, layer: l, by: session.hiddenBy())
        return false
    }

    /// The dialog's answer: unlock or show the layer (`fix`), open Layers (`openLayers`), or neither.
    func answerBlocked(fix: Bool, openLayers: Bool) {
        guard let b = blocked else { return }
        blocked = nil
        if fix {
            switch b.why {
            case .locked:
                toggleLocked(b.layer)
            case .hidden, .groupHidden:
                // its own box ticked (what else hides it stays)
                if let said = session.showLayer(id: b.layer.id) {
                    showDone(said)
                }
                refresh()
            case .emptyGroup, .group, .several:
                break
            case .meshHidden, .meshLocked:
                session.freeMeantMeshes()
                scene.readMeshes()
            case .alphaLocked:
                if b.layer.alphaLock {
                    toggleAlphaLock(b.layer)
                }
            }
        }
        if openLayers {
            panel = .layers
            refreshThumbnails()
        }
    }

    func toggleLocked(_ l: LayerInfo) {
        let on = !l.locked
        let said = session.lockSaid(id: l.id, on: on)
        if session.setLayerLocked(id: l.id, on: on) {
            showDone(said)
        }
        refresh()
    }

    func rasterizeCurrent() {
        askRasterize = false
        if let l = layers.first(where: { $0.current }) {
            _ = session.rasterizeLayer(id: l.id)
            refresh()
        }
    }

    /// The text layer a stroke landed on edited instead of rasterized.
    func editCurrentText() {
        askRasterize = false
        if let l = layers.first(where: { $0.current }) {
            text.edit(l)
        }
    }

    // MARK: the eyedropper

    /// How wide a window of the screen the eyedropper reads, in pixels (odd, so a pixel is in the
    /// middle).
    var pickSide: UInt32 {
        UInt32(54 * pixels) | 1
    }

    /// Moves the eyedropper to window point (`x`, `y`) and reads what is shown there, off the main
    /// thread; points that arrive meanwhile replace each other.
    func pick(x: Float, y: Float) {
        pendingPick = (x, y)
        // its loupe on the Pencil's tip, or clear above a finger, as the touches say it was opened
        if picking == nil {
            picking = PickState(x: x, y: y, image: nil, rgb: nil, lift: session.pickLoupeLift())
        }
        if !pickRunning {
            pickRunning = true
            readPick()
        }
    }

    private func readPick() {
        guard let (x, y) = pendingPick else {
            pickRunning = false
            if pickEnding {
                endPick()
            }
            return
        }
        pendingPick = nil
        let session = session
        let side = pickSide
        DispatchQueue.global(qos: .userInteractive).async { [weak self] in
            let seen = session.pick(x: x, y: y, side: side)
            let image = seen.flatMap { Self.opaqueImage(ThumbnailImage(width: $0.side, height: $0.side, rgba: $0.pixels)) }
            DispatchQueue.main.async {
                guard let self else { return }
                if let now = self.picking {
                    self.picking = PickState(x: x, y: y, image: image ?? now.image, rgb: seen?.rgb ?? now.rgb, lift: now.lift)
                }
                self.readPick()
            }
        }
    }

    /// The eyedropper over the reference window's picture, the finger at `at` on the screen: what
    /// it sees there, already read.
    func pickFromReference(_ image: UIImage?, rgb: UInt32?, at: CGPoint, pen: Bool) {
        // on the Pencil's tip, as on the canvas; clear above a finger
        picking = PickState(
            x: Float(at.x * pixels), y: Float(at.y * pixels), image: image, rgb: rgb, fromReference: true,
            lift: pen ? 0 : fingerLoupeLift
        )
    }

    /// The eyedropper lets go: its colour becomes the current one (a quick tap ends before the
    /// colour under it has been read: it is taken once it has).
    func finishPick() {
        pickNext = false
        if pickRunning {
            pickEnding = true
        } else {
            endPick()
        }
    }

    private func endPick() {
        pickEnding = false
        pendingPick = nil
        if let rgb = picking?.rgb {
            setRgb(rgb)
        }
        picking = nil
    }

    func cancelPick() {
        pickEnding = false
        pendingPick = nil
        picking = nil
    }

    // MARK: QuickShape

    /// What a stroke snapped to, for the band under the top bar.
    private func snappedTo(_ kind: QuickShapeKind) -> String {
        let shape: String
        switch kind {
        case .line: shape = "a line"
        case .polyline: shape = "a polyline"
        case .arc: shape = "an arc"
        case .ellipse: shape = "an ellipse"
        case .circle: shape = "a circle"
        case .triangle: shape = "a triangle"
        case .equilateralTriangle: shape = "an equilateral triangle"
        case .quadrilateral: shape = "a quadrilateral"
        case .rectangle: shape = "a rectangle"
        case .square: shape = "a square"
        case .curve: shape = "a curve"
        }
        return "Snapped to \(shape)"
    }

    /// The stroke held still snapped to a shape (the canvas's touches did it).
    func quickShapeSnapped() {
        guard let info = session.quickshapeInfo() else { return }
        quickShape = info
        quickShapeEditing = false
        showDone(snappedTo(info.kind))
    }

    /// The snapped shape changed (dragged, or a finger down while it is held).
    func quickShapeChanged() {
        quickShape = session.quickshapeInfo() ?? quickShape
    }

    /// The snapped shape was let go of as it is (the canvas's touches did it).
    func quickShapeEnded() {
        quickShape = nil
        quickShapeEditing = false
        refreshFlags()
    }

    /// The last stroke snaps to the shape it looks like, if nothing has been done since.
    func quickShapeLast() {
        guard let info = session.quickshapeLast() else { return }
        quickShape = info
        quickShapeEditing = false
        showDone(snappedTo(info.kind))
        refreshFlags()
    }

    func chooseQuickShape(_ kind: QuickShapeKind) {
        quickShape = session.quickshapeChoose(kind: kind) ?? quickShape
    }

    /// Keeps the snapped shape as drawn.
    func endQuickShape() {
        guard quickShape != nil else { return }
        session.quickshapeDone()
        quickShape = nil
        quickShapeEditing = false
        refreshFlags()
    }

    /// The light interface: the panels and bars, and the surround and its grid.
    func changeLightInterface(_ on: Bool) {
        AppSettings.shared.lightInterface = on
        session.setLightInterface(on: on)
    }

    // MARK: pressure and smoothing

    /// The app's smoothing and pressure, for every stroke.
    func applyInput() {
        let s = AppSettings.shared
        session.setInputSettings(
            stabilization: s.inputStabilization,
            motionFiltering: s.inputMotionFiltering,
            motionExpression: s.inputMotionExpression,
            pressureSmoothing: s.inputPressureSmoothing,
            tipAttached: s.inputTipAttached,
            curve: s.inputCurve
        )
    }

    // MARK: keeping the artwork

    /// Watches for a failed autosave, told once until a save succeeds again, and for what stops away
    /// from any touch: a plugin or a smudge the GPU had no memory for, or its device lost. A plugin's
    /// card says so too, once its page reads the list again.
    private func watchSaves() {
        // (the session reached through the model, never held: a repeating timer stays until it is
        // stopped, and with the session in it the artwork's memory would stay with it)
        saveWatch = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] timer in
            guard let session = self?.session else {
                timer.invalidate()
                return
            }
            // off the main thread: a big artwork's first frame holds the session a while
            DispatchQueue.global(qos: .utility).async {
                let reason = session.takeSaveFailure()
                // opened again from its folder after the graphics stopped (counted)
                let reopened = session.reopenedAfterLoss()
                let failure = session.takeFailure()
                guard reason != nil || failure != nil || reopened > 0 else { return }
                DispatchQueue.main.async {
                    if let self, reopened != self.reopenedSeen {
                        self.reopenedAgain(reopened)
                    }
                    if let reason {
                        self?.saveFailed(reason)
                    }
                    if let failure {
                        self?.showNotice(failure, warning: true)
                        PluginsModel.shared.read()
                    }
                }
            }
        }
    }

    /// How many times the artwork was opened again after the graphics stopped, as last read.
    @ObservationIgnored private var reopenedSeen: UInt64 = 0

    /// The artwork was opened again from its folder after the graphics stopped (`count` times): its
    /// layers, their thumbnails and the undo buttons read again.
    private func reopenedAgain(_ count: UInt64) {
        reopenedSeen = count
        thumbnails.removeAll()
        thumbnailVersions.removeAll()
        refresh()
        refreshView()
        refreshThumbnails()
    }

    /// A save failed, for `reason`: said the first time since one last succeeded (the storage full
    /// once, by whichever meets it first, a save or the time-lapse).
    func saveFailed(_ reason: String) {
        if !saveFailing {
            saveFailing = true
            if let said = saveFailureToTell(reason: reason) {
                showNotice(said, warning: true)
            }
        }
    }

    /// A save went through: the next failure is told again.
    func saveSucceeded() {
        saveFailing = false
    }

    /// Time on the artwork stops counting and goes on its record.
    func noteTime() {
        session.setTracking(on: false)
    }

    /// The app is active again: time on the artwork counts again (from when it first did, if it
    /// still is).
    func resumeTracking() {
        session.setTracking(on: true)
    }

    /// The artwork is being left: nothing goes on watching it.
    func stopWatching() {
        saveWatch?.invalidate()
        saveWatch = nil
        settling?.invalidate()
        settling = nil
    }

    // MARK: messages

    /// Shows `text` in the band under the top bar, in place of any message there; a `warning`
    /// stays longer. Of `kind`: one of something gone wrong always shows, one of something done
    /// unless a plugin hides it.
    func showNotice(_ text: String, warning: Bool = false, kind: NoticeKind = .problem) {
        guard kind == .problem || Look.shared.showsNotice(kind) else { return }
        notices += 1
        notice = Notice(text: text, id: notices, warning: warning)
    }

    /// Shows `text`, the notice of something done (copied, cleared, applied, switched on), unless a
    /// plugin hides those.
    func showDone(_ text: String, warning: Bool = false) {
        showNotice(text, warning: warning, kind: .done)
    }

    /// The message under the top bar has gone.
    func noticeGone(_ n: Notice) {
        if notice == n {
            notice = nil
        }
    }
}

/// A CMYK canvas's inks (cyan, magenta, yellow, black; 0..1) for a canvas colour, and back.
struct Inks {
    let of: (UInt32) -> [Float]
    let rgb: ([Float]) -> UInt32
}

extension CanvasModel {
    /// How the colour panel and swatches show the canvas's colours: its space, its press.
    func refreshCanvasSpace() {
        let session = session
        let name = session.profile()
        let space = CanvasSpace.shared
        if session.isCmyk() {
            space.set(p3: true) { session.proofColor(rgb: $0) }
            if inks == nil {
                inks = Inks(
                    of: { rgb in
                        let inks = session.cmykOf(rgb: rgb)
                        return inks.count == 4 ? inks : [0, 0, 0, 0]
                    },
                    rgb: { session.rgbOfCmyk(cmyk: $0) }
                )
            }
            return
        }
        let p3 = "Display P3"
        if profileIsBuiltIn(name: name) {
            space.set(p3: name == p3)
        } else {
            space.set(p3: true) { convertColor(rgb: $0, from: name, to: p3) }
        }
        if inks != nil {
            inks = nil
        }
    }
}
