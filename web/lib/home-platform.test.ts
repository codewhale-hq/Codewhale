import { describe, expect, it } from "vitest";
import { classifyHomePlatform } from "./home-platform";

const MAC_CHROME = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const MAC_SAFARI = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";
const MAC_FIREFOX = "Mozilla/5.0 (Macintosh; Intel Mac OS X 14.7; rv:133.0) Gecko/20100101 Firefox/133.0";
const WINDOWS_EDGE = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
const WINDOWS_FIREFOX = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0";
const LINUX_CHROME = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const UBUNTU_FIREFOX = "Mozilla/5.0 (X11; Ubuntu; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0";
const LINUX_ARM_FIREFOX = "Mozilla/5.0 (X11; Linux aarch64; rv:133.0) Gecko/20100101 Firefox/133.0";
const RASPBIAN_32 = "Mozilla/5.0 (X11; Linux armv7l) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
const ANDROID = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
const ANDROID_TABLET = "Mozilla/5.0 (Linux; Android 13; SM-X710) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
const IPAD = "Mozilla/5.0 (iPad; CPU OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Mobile/15E148 Safari/604.1";
const CHROMEBOOK = "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

describe("classifyHomePlatform", () => {
  it.each([MAC_CHROME, MAC_SAFARI, MAC_FIREFOX])("classifies a Mac browser as macos", (ua) => {
    expect(classifyHomePlatform(ua, { maxTouchPoints: 0 })).toBe("macos");
  });

  it("classifies iPadOS, which reports Macintosh, as other when it has touch points", () => {
    expect(classifyHomePlatform(MAC_SAFARI, { maxTouchPoints: 5 })).toBe("other");
  });

  it.each([WINDOWS_EDGE, WINDOWS_FIREFOX])("classifies a Windows browser as windows", (ua) => {
    expect(classifyHomePlatform(ua)).toBe("windows");
  });

  it.each([LINUX_CHROME, UBUNTU_FIREFOX])("classifies a Linux x86_64 browser as linux-x64", (ua) => {
    expect(classifyHomePlatform(ua)).toBe("linux-x64");
  });

  it("classifies a Linux aarch64 browser as linux-arm64", () => {
    expect(classifyHomePlatform(LINUX_ARM_FIREFOX)).toBe("linux-arm64");
  });

  it("trusts client hints over Chrome's frozen Linux x86_64 token", () => {
    expect(classifyHomePlatform(LINUX_CHROME, { platform: "Linux", architecture: "arm", bitness: "64" })).toBe("linux-arm64");
    expect(classifyHomePlatform(LINUX_CHROME, { platform: "Linux", architecture: "x86", bitness: "64" })).toBe("linux-x64");
  });

  it("classifies 32-bit Linux, which no desktop download fits, as other", () => {
    expect(classifyHomePlatform(RASPBIAN_32)).toBe("other");
  });

  it.each([ANDROID, ANDROID_TABLET, IPHONE, IPAD, CHROMEBOOK, "", "   "])("classifies %j as other", (ua) => {
    expect(classifyHomePlatform(ua)).toBe("other");
  });

  it("classifies a touch device that reports desktop Linux without client hints as other", () => {
    expect(classifyHomePlatform(UBUNTU_FIREFOX, { maxTouchPoints: 5 })).toBe("other");
    expect(classifyHomePlatform(LINUX_CHROME, { platform: "Linux", maxTouchPoints: 5 })).toBe("linux-x64");
  });

  it("classifies a mobile client hint as other even with a desktop-looking user agent", () => {
    expect(classifyHomePlatform(LINUX_CHROME, { mobile: true })).toBe("other");
    expect(classifyHomePlatform(LINUX_CHROME, { platform: "Chrome OS" })).toBe("other");
  });
});
