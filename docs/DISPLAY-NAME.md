# Reliquary AI display name

Use **Reliquary AI** with one space and both initials capitalized. Append the version where the interface already displays it.

| Surface | Where people see it | Verification |
| --- | --- | --- |
| macOS | Finder app bundle, running app name used by the Dock and app switcher, window title, app menu, About, Hide and Quit | [Bundle metadata](../desktop/Info.plist) and native smoke checks |
| Gallery | Document title, navigation header and saved-selection reuse notice | [Gallery labels](../locales/en/gallery.json) and WebKit checks |
| Terminal | Help and version for both aliases, interactive menu, error messages, journal warnings and client setup prompts | [English text](../locales/en/bootstrap.ftl), CLI and language tests |
| Recovery | Standalone recovery command help and version, including Windows help | Recovery checks on macOS and Windows text inspection |
| New vaults and exports | START-HERE.txt, the creator field in new model records and exported starter pack names | Disposable vault and archive checks, pack export source |
| Integrations | Codex model provider display name, MCP server title and configuration prompts | [Client definitions](../crates/rlq-actions/src/local/clients.rs) and MCP initialization test |
| Distribution | Windows installer product, manufacturer, feature title and folder conflict notice, Homebrew instructions and version checks | Generated installer XML, formula and version checks. Native Windows installation is untested here. |
| Documentation | README, desktop guide, CLI examples, release instructions, format example and design handoff | Source review |

Run `python3 -B tests/display_name.py` after building the workspace. Follow the [desktop verification instructions](../desktop/README.md) for the native window.

Existing signed files are never rewritten for branding. Recovery evidence, verification guides, historical test vectors, design reference images and past decision entries retain their original bytes. Command aliases, package and repository identifiers, environment variables, filesystem locations, network identifiers, server registration keys and signature domains stay stable. Some third-party clients display the registration key even when a display title is supplied.
