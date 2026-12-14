# Homebrew formula for pico-link-helper

`pico-link-helper.rb.in` is the template; `render-formula.sh VERSION SHA256 [URL] [OUT_DIR]` fills it in.
The release workflow (`.github/workflows/helper-release.yml`) renders it for each `helper-vX.Y.Z` tag and attaches
`pico-link-helper.rb` to the DRAFT release. Nothing is pushed to the tap automatically.

## Updating the tap (`coroiu/homebrew-pico-link`)

1. Publish the draft release (after review).
2. Download `pico-link-helper.rb` from the release assets (or render it: `render-formula.sh X.Y.Z <sha256 from the .sha256 asset>`).
3. `git clone ssh://git@ssh.github.com:443/coroiu/homebrew-pico-link.git`, put the file in `Formula/pico-link-helper.rb`,
   commit, push. Users then `brew update && brew upgrade pico-link-helper`.

## Local test (no network, no publish)

    render-formula.sh 0.1.0 <sha256> file:///abs/path/pico-link-helper-0.1.0-macos-universal.tar.gz /path/to/tap/Formula
    brew install --formula /path/to/tap/Formula/pico-link-helper.rb   # or via a local tap
    brew test pico-link-helper
