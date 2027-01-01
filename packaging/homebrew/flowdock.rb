cask "flowdock" do
  version "0.3.1"
  sha256 "0dc6ce5b1cf2e0bfe0880213d1f9609b08f5d1782d5a5c46b7b24c0853573c17"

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
