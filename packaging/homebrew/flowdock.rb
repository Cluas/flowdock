cask "flowdock" do
  version "0.3.1"
  sha256 "65c9863522890f4ed6a6c44ce0f68d548ed488de9c2095c3cef8a5a4b76b5f27"

  url "https://github.com/Cluas/flowdock/releases/download/v#{version}/FlowDock-#{version}-arm64.dmg"
  name "FlowDock"
  desc "Native macOS studio and local MCP/REST agent gateway for Google Flow Ultra"
  homepage "https://blog.cluas.eu.org/flowdock/"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64

  app "FlowDock.app"

  uninstall quit: "com.flowdock.app"

  zap trash: [
    "~/Library/Application Support/FlowDock",
    "~/Library/Caches/com.flowdock.app",
    "~/Library/Preferences/com.flowdock.app.plist",
    "~/Library/Saved Application State/com.flowdock.app.savedState",
  ]
end
