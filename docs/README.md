# Open Launcher RS

Open Launcher RS is a Rust library for installing vanilla and modded Minecraft instances and launching the game process. Java must already be installed; the calling application supplies its executable path. The library does not install Java or provide an account service, UI, or application-specific distribution backend.

Use the [getting started guide](source/getting-started.md) for installation, Java selection, and isolated instances. The [Manifest System guide](source/manifest.md) explains build metadata and file verification. The [Runtime guide](source/runtime.md) covers process control and output events, and [authlib-injector](source/authlib-injector.md) describes optional Yggdrasil-compatible authentication routing. Browse the [examples directory](https://github.com/MrghtChannel/open_launcher_rs/tree/main/examples) for loader-specific samples.

The project is distributed under the MIT License. Read the [license](../LICENSE) for its terms.
