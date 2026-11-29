import SwiftUI
import UIKit
import UniformTypeIdentifiers

extension View {
    /// The system's document picker for `types` while `isPresented` is asked (one file, or several
    /// with `multiple`), shown straight from UIKit over whatever shows; `onPicked` gets the files
    /// picked, nothing on Cancel. With `copies` (every import) the system copies each file into the
    /// app's temporary folder first, so what comes is the app's own to read however it is installed
    /// (signed by a sideloading tool, or run inside another app), with no access to start or stop;
    /// without (a folder kept for later) it is the place itself, reached with the access it gives.
    ///
    /// SwiftUI's `fileImporter` is not used: it opens files in place, whose access an app re-signed
    /// by a sideloading tool may not get, and one inside another's view (a plugin's control on the
    /// Plugins page, a panel's import on the canvas) may never show.
    func filePicker(
        isPresented: Binding<Bool>,
        types: [UTType],
        multiple: Bool = false,
        copies: Bool = true,
        onPicked: @escaping ([URL]) -> Void
    ) -> some View {
        onChange(of: isPresented.wrappedValue, initial: true) { _, asked in
            guard asked else { return }
            // the ask is taken at once: a picker that couldn't be shown leaves nothing stuck
            DispatchQueue.main.async { isPresented.wrappedValue = false }
            FilePicker.present(types: types, multiple: multiple, copies: copies, onPicked: onPicked)
        }
    }
}

/// Shows the system's document picker from UIKit (see `View.filePicker`).
enum FilePicker {
    /// What takes the files of the picker showing: a picker holds its delegate weakly.
    private static var showing: PickerDelegate?
    /// How many times a picker asked while something else is still being shown or put away is
    /// tried again, a short while apart.
    private static let tries = 8
    private static let retryAfter = 0.25

    static func present(types: [UTType], multiple: Bool, copies: Bool, onPicked: @escaping ([URL]) -> Void, attempt: Int = 0) {
        // one at a time: a second ask while one shows (or is on its way) is the same ask; a picker
        // put away any way at all is let go by what showed it
        if showing?.picker != nil {
            return
        }
        guard let top = topController() else {
            AppLog.error("import", "the file picker couldn't be shown: no window to show it over")
            return
        }
        if top.isBeingPresented || top.isBeingDismissed {
            guard attempt < tries else {
                AppLog.error("import", "the file picker couldn't be shown: \(type(of: top)) was still moving")
                return
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + retryAfter) {
                FilePicker.present(types: types, multiple: multiple, copies: copies, onPicked: onPicked, attempt: attempt + 1)
            }
            return
        }
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: copies)
        picker.allowsMultipleSelection = multiple
        let delegate = PickerDelegate(picker: picker, onPicked: onPicked)
        picker.delegate = delegate
        showing = delegate
        let named = types.map { $0.identifier }.joined(separator: ", ")
        let how = copies ? "copies" : "in place"
        AppLog.info("import", "the file picker shown (\(named), \(how))")
        top.present(picker, animated: true)
        // one that never showed is said in the log a moment later, for a report to tell
        let over = String(describing: type(of: top))
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak delegate] in
            guard let delegate, FilePicker.showing === delegate, delegate.picker?.presentingViewController == nil else { return }
            AppLog.error("import", "the file picker didn't show over \(over)")
            FilePicker.ended(delegate)
        }
    }

    /// The picker is done with: what took its files goes.
    fileprivate static func ended(_ delegate: PickerDelegate) {
        if showing === delegate {
            showing = nil
        }
    }

    /// What is shown on top in the app's own window (not a second display's), for something to be
    /// presented over it: never one on its way out.
    static func topController() -> UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            .filter { $0.session.role == .windowApplication }
        let scene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
        let window = scene?.keyWindow ?? scene?.windows.first
        var top = window?.rootViewController
        while let shown = top?.presentedViewController, !shown.isBeingDismissed {
            top = shown
        }
        return top
    }
}

/// Takes the files a picker gives, and lets it go once it is done.
private final class PickerDelegate: NSObject, UIDocumentPickerDelegate {
    weak var picker: UIDocumentPickerViewController?
    private let onPicked: ([URL]) -> Void

    init(picker: UIDocumentPickerViewController, onPicked: @escaping ([URL]) -> Void) {
        self.picker = picker
        self.onPicked = onPicked
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        let sizes = urls.map { url -> String in
            let kind = url.pathExtension.lowercased()
            guard let bytes = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize else { return ".\(kind), size unknown" }
            return ".\(kind), \(bytes) bytes"
        }
        AppLog.info("import", "picked \(urls.count): \(sizes.joined(separator: "; "))")
        FilePicker.ended(self)
        if urls.isEmpty {
            ImportProblem.tell("The file picker gave no file.")
            return
        }
        onPicked(urls)
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        FilePicker.ended(self)
    }
}

/// An import that went wrong: why, in the log and in an alert over whatever shows, so that what a
/// person sees and what their shared log says both tell the reason.
enum ImportProblem {
    /// `said` (what went wrong, as the app says it) and the system's or the core's `reason`, if
    /// there is one; on any thread.
    static func tell(_ said: String, reason: String? = nil) {
        AppLog.error("import", reason.map { "\(said) (\($0))" } ?? said)
        DispatchQueue.main.async {
            guard let top = FilePicker.topController() else { return }
            // one alert at a time: a second problem while one shows is in the log
            if top is UIAlertController {
                return
            }
            let message = reason.map { "\(said)\n\n\($0)" } ?? said
            let alert = UIAlertController(title: "Couldn't import the file", message: message, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "OK", style: .default))
            top.present(alert, animated: true)
        }
    }

    /// What the system or the core said went wrong, as the alert and the log put it: the core's
    /// reason, or the system's description with its domain and code.
    static func reason(_ error: Error) -> String {
        if let failed = error as? MobileError {
            switch failed {
            case let .File(reason), let .Window(reason):
                return reason
            }
        }
        let ns = error as NSError
        return "\(ns.localizedDescription) [\(ns.domain) \(ns.code)]"
    }
}
