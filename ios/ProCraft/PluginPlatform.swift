import Foundation

/// What version 2 plugins ask of the iPad (crates/core plugins/v2.rs): a wake when one changed
/// something the interface shows (called from a plugin's thread: it hops to the main thread
/// itself), and its HTTP requests, made whole on the plugin's request thread. Pickers come later.
final class IosPluginPlatform: PluginPlatform, @unchecked Sendable {
    func wake() {
        DispatchQueue.main.async {
            PluginsModel.shared.woke()
        }
    }

    func fetch(request: PluginRequest) -> PluginResponse {
        guard let url = URL(string: request.url) else {
            return PluginResponse(status: 0, headers: [], body: Data(), error: "not an address")
        }
        var asked = URLRequest(url: url, timeoutInterval: 30)
        asked.httpMethod = request.method
        for header in request.headers {
            asked.setValue(header.value, forHTTPHeaderField: header.name)
        }
        if !request.body.isEmpty {
            asked.httpBody = request.body
        }
        let done = DispatchSemaphore(value: 0)
        var answer = PluginResponse(status: 0, headers: [], body: Data(), error: "no answer")
        let task = URLSession.shared.dataTask(with: asked) { data, response, error in
            if let error {
                answer = PluginResponse(status: 0, headers: [], body: Data(), error: error.localizedDescription)
            } else if let http = response as? HTTPURLResponse {
                let headers = http.allHeaderFields.compactMap { name, value -> PluginHeader? in
                    guard let name = name as? String else { return nil }
                    return PluginHeader(name: name, value: "\(value)")
                }
                answer = PluginResponse(status: UInt16(clamping: http.statusCode), headers: headers, body: data ?? Data(), error: nil)
            }
            done.signal()
        }
        task.resume()
        done.wait()
        return answer
    }

    func pickFile(plugin: String, request: UInt64, accept: [String]) -> Bool {
        false
    }
}
