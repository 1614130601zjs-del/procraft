import Foundation
import UIKit

/// The device's states around the painting, in the log as the app starts and as each changes (the
/// core tells a state only when it differs from the last told, at most once a while): the thermal
/// state (a hot iPad slows its GPU: "it got laggy after a while") and Low Power Mode. And the main
/// thread kept from answering a quarter second or more, watched from a thread of its own while the
/// app is in front (the core counts the waits and tells them at most once a minute, with the last
/// action taken). Nothing here runs per touch or per frame.
enum DeviceWatch {
    private static var observers: [NSObjectProtocol] = []

    /// Whether the app is in front, as the main thread last saw it: the watch asks only then (an
    /// app away is suspended, and its wait would count the time away).
    private static let inFront = NSLock()
    private static var front = true

    /// Begins watching; once a run.
    static func start() {
        guard observers.isEmpty else { return }
        tellThermal()
        tellLowPower()
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: ProcessInfo.thermalStateDidChangeNotification, object: nil, queue: .main) { _ in
            tellThermal()
        })
        observers.append(center.addObserver(forName: .NSProcessInfoPowerStateDidChange, object: nil, queue: .main) { _ in
            tellLowPower()
        })
        observers.append(center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { _ in
            setFront(false)
        })
        observers.append(center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { _ in
            setFront(true)
        })
        let watcher = Thread { watchMainThread() }
        watcher.name = "procraft-main-watch"
        watcher.qualityOfService = .utility
        watcher.start()
    }

    private static func setFront(_ now: Bool) {
        inFront.lock()
        front = now
        inFront.unlock()
    }

    private static func isFront() -> Bool {
        inFront.lock()
        defer { inFront.unlock() }
        return front
    }

    private static func tellThermal() {
        let state: String
        switch ProcessInfo.processInfo.thermalState {
        case .nominal: state = "nominal (0)"
        case .fair: state = "fair (1)"
        case .serious: state = "serious (2)"
        case .critical: state = "critical (3)"
        @unknown default: state = "unknown"
        }
        logState(kind: "thermal", value: state)
    }

    private static func tellLowPower() {
        logState(kind: "low power mode", value: ProcessInfo.processInfo.isLowPowerModeEnabled ? "on" : "off")
    }

    /// Asks the main thread to answer every tenth of a second while the app is in front, and tells
    /// the core how long it kept the ask waiting when that was a quarter second or more.
    private static func watchMainThread() {
        while true {
            Thread.sleep(forTimeInterval: 0.1)
            guard isFront() else { continue }
            let asked = DispatchTime.now().uptimeNanoseconds
            let answered = DispatchSemaphore(value: 0)
            DispatchQueue.main.async { answered.signal() }
            answered.wait()
            let waited = (DispatchTime.now().uptimeNanoseconds &- asked) / 1_000_000
            // (gone away meanwhile: the time away isn't a wait; nor is one the system would have
            // ended the app for long before)
            if waited >= 250 && waited < 60_000 && isFront() {
                logMainThreadWait(ms: waited, doing: "")
            }
        }
    }
}
