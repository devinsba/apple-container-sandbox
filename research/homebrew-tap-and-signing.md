# Homebrew tap and signing for a Rust CLI and dylib

Issue #5. Planning only; nothing here is implemented. Researched 2026-12-06.

## Question

What does shipping the `sandbox` binary and `libsandbox` (Apple silicon, macOS 26, Apple `container`) through GitHub releases and a Homebrew tap require? Formula vs cask, signing and notarization, quarantine, universal vs arm64-only, and how a tap declares the `container` dependency.

## Findings

### 1. Apple `container` is already a Homebrew formula (homebrew/core)

- `container` 1.7.1 is in homebrew/core: `depends_on arch: :arm64`, `depends_on macos: :tahoe`, `depends_on xcode: ["26.0", :build]`, bottles only for `arm64_tahoe` and `arm64_golden_gate` (macOS 26 and 27). It builds from the upstream source tarball and ad-hoc signs (`codesign -f -s -`) each binary, with entitlements for the VM plugins. Sources: [formula JSON](https://formulae.brew.sh/api/formula/container.json), [container.rb](https://raw.githubusercontent.com/Homebrew/homebrew-core/HEAD/Formula/c/container.rb). The version matches the one this repo's README verifies against (1.7.1).
- Upstream itself documents only the signed `.pkg` from GitHub releases (installs under `/usr/local`) and says `container` needs macOS 26+ and Apple silicon. Source: [apple/container README](https://github.com/apple/container). Releases attach `container-<ver>-installer-signed.pkg`, an unsigned pkg and dSYMs ([releases API](https://api.github.com/repos/apple/container/releases/latest)).
- Consequence: a user can have `container` from Homebrew (`/opt/homebrew/bin/container`) or from the pkg (`/usr/local/bin/container`). The tap's dependency story must handle both (section 6).

### 2. Formula vs cask

- Homebrew's model: a formula is a "package definition that builds from upstream sources", a bottle is the prebuilt keg, and casks "install pre-compiled binaries built and signed by upstream" ([Formula Cookbook](https://docs.brew.sh/Formula-Cookbook)). homebrew/core formulae are "open source build recipes based on checksummed source"; casks install prebuilt upstream artefacts ([Security and Supply Chain](https://docs.brew.sh/Homebrew-Security-and-Supply-Chain)).
- A cask's `binary` stanza links into `$(brew --prefix)/bin`; `pkg` runs `/usr/sbin/installer` and needs an `uninstall` stanza ([Cask Cookbook](https://docs.brew.sh/Cask-Cookbook)). The Cookbook has no dedicated guidance for CLI-only tools or libraries.
- Official casks must "pass Homebrew's Gatekeeper checks" ([Acceptable Casks](https://docs.brew.sh/Acceptable-Casks)), i.e. Developer ID signed and notarized. That applies to homebrew/cask; a personal tap is not reviewed, but cask quarantine mechanics (section 4) still apply.
- Options:
  - A: tap formula that builds from source (`depends_on "rust" => :build`) or ships a bottle built by tap CI. No Apple Developer account needed (bottles are not quarantined, section 4). Mirrors how `container` itself ships. Needs a macOS 26 runner to produce an `arm64_tahoe` bottle.
  - B: tap formula whose `url` is a prebuilt release tarball. Works in a personal tap, but fights Homebrew's source-build model.
  - C: tap cask with a prebuilt, Developer ID signed and notarized artifact. Needs a paid Developer ID, because casks are quarantined.
- Leaning (judgement, not sourced): A, with GitHub releases carrying the same binaries for non-brew users. Revisit C only if direct-download users matter.

### 3. libsandbox (dylib and static lib)

- A formula installs it with `lib.install "libsandbox.dylib", "libsandbox.a"` and `include.install "include/sandbox.h"`. If the dylib's install name is a build path, the Cookbook says to use `change_dylib_id lib/"libfoo.dylib", opt_lib/"libfoo.dylib"`, which "codesigns the modified library on Apple Silicon" ([Formula Cookbook](https://docs.brew.sh/Formula-Cookbook)). Check the id with `otool -D`; a Rust cdylib probably needs this fix.
- One formula installing CLI plus library is simplest. `include/sandbox.h` is hand-written and must ship in the same release.
- In a notarized flow each Mach-O (the dylib too) must be signed individually, inside-out, not via `--deep` (see caveat in Uncertainties).

### 4. Codesigning, notarization, quarantine

Apple:
- Notarization requires a Developer ID certificate ("Don't use a Mac Distribution, ad hoc, Apple Developer, or local development certificate"), Hardened Runtime for command line targets, and a secure timestamp ([Notarizing macOS software](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)).
- The notary service accepts disk images, signed flat installer packages and ZIP archives. "While you can notarize a ZIP archive, you can't staple to it directly", and for standalone binaries "it's not currently possible to staple tickets to them". Staple the installer package for the best experience ([Customizing the notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)). So a notarized bare binary in a tarball relies on an online Gatekeeper ticket lookup; a stapled `.pkg` or `.dmg` works offline.
- Mach-O files and command line tools are signed with Developer ID Application; installer pkgs with Developer ID Installer ([Resolving common notarization issues](https://developer.apple.com/documentation/security/resolving-common-notarization-issues)).

Homebrew:
- "Homebrew applies macOS quarantine attributes to Cask downloads so Gatekeeper performs these checks instead of Homebrew bypassing them" ([Security and Supply Chain](https://docs.brew.sh/Homebrew-Security-and-Supply-Chain)); implemented in `Cask::Quarantine` with `com.apple.quarantine` ([quarantine.rb](https://raw.githubusercontent.com/Homebrew/brew/HEAD/Library/Homebrew/cask/quarantine.rb)).
- The same page presents formulae as source builds and does not describe quarantining them. My reading: formula downloads and bottles are not quarantined, which is why core's `container` works with only ad-hoc signatures. This is an inference from absence; no primary sentence found. Verify with `xattr -l` on a bottle-installed file.
- So: formula route = ad-hoc signature suffices, no Apple Developer account. Cask or direct-download route = Developer ID plus notarization, or users hit Gatekeeper on first run (an unnotarized CLI cannot be right-click-opened ergonomically; they must `xattr -d com.apple.quarantine`).
- Browser-downloaded GitHub release assets are quarantined; `curl`/`gh` downloads generally are not (not verified from a primary source).

### 5. Universal vs arm64-only

- Apple's universal-binary guidance targets apps that span Intel and Apple silicon ([Porting your macOS apps to Apple silicon](https://developer.apple.com/documentation/apple-silicon/porting-your-macos-apps-to-apple-silicon)). It does not apply: `container` requires Apple silicon and macOS 26 (upstream README) and core's formula is `depends_on arch: :arm64`. Ship `aarch64-apple-darwin` only.
- Homebrew: Tahoe 26 is the last macOS for Intel and Intel bottles have stopped ([Support Tiers](https://docs.brew.sh/Support-Tiers)). Declare `depends_on arch: :arm64` and `depends_on macos: :tahoe` (the form core uses). For a cask: `arch:` accepts `:arm64`, and `macos:` with a single symbol is a minimum ([Cask Cookbook](https://docs.brew.sh/Cask-Cookbook)).

### 6. Declaring the `container` dependency and version

- `depends_on "container"` resolves against homebrew/core with no extra tap. The Cookbook documents no version-constraint syntax and no pinning in `depends_on` ([Formula Cookbook](https://docs.brew.sh/Formula-Cookbook)). Homebrew tracks one current version per formula name; older versions need distinct names or `brew extract --version`, where "you own its maintenance" ([Create and Maintain a Tap](https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap)). There is no sanctioned way to say "container >= 1.7, < 2".
- Practical pattern: depend on the name and enforce the version at runtime. `sandbox` should check `container --version` and fail clearly if outside the tested range (README: verified on 1.7.1). Upstream: release versions are "product versions, not semantic versions"; the CLI "generally preserves backward compatibility within a major release" (apple/container README), so a major-version range is the right granularity.
- Users who installed `container` via the upstream pkg will not satisfy `depends_on "container"`, so Homebrew installs a second copy under `/opt/homebrew`. Two installs with separate apiserver services may collide (untested). Options: document "use one"; omit `depends_on` and rely on caveats plus the runtime check; or accept dual install. Needs a decision.
- Core's formula caveats: `brew services` runs `container system start --disable-kernel-install`, and the kernel must be set with `container system kernel set --recommended`. Our docs should mention this difference.

### 7. Tap mechanics

- Repo named `homebrew-<name>`; formulae in `Formula/`, casks in `Casks/`. `brew tap-new` scaffolds GitHub Actions workflows that build bottles; `brew pr-pull` publishes them (release assets, or GitHub Packages with `--github-packages`) ([Create and Maintain a Tap](https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap)).
- Non-official taps need explicit trust: `brew install user/repo/formula` trusts only that formula; `brew trust --tap` trusts the whole tap, because a tap "is executable code, not plain metadata" ([Security and Supply Chain](https://docs.brew.sh/Homebrew-Security-and-Supply-Chain)). The README should show the single-formula install form.
- Bottle for a Rust build: needs a macOS 26 runner for the `arm64_tahoe` tag; `cellar: :any_skip_relocation` as in core if no paths are baked in.

## Rough plan (for a follow-up issue, not decided)

1. Cut GitHub releases with an `aarch64-apple-darwin` tarball (binary, dylib, static lib, header) plus sha256.
2. Create `devinsba/homebrew-tap` via `brew tap-new`; formula `sandbox` builds from the release source tarball (or bottle); `depends_on arch: :arm64`, `depends_on macos: :tahoe`, `depends_on "container"`.
3. Ad-hoc sign in `install` if needed; `change_dylib_id` for the dylib.
4. Add a runtime `container --version` range check to `sandbox`.
5. Defer Developer ID and notarization unless direct download becomes a goal.

## Uncertainties

- Apple doc pages are JS-rendered. The notarization quotes above come from Apple's documentation JSON; the "sign each dylib inside-out, avoid `--deep`" guidance and bare-binary-in-zip flow came from an LLM page summary, not a direct quote. Verify.
- Whether formula downloads and bottles are never quarantined: inferred, test with `xattr -l`.
- Ad-hoc signing sufficiency on arm64 is well known but I did not locate the Apple page; core's `container` formula is the working example.
- Dual `container` installs (brew plus pkg): behaviour untested.
- Exact `depends_on macos:` form for a tap cask not confirmed.
