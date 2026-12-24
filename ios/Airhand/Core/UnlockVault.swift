import Foundation
import Security

enum UnlockMethod: String, Codable, Sendable {
    case automatic = "auto"
    case pin
    case password
}

struct UnlockPreferences: Codable, Equatable, Sendable {
    var method: UnlockMethod
    var autoUnlock: Bool
    var submit: Bool
}

struct UnlockCredential: Codable, Equatable, Sendable {
    var hostKey: String
    var secret: String
    var preferences: UnlockPreferences
}

/// Keeps the remote computer's unlock secret in this device's non-synchronizing Keychain.
actor UnlockVault {
    private let service: String

    init(service: String = "app.airhand.ios.remote-unlock.v1") {
        self.service = service
    }

    // Read on demand. Only the options are retained by the UI.
    func load(code: String, hostKey: String) -> UnlockCredential? {
        guard let account = Code.parse(code), Self.validHostKey(hostKey) else { return nil }
        let (status, data) = Self.readItem(service: service, account: account)
        guard status == errSecSuccess, let data,
              let credential = try? JSONDecoder().decode(UnlockCredential.self, from: data),
              credential.hostKey == hostKey.lowercased() else { return nil }
        return credential
    }

    func save(code: String, hostKey: String, secret: String, preferences: UnlockPreferences) -> Bool {
        guard let account = Code.parse(code), Self.validHostKey(hostKey) else { return false }
        let value = secret.isEmpty ? load(code: code, hostKey: hostKey)?.secret : secret
        guard let value, !value.isEmpty, value.utf8.count <= 256,
              !value.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }) else { return false }
        let credential = UnlockCredential(hostKey: hostKey.lowercased(), secret: value, preferences: preferences)
        guard let data = try? JSONEncoder().encode(credential) else { return false }
        return Self.writeItem(service: service, account: account, data: data)
    }

    func remove(code: String) -> Bool {
        guard let account = Code.parse(code) else { return false }
        let status = SecItemDelete(Self.baseQuery(service: service, account: account) as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }

    func clear() -> Bool {
        let query: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service]
        let status = SecItemDelete(query as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }

    private static func baseQuery(service: String, account: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
    }

    private static func readItem(service: String, account: String) -> (OSStatus, Data?) {
        var query = baseQuery(service: service, account: account)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        return (status, status == errSecSuccess ? result as? Data : nil)
    }

    private static func writeItem(service: String, account: String, data: Data) -> Bool {
        let query = baseQuery(service: service, account: account)
        let values = [kSecValueData as String: data]
        let status = SecItemUpdate(query as CFDictionary, values as CFDictionary)
        if status == errSecSuccess { return true }
        guard status == errSecItemNotFound else { return false }
        var item = query
        item[kSecValueData as String] = data
        item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
    }

    private static func validHostKey(_ key: String) -> Bool {
        key.utf8.count == 64 && key.utf8.allSatisfy { (48...57).contains($0) || (65...70).contains($0) || (97...102).contains($0) }
    }
}
