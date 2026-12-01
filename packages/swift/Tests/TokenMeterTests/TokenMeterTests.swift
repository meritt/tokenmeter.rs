import Foundation
import Testing

@testable import TokenMeter

private let corpusURL: URL = {
    if let path = ProcessInfo.processInfo.environment["TOKENMETER_CORPUS"] {
        return URL(fileURLWithPath: path)
    }
    return URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .appendingPathComponent("../../../../testdata/o200k.tsv")
        .standardized
}()

private func corpus() throws -> [(text: String, tokens: Int)] {
    try String(contentsOf: corpusURL, encoding: .utf8)
        .split(separator: "\n")
        .map { line in
            let fields = line.split(separator: "\t", omittingEmptySubsequences: false)
            try #require(fields.count == 2)
            let hex = Array(fields[1].utf8)
            let bytes = try stride(from: 0, to: hex.count, by: 2).map { at in
                try #require(UInt8(String(decoding: hex[at..<at + 2], as: UTF8.self), radix: 16))
            }
            let text = try #require(String(validating: bytes, as: UTF8.self))
            return (text, fields[0].isEmpty ? 0 : fields[0].split(separator: ",").count)
        }
}

@Test func countsTheCorpusAsTiktoken() throws {
    let cases = try corpus()

    #expect(!cases.isEmpty)
    for (text, tokens) in cases {
        #expect(try TokenMeter.count(text) == tokens, "\(text.debugDescription)")
    }
}

@Test func countsAPhraseFromTheSite() throws {
    try TokenMeter.prepare()
    #expect(TokenMeter.encoding == "o200k_base")
    #expect(try TokenMeter.count("Пользователи — это наше всё.") == 9)
    #expect(try TokenMeter.count("") == 0)
}

@Test func splitsIntoGroupsThatJoinIntoTheText() throws {
    let text = "👩🏽‍💻 é 🇷🇺 ไทย\r\nfn main() {}"
    let split = try TokenMeter.split(text, limit: 200)

    #expect(split.groups.map(\.text).joined() == text)
    #expect(try TokenMeter.count(text) == split.tokens)
    #expect(!split.truncated)
    #expect(split.groups.contains { $0.text.contains("👩🏽‍💻") })
}

@Test func stopsAtTheLimit() throws {
    let text = String(repeating: "слово ", count: 1000)
    let split = try TokenMeter.split(text)

    #expect(try TokenMeter.split(text, limit: 200) == split)
    #expect(split.groups.count == 200)
    #expect(split.truncated)
}

@Test func refusesANegativeLimit() {
    #expect(throws: TokenMeterError.invalidArgument) { try TokenMeter.split("a", limit: -1) }
}

@Test func refusesAnIncompatibleBinary() {
    #expect(throws: TokenMeterError.version) { try TokenMeter.checkVersion("0.1.0") }
}

@Test func distinguishesErrorsFromThreeTokens() throws {
    #expect(try TokenMeter.count("a a a") == 3)
    let tooLarge = String(repeating: "é", count: 524_289)
    #expect(throws: TokenMeterError.inputTooLarge) { try TokenMeter.count(tooLarge) }
    #expect(throws: TokenMeterError.inputTooLarge) { try TokenMeter.split(tooLarge, limit: 1) }
    #expect(try TokenMeter.count("a") == 1)
}

@Test func preservesGroupBytesAndLimits() throws {
    let text = "\u{feff}ab\u{feff}cd\r\n👩🏽‍💻🇷🇺"
    let full = try TokenMeter.split(text, limit: Int(UInt32.max))
    #expect(Array(full.groups.map(\.text).joined().utf8) == Array(text.utf8))
    #expect(full.groups.map(\.tokens).reduce(0, +) == full.tokens)
    for limit in [0, 1, full.groups.count - 1, full.groups.count] {
        let partial = try TokenMeter.split(text, limit: limit)
        #expect(partial.groups == Array(full.groups.prefix(limit)))
        #expect(partial.tokens == full.tokens)
        #expect(partial.truncated == (limit < full.groups.count))
    }
    #expect(throws: TokenMeterError.invalidArgument) { try TokenMeter.split(text, limit: Int(UInt32.max) + 1) }
}
