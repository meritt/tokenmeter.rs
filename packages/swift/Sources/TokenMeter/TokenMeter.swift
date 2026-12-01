import TokenMeterFFI

public enum TokenMeter {
    public static let version = "0.2.0"

    private static let binaryVersion = String(cString: tokenmeter_version())

    public static let encoding = String(cString: tokenmeter_encoding())

    static func checkVersion(_ binary: String) throws(TokenMeterError) {
        guard binary == version else { throw .version }
    }

    private static func checkStatus(_ status: UInt32) throws(TokenMeterError) {
        switch status {
        case UInt32(TOKENMETER_OK): return
        case UInt32(TOKENMETER_INVALID_ARGUMENT): throw .invalidArgument
        case UInt32(TOKENMETER_INVALID_UTF8): throw .invalidUTF8
        case UInt32(TOKENMETER_INPUT_TOO_LARGE): throw .inputTooLarge
        case UInt32(TOKENMETER_TOKENIZATION): throw .tokenization
        default: throw .internal
        }
    }

    private static func bytes(_ text: String) throws(TokenMeterError) -> [UInt8] {
        guard text.utf8.count <= TOKENMETER_MAX_INPUT_BYTES else { throw .inputTooLarge }
        return Array(text.utf8)
    }

    public static func prepare() throws(TokenMeterError) {
        try checkVersion(binaryVersion)
        try checkStatus(tokenmeter_prepare())
    }

    public static func count(_ text: String) throws(TokenMeterError) -> Int {
        try checkVersion(binaryVersion)
        let input = try bytes(text)
        var tokens: UInt32 = 0
        let status = input.withUnsafeBufferPointer { input in
            tokenmeter_count(input.baseAddress, input.count, &tokens)
        }
        try checkStatus(status)
        return Int(tokens)
    }

    public static func split(_ text: String, limit: Int = 200) throws(TokenMeterError) -> Split {
        try checkVersion(binaryVersion)
        guard UInt32(exactly: limit) != nil else { throw .invalidArgument }
        let input = try bytes(text)
        var out = tokenmeter_groups()
        input.withUnsafeBufferPointer { input in
            tokenmeter_split(input.baseAddress, input.count, limit, &out)
        }
        defer { tokenmeter_split_free(&out) }
        try checkStatus(out.status)

        let pairs = UnsafeBufferPointer(start: out.groups, count: out.groups_len * 2)
        var groups: [Group] = []
        var start = 0
        for at in stride(from: 0, to: pairs.count, by: 2) {
            let end = Int(pairs[at])
            groups.append(Group(text: String(decoding: input[start..<end], as: UTF8.self), tokens: Int(pairs[at + 1])))
            start = end
        }
        return Split(tokens: Int(out.tokens), groups: groups, truncated: out.truncated != 0)
    }
}

public struct Split: Equatable, Sendable {
    public let tokens: Int
    public let groups: [Group]
    public let truncated: Bool
}

public struct Group: Equatable, Sendable {
    public let text: String
    public let tokens: Int
}

public enum TokenMeterError: Error, Equatable, Sendable {
    case version
    case invalidArgument
    case invalidUTF8
    case inputTooLarge
    case tokenization
    case `internal`
}
