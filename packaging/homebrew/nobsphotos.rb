cask "nobsphotos" do
  version "@VERSION@"
  sha256 "@SHA256@"

  url "https://github.com/floatingsidewal/nobsphotos/releases/download/v#{version}/NoBSPhotos-#{version}-macos.zip"
  name "NoBSPhotos"
  desc "Photo viewer, editor and one-click converter"
  homepage "https://github.com/floatingsidewal/nobsphotos"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on arch: :arm64
  depends_on macos: ">= :ventura"

  app "NoBSPhotos.app"
  binary "#{appdir}/NoBSPhotos.app/Contents/MacOS/nbp"

  zap trash: "~/Library/Application Support/NoBSPhotos"
end
