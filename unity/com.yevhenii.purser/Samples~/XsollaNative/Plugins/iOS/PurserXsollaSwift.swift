// Makes Xcode link the Swift runtime that XsollaMobileSDK needs (as XsollaMobileSDKDummy.swift of the Xsolla SDK for
// Unity does).
import Foundation

@objc(PurserXsollaSwift)
class PurserXsollaSwift: NSObject {
    @objc func touch() {}
}
