# iPhone and iPad build

Builds on macOS with Xcode and the `aarch64-apple-ios` Rust target. The app ships without game files: on first launch, **Choose game files…** opens the system file picker for an installed Robot Arena 2 folder or a ZIP of it, then copies it into the app.

```sh
RA2_IOS_BUNDLE_ID=com.example.ra2rs tools/ios/package.sh simulator /tmp/BobotArena2.app
RA2_IOS_BUNDLE_ID=com.example.ra2rs tools/ios/package.sh device /tmp/BobotArena2.app --version 0.1.0 --build 1
```

## TestFlight

Every push to `main` that changes more than docs runs the tests, builds the app and uploads it to TestFlight (`.github/workflows/ios.yml`). A pull request runs the tests and the build only.

When GitHub has no Mac free, it drops the job after about 15 minutes. `.github/workflows/ios-retry.yml` then reruns the dropped jobs, up to 24 attempts, as long as nothing else in the run failed and no newer run replaced it. To check an older run by hand, start that workflow with the run's ID.

The upload job takes its secrets from the GitHub environment `testflight`, which only `main` can use: `ASC_KEY_ID`, `ASC_ISSUER_ID`, `ASC_KEY_P8`, `SIGNING_P12_PASSWORD`, and base64 copies of the p12 and the profile in `SIGNING_P12` and `PROFILE_BOBOTARENA2`. The compile runs in a separate job without them. After you renew the signing files, set those secrets again.

To set up signing or upload by hand:

With an App Store Connect API key in `ASC_KEY_ID`, `ASC_ISSUER_ID` and `ASC_KEY_PATH`, and `RA2_IOS_BUNDLE_ID` set:

1. `tools/ios/appstore ids` registers the App ID.
2. `tools/ios/appstore signing <distribution.key>` writes the App Store profile and a p12 to `~/.config/ra2-rs/signing` for an existing Apple Distribution certificate's key.
3. Create the app in App Store Connect with that bundle ID.
4. `tools/ios/testflight sign /tmp/BobotArena2.app /tmp/BobotArena2.ipa`, then `tools/ios/testflight upload /tmp/BobotArena2.ipa`.

iOS 27 needs the UIScene life cycle, which `bevy_ios_app_delegate` adds until winit supports it. Rendering stays on the main thread on iOS. Gamepads come from Apple's GameController framework through `bevy_gamepad`.
